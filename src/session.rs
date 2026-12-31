//! O que está salvo na Steam e o que a pessoa mudou, mas ainda não salvou.

use crate::library::fold;
use crate::schema::{AchDef, StatDef, StatKind};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StatValue {
    Int(i32),
    Float(f32),
}

impl std::fmt::Display for StatValue {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Int(v) => write!(f, "{v}"),
            Self::Float(v) => f.write_str(&v.to_string().replace('.', ",")),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ach {
    pub def: AchDef,
    pub saved: bool,
    pub on: bool,
    pub unlocked_at: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stat {
    pub def: StatDef,
    pub saved: StatValue,
    pub value: StatValue,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub achievements: Vec<(AchDef, bool, Option<u32>)>,
    pub stats: Vec<(StatDef, StatValue)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Locked,
    Unlocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bulk {
    On,
    Off,
    Invert,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Ach { id: String, name: String, on: bool },
    Stat { id: String, name: String, from: StatValue, to: StatValue },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatInputError {
    Invalid,
    Protected,
    OnlyIncreases,
}

#[derive(Debug, Default)]
pub struct Session {
    pub achievements: Vec<Ach>,
    pub stats: Vec<Stat>,
}

impl Session {
    pub fn new(snapshot: Snapshot) -> Self {
        Self {
            achievements: snapshot
                .achievements
                .into_iter()
                .map(|(def, saved, unlocked_at)| Ach { def, saved, on: saved, unlocked_at })
                .collect(),
            stats: snapshot
                .stats
                .into_iter()
                .map(|(def, saved)| Stat { def, saved, value: saved })
                .collect(),
        }
    }

    /// Troca o estado salvo e mantém as alterações que ainda fazem diferença.
    pub fn rebase(&mut self, snapshot: Snapshot) {
        let pending = self.changes();
        *self = Self::new(snapshot);
        for change in pending {
            match change {
                Change::Ach { id, on, .. } => {
                    if let Some(a) = self.achievements.iter_mut().find(|a| a.def.id == id)
                        && !a.def.protected
                    {
                        a.on = on;
                    }
                }
                Change::Stat { id, to, .. } => {
                    if let Some(s) = self.stats.iter_mut().find(|s| s.def.id == id) {
                        // Recusado aqui significa que a regra mudou; vale o valor da Steam.
                        let _ = s.set(to);
                    }
                }
            }
        }
    }

    /// Filtra pelo estado salvo, para que um item recém-marcado não suma da lista.
    pub fn visible(&self, filter: Filter, query: &str) -> Vec<usize> {
        let query = fold(query.trim());
        let wanted = |a: &Ach| {
            (match filter {
                Filter::All => true,
                Filter::Locked => !a.saved,
                Filter::Unlocked => a.saved,
            }) && (fold(&a.def.name).contains(&query)
                || fold(&a.def.desc).contains(&query))
        };
        (0..self.achievements.len()).filter(|i| wanted(&self.achievements[*i])).collect()
    }

    pub fn set(&mut self, index: usize, on: bool) -> bool {
        match self.achievements.get_mut(index) {
            Some(a) if !a.def.protected => {
                a.on = on;
                true
            }
            _ => false,
        }
    }

    pub fn bulk(&mut self, indexes: &[usize], op: Bulk) {
        for &index in indexes {
            let on = match op {
                Bulk::On => true,
                Bulk::Off => false,
                Bulk::Invert => !self.achievements[index].on,
            };
            self.set(index, on);
        }
    }

    pub fn set_stat(&mut self, index: usize, text: &str) -> Result<(), StatInputError> {
        let stat = self.stats.get_mut(index).ok_or(StatInputError::Invalid)?;
        let text = text.trim();
        let value = match stat.def.kind {
            StatKind::Int => text.parse().ok().map(StatValue::Int),
            StatKind::Float => text
                .replace(',', ".")
                .parse()
                .ok()
                .filter(|v: &f32| v.is_finite())
                .map(StatValue::Float),
        };
        stat.set(value.ok_or(StatInputError::Invalid)?)
    }

    pub fn changes(&self) -> Vec<Change> {
        let achievements = self.achievements.iter().filter(|a| a.on != a.saved).map(|a| {
            Change::Ach { id: a.def.id.clone(), name: a.def.name.clone(), on: a.on }
        });
        let stats = self.stats.iter().filter(|s| s.value != s.saved).map(|s| Change::Stat {
            id: s.def.id.clone(),
            name: s.def.name.clone(),
            from: s.saved,
            to: s.value,
        });
        achievements.chain(stats).collect()
    }

    pub fn discard(&mut self) {
        self.achievements.iter_mut().for_each(|a| a.on = a.saved);
        self.stats.iter_mut().for_each(|s| s.value = s.saved);
    }
}

impl Stat {
    fn set(&mut self, value: StatValue) -> Result<(), StatInputError> {
        let lower = match (value, self.saved) {
            (StatValue::Int(new), StatValue::Int(old)) => new < old,
            (StatValue::Float(new), StatValue::Float(old)) => new < old,
            _ => return Err(StatInputError::Invalid),
        };
        if self.def.protected && value != self.saved {
            return Err(StatInputError::Protected);
        }
        if self.def.increment_only && lower {
            return Err(StatInputError::OnlyIncreases);
        }
        self.value = value;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ach(id: &str, saved: bool, protected: bool) -> (AchDef, bool, Option<u32>) {
        let def = AchDef {
            id: id.into(),
            name: format!("Nome {id}"),
            desc: String::new(),
            icon: String::new(),
            icon_locked: String::new(),
            protected,
        };
        (def, saved, None)
    }

    fn stat(value: StatValue, increment_only: bool, protected: bool) -> (StatDef, StatValue) {
        let kind = match value {
            StatValue::Int(_) => StatKind::Int,
            StatValue::Float(_) => StatKind::Float,
        };
        (StatDef { id: "s".into(), name: "S".into(), kind, increment_only, protected }, value)
    }

    fn achievements() -> Snapshot {
        Snapshot {
            achievements: vec![ach("a", false, false), ach("b", true, false), ach("c", false, true)],
            stats: vec![],
        }
    }

    fn one_stat(value: StatValue, increment_only: bool, protected: bool) -> Session {
        Session::new(Snapshot { achievements: vec![], stats: vec![stat(value, increment_only, protected)] })
    }

    #[test]
    fn edits_survive_filter_and_search() {
        let mut s = Session::new(achievements());
        s.set(0, true);
        assert_eq!(s.visible(Filter::All, "nome B"), [1]);
        assert_eq!(s.visible(Filter::Unlocked, ""), [1]);
        assert_eq!(s.changes().len(), 1);
    }

    #[test]
    fn filter_uses_saved_state() {
        let mut s = Session::new(achievements());
        s.set(0, true);
        assert_eq!(s.visible(Filter::Locked, ""), [0, 2]);
    }

    #[test]
    fn bulk_skips_protected() {
        let mut s = Session::new(achievements());
        s.bulk(&[0, 1, 2], Bulk::Invert);
        assert_eq!(s.achievements.iter().map(|a| a.on).collect::<Vec<_>>(), [true, false, false]);
    }

    #[test]
    fn rebase_keeps_pending() {
        let mut s = Session::new(achievements());
        s.set(0, true);
        s.rebase(achievements());
        assert_eq!(s.changes(), [Change::Ach { id: "a".into(), name: "Nome a".into(), on: true }]);
    }

    #[test]
    fn rebase_drops_applied() {
        let mut s = Session::new(achievements());
        s.set(0, true);
        let mut fresh = achievements();
        fresh.achievements[0].1 = true;
        s.rebase(fresh);
        assert!(s.changes().is_empty());
    }

    #[test]
    fn stat_accepts_comma() {
        let mut s = one_stat(StatValue::Float(0.0), false, false);
        s.set_stat(0, "1,5").unwrap();
        assert_eq!(s.stats[0].value, StatValue::Float(1.5));
        assert_eq!(s.stats[0].value.to_string(), "1,5");
    }

    #[test]
    fn stat_rejects_bad_input() {
        for text in ["NaN", "inf", "", "1e99", "abc"] {
            let mut s = one_stat(StatValue::Float(0.0), false, false);
            assert_eq!(s.set_stat(0, text), Err(StatInputError::Invalid), "{text}");
        }
        for text in ["1.5", "99999999999", ""] {
            let mut s = one_stat(StatValue::Int(0), false, false);
            assert_eq!(s.set_stat(0, text), Err(StatInputError::Invalid), "{text}");
        }
    }

    #[test]
    fn increment_only_rejects_lower() {
        let mut s = one_stat(StatValue::Int(5), true, false);
        assert_eq!(s.set_stat(0, "4"), Err(StatInputError::OnlyIncreases));
        assert_eq!(s.set_stat(0, "6"), Ok(()));
        assert_eq!(s.set_stat(0, "5"), Ok(()));
        assert!(s.changes().is_empty());
    }

    #[test]
    fn protected_stat_rejects_change() {
        let mut s = one_stat(StatValue::Int(5), false, true);
        assert_eq!(s.set_stat(0, "6"), Err(StatInputError::Protected));
        assert_eq!(s.set_stat(0, "5"), Ok(()));
    }
}
