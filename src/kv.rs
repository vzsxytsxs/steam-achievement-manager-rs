//! Formato binário KeyValues da Steam.

const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Node(Vec<Kv>),
    Str(String),
    Int(i32),
    Float(f32),
    U64(u64),
    U32(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Kv {
    pub name: String,
    pub value: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KvError {
    Truncated,
    TooDeep,
    UnknownType(u8),
    TrailingData,
}

impl Kv {
    pub fn children(&self) -> &[Kv] {
        match &self.value {
            Value::Node(children) => children,
            _ => &[],
        }
    }

    pub fn get(&self, name: &str) -> Option<&Kv> {
        self.children().iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn text(&self) -> Option<String> {
        match &self.value {
            Value::Node(_) => None,
            Value::Str(s) => Some(s.clone()),
            Value::Int(v) => Some(v.to_string()),
            Value::Float(v) => Some(v.to_string()),
            Value::U64(v) => Some(v.to_string()),
            Value::U32(v) => Some(v.to_string()),
        }
        .filter(|s| !s.is_empty())
    }

    pub fn int(&self) -> Option<i32> {
        match &self.value {
            Value::Str(s) => s.trim().parse().ok(),
            Value::Int(v) => Some(*v),
            Value::Float(v) => Some(*v as i32),
            Value::U64(v) => Some(*v as i32),
            Value::Node(_) | Value::U32(_) => None,
        }
    }
}

pub fn parse(bytes: &[u8]) -> Result<Kv, KvError> {
    let mut rest = bytes;
    let children = node(&mut rest, 0)?;
    if !rest.is_empty() {
        return Err(KvError::TrailingData);
    }
    Ok(Kv { name: String::new(), value: Value::Node(children) })
}

fn node(rest: &mut &[u8], depth: usize) -> Result<Vec<Kv>, KvError> {
    if depth > MAX_DEPTH {
        return Err(KvError::TooDeep);
    }
    let mut children = Vec::new();
    loop {
        let [kind] = take::<1>(rest)?;
        if kind == 8 {
            return Ok(children);
        }
        let name = string(rest)?;
        let value = match kind {
            0 => Value::Node(node(rest, depth + 1)?),
            1 => Value::Str(string(rest)?),
            2 => Value::Int(i32::from_le_bytes(take(rest)?)),
            3 => Value::Float(f32::from_le_bytes(take(rest)?)),
            4 | 6 => Value::U32(u32::from_le_bytes(take(rest)?)),
            7 => Value::U64(u64::from_le_bytes(take(rest)?)),
            other => return Err(KvError::UnknownType(other)),
        };
        children.push(Kv { name, value });
    }
}

fn take<const N: usize>(rest: &mut &[u8]) -> Result<[u8; N], KvError> {
    let (head, tail) = rest.split_first_chunk::<N>().ok_or(KvError::Truncated)?;
    *rest = tail;
    Ok(*head)
}

fn string(rest: &mut &[u8]) -> Result<String, KvError> {
    let end = rest.iter().position(|b| *b == 0).ok_or(KvError::Truncated)?;
    let text = String::from_utf8_lossy(&rest[..end]).into_owned();
    *rest = &rest[end + 1..];
    Ok(text)
}

/// Montador usado pelos testes e pela Steam falsa.
pub fn write(kv: &Kv, out: &mut Vec<u8>) {
    let (kind, body): (u8, Vec<u8>) = match &kv.value {
        Value::Node(children) => {
            let mut body = Vec::new();
            children.iter().for_each(|c| write(c, &mut body));
            body.push(8);
            (0, body)
        }
        Value::Str(s) => (1, [s.as_bytes(), &[0]].concat()),
        Value::Int(v) => (2, v.to_le_bytes().into()),
        Value::Float(v) => (3, v.to_le_bytes().into()),
        Value::U32(v) => (4, v.to_le_bytes().into()),
        Value::U64(v) => (7, v.to_le_bytes().into()),
    };
    out.push(kind);
    out.extend(kv.name.as_bytes());
    out.push(0);
    out.extend(body);
}

pub fn branch(name: &str, children: Vec<Kv>) -> Kv {
    Kv { name: name.into(), value: Value::Node(children) }
}

pub fn leaf(name: &str, text: &str) -> Kv {
    Kv { name: name.into(), value: Value::Str(text.into()) }
}

pub fn number(name: &str, value: i32) -> Kv {
    Kv { name: name.into(), value: Value::Int(value) }
}

pub fn file(root: &Kv) -> Vec<u8> {
    let mut out = Vec::new();
    write(root, &mut out);
    out.push(8);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Kv {
        branch("480", vec![
            leaf("Nome", "Conexão"),
            number("n", -7),
            Kv { name: "f".into(), value: Value::Float(1.5) },
            Kv { name: "g".into(), value: Value::U64(9) },
            branch("vazio", vec![]),
        ])
    }

    #[test]
    fn reads_nested_values() {
        let root = parse(&file(&sample())).unwrap();
        assert_eq!(root.children(), &[sample()]);
        assert_eq!(root.get("480").unwrap().get("nome").unwrap().text().unwrap(), "Conexão");
        assert_eq!(root.get("480").unwrap().get("N").unwrap().int(), Some(-7));
    }

    #[test]
    fn truncated_is_error() {
        let bytes = file(&sample());
        for end in 0..bytes.len() {
            assert!(parse(&bytes[..end]).is_err(), "corte em {end}");
        }
    }

    #[test]
    fn depth_65_is_error() {
        let nested = |levels| {
            let mut kv = branch("a", vec![]);
            for _ in 1..levels {
                kv = branch("a", vec![kv]);
            }
            file(&kv)
        };
        assert!(parse(&nested(64)).is_ok());
        assert_eq!(parse(&nested(65)), Err(KvError::TooDeep));
    }
}
