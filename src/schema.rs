//! Definições de conquistas e estatísticas que a Steam guarda em `appcache/stats`.

use crate::kv::{self, Kv, KvError, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct AchDef {
    pub id: String,
    pub name: String,
    pub desc: String,
    pub icon: String,
    pub icon_locked: String,
    pub protected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatKind {
    Int,
    Float,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatDef {
    pub id: String,
    pub name: String,
    pub kind: StatKind,
    pub increment_only: bool,
    pub protected: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Schema {
    pub achievements: Vec<AchDef>,
    pub stats: Vec<StatDef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaError {
    Format(KvError),
    MissingGame,
}

pub fn load(bytes: &[u8], app: u32, language: &str) -> Result<Schema, SchemaError> {
    let root = kv::parse(bytes).map_err(SchemaError::Format)?;
    let game = root.get(&app.to_string()).ok_or(SchemaError::MissingGame)?;
    let mut schema = Schema::default();
    for stat in game.get("stats").map_or(&[][..], Kv::children) {
        match stat_type(stat) {
            1 => schema.stats.extend(stat_def(stat, StatKind::Int, language)),
            2 | 3 => schema.stats.extend(stat_def(stat, StatKind::Float, language)),
            4 | 5 => {
                let groups = stat.children().iter().filter(|c| c.name.eq_ignore_ascii_case("bits"));
                for bit in groups.flat_map(Kv::children) {
                    schema.achievements.extend(ach_def(bit, language));
                }
            }
            _ => {}
        }
    }
    Ok(schema)
}

/// O formato novo usa texto em `type`; o antigo, número em `type` ou `type_int`.
fn stat_type(stat: &Kv) -> i32 {
    let kind = stat.get("type");
    if let Some(Value::Str(text)) = kind.map(|k| &k.value) {
        match text.to_ascii_lowercase().as_str() {
            "int" | "integer" => return 1,
            "float" => return 2,
            "avgrate" | "averagerate" => return 3,
            "achievements" => return 4,
            "groupachievements" => return 5,
            _ => {}
        }
    }
    stat.get("type_int").or(kind).and_then(Kv::int).unwrap_or(0)
}

fn stat_def(stat: &Kv, kind: StatKind, language: &str) -> Option<StatDef> {
    let id = stat.get("name")?.text()?;
    Some(StatDef {
        name: localized(stat, "name", language).unwrap_or_else(|| id.clone()),
        kind,
        increment_only: int(stat, "incrementonly") != 0,
        protected: int(stat, "permission") & 2 != 0,
        id,
    })
}

fn ach_def(bit: &Kv, language: &str) -> Option<AchDef> {
    let id = bit.get("name")?.text()?;
    let display = |key| bit.get("display").and_then(|d| d.get(key)).and_then(Kv::text);
    let icon = display("icon").unwrap_or_default();
    Some(AchDef {
        name: localized(bit, "name", language).unwrap_or_else(|| id.clone()),
        desc: localized(bit, "desc", language).unwrap_or_default(),
        icon_locked: display("icon_gray").unwrap_or_else(|| icon.clone()),
        icon,
        protected: int(bit, "permission") & 3 != 0,
        id,
    })
}

fn int(kv: &Kv, key: &str) -> i32 {
    kv.get(key).and_then(Kv::int).unwrap_or(0)
}

/// Textos que começam com `#` são chaves de tradução não resolvidas.
fn localized(kv: &Kv, key: &str, language: &str) -> Option<String> {
    let node = kv.get("display")?.get(key)?;
    let text = |k: &str| node.get(k).and_then(Kv::text);
    text(language).or_else(|| text("english")).or_else(|| node.text()).filter(|t| !t.starts_with('#'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kv::{branch, file, leaf, number};

    fn schema(stats: Vec<Kv>) -> Schema {
        let bytes = file(&branch("480", vec![branch("stats", stats)]));
        load(&bytes, 480, "brazilian").unwrap()
    }

    fn stat(extra: Vec<Kv>) -> Kv {
        let mut children = vec![leaf("name", "S")];
        children.extend(extra);
        branch("1", children)
    }

    fn achievement(extra: Vec<Kv>) -> Schema {
        let mut children = vec![leaf("name", "A")];
        children.extend(extra);
        schema(vec![branch("1", vec![
            leaf("type", "ACHIEVEMENTS"),
            branch("bits", vec![branch("0", children)]),
        ])])
    }

    #[test]
    fn old_and_new_type_formats() {
        for (kind, expected) in [
            (vec![leaf("type", "INT")], StatKind::Int),
            (vec![leaf("type", "1")], StatKind::Int),
            (vec![number("type_int", 2)], StatKind::Float),
            (vec![leaf("type", "???"), number("type_int", 3)], StatKind::Float),
            (vec![number("type", 1)], StatKind::Int),
        ] {
            assert_eq!(schema(vec![stat(kind)]).stats[0].kind, expected);
        }
        assert_eq!(achievement(vec![]).achievements.len(), 1);
        assert_eq!(schema(vec![stat(vec![leaf("type", "99")])]), Schema::default());
    }

    #[test]
    fn falls_back_to_english_then_id() {
        let named = |names| {
            achievement(vec![branch("display", vec![branch("name", names)])]).achievements[0].name.clone()
        };
        assert_eq!(named(vec![leaf("english", "First"), leaf("brazilian", "Primeira")]), "Primeira");
        assert_eq!(named(vec![leaf("english", "First")]), "First");
        assert_eq!(named(vec![leaf("english", "#KEY")]), "A");
        assert_eq!(named(vec![]), "A");
    }

    #[test]
    fn missing_gray_icon_uses_normal() {
        let schema = achievement(vec![branch("display", vec![leaf("icon", "a.jpg")])]);
        assert_eq!(schema.achievements[0].icon_locked, "a.jpg");
    }

    #[test]
    fn protected_masks() {
        let ach = |p| achievement(vec![number("permission", p)]).achievements[0].protected;
        assert_eq!([0, 1, 2, 4].map(ach), [false, true, true, false]);
        let stat = |p| {
            schema(vec![stat(vec![leaf("type", "INT"), number("permission", p)])]).stats[0].protected
        };
        assert_eq!([0, 1, 2].map(stat), [false, false, true]);
    }

    #[test]
    fn game_without_stats_is_empty() {
        let bytes = file(&branch("480", vec![leaf("gamename", "X")]));
        assert_eq!(load(&bytes, 480, "english"), Ok(Schema::default()));
    }

    #[test]
    fn wrong_game_is_error() {
        let bytes = file(&branch("10", vec![]));
        assert_eq!(load(&bytes, 480, "english"), Err(SchemaError::MissingGame));
    }
}
