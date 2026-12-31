//! Steam de mentira para o modo de demonstração e os testes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::kv::{branch, file, leaf, number};
use crate::steam::{Steam, SteamEvent};

pub const LIST: &str = r#"<games>
<game>410210</game><game>528340</game><game>615020</game><game>702110</game><game>733900</game>
<game>810450</game><game>846700</game><game type="demo">410219</game><game type="mod">702118</game>
<game type="junk">900010</game></games>"#;

const NAMES: [(u32, &str); 11] = [
    (410210, "Farol do Norte"),
    (528340, "Última Colheita"),
    (615020, "Órbita Baixa"),
    (702110, "Mina 47"),
    (733900, "Reino de Sal"),
    (810450, "Corrida Neon"),
    (846700, "Trilha Perdida"),
    (410219, "Farol do Norte: Demo"),
    (702118, "Mina 47: Abismo"),
    (900010, "Servidor de Testes"),
    (480, "Spacewar"),
];

/// Nome, descrição, quando foi desbloqueada e se é protegida.
const ACHIEVEMENTS: [(&str, &str, u32, bool); 8] = [
    ("Primeira luz", "Acenda o farol pela primeira vez.", 1_773_334_800, false),
    ("Mar aberto", "Navegue além do recife.", 1_773_507_600, false),
    ("Sem naufrágios", "Termine um capítulo sem perder nenhum barco.", 0, false),
    ("Colecionador de conchas", "Encontre as 30 conchas.", 0, false),
    ("Noite longa", "Sobreviva à tempestade de inverno.", 1_775_149_200, false),
    ("Velho amigo", "Converse com o faroleiro todos os dias.", 0, false),
    ("Campeão da temporada", "Vença um evento oficial.", 0, true),
    ("Fim da neblina", "Conclua a história.", 0, false),
];

const STATS: [(&str, i32, i32); 4] = [
    ("Horas navegadas", 37, 0),
    ("Barcos resgatados", 112, 0),
    ("Conchas encontradas", 18, 0),
    ("Pontuação oficial", 2400, 2),
];

type Progress = (HashMap<String, (bool, u32)>, HashMap<String, i32>);

/// Progresso da demonstração, para sobreviver a uma reconexão.
static DEMO: Mutex<Option<Progress>> = Mutex::new(None);

pub struct FakeSteam {
    app: u32,
    achievements: RefCell<HashMap<String, (bool, u32)>>,
    stats: RefCell<HashMap<String, i32>>,
    events: RefCell<Vec<SteamEvent>>,
    /// O que o servidor tem; a Steam volta para isto quando recusa com o código 8.
    server: RefCell<Progress>,
    /// `set_*` desta conquista ou estatística falha.
    pub refuse: Option<String>,
    /// Resultado de `StatsStored`; `None` simula a Steam sem responder.
    pub store_result: Option<i32>,
    /// Envia antes uma resposta de outro jogo.
    pub noise: Cell<bool>,
    pub stores: Arc<AtomicUsize>,
    demo: bool,
}

impl FakeSteam {
    pub fn new(app: u32) -> Self {
        let achievements: HashMap<_, _> =
            ACHIEVEMENTS.iter().map(|a| (a.0.to_string(), (a.2 > 0, a.2))).collect();
        let stats: HashMap<_, _> = STATS.iter().map(|s| (s.0.to_string(), s.1)).collect();
        Self {
            app,
            server: RefCell::new((achievements.clone(), stats.clone())),
            achievements: RefCell::new(achievements),
            stats: RefCell::new(stats),
            events: RefCell::default(),
            refuse: None,
            store_result: Some(1),
            noise: Cell::new(false),
            stores: Arc::default(),
            demo: false,
        }
    }

    pub fn demo(app: u32) -> Self {
        let mut fake = Self::new(app);
        fake.demo = true;
        if let Some(progress) = DEMO.lock().unwrap().clone() {
            fake.achievements.replace(progress.0.clone());
            fake.stats.replace(progress.1.clone());
            fake.server.replace(progress);
        }
        fake
    }

    fn refuses(&self, id: &str) -> bool {
        self.refuse.as_deref() == Some(id)
    }
}

impl Steam for FakeSteam {
    fn owns(&self, app: u32) -> bool {
        NAMES.iter().any(|n| n.0 == app)
    }

    fn app_data(&self, app: u32, key: &str) -> Option<String> {
        let name = NAMES.iter().find(|n| n.0 == app && key == "name")?;
        Some(name.1.into())
    }

    fn language(&self) -> String {
        "brazilian".into()
    }

    fn request_stats(&self) -> bool {
        let mut events = self.events.borrow_mut();
        if self.noise.get() {
            events.push(SteamEvent::StatsReceived { game: 1, result: 2 });
        }
        events.push(SteamEvent::StatsReceived { game: self.app.into(), result: 1 });
        true
    }

    fn poll(&self) -> Vec<SteamEvent> {
        self.events.take()
    }

    fn schema_bytes(&self, app: u32) -> std::io::Result<Vec<u8>> {
        let bits = ACHIEVEMENTS.iter().enumerate().map(|(i, (name, desc, _, protected))| {
            branch(&i.to_string(), vec![
                leaf("name", name),
                number("permission", *protected as i32),
                branch("display", vec![leaf("name", name), leaf("desc", desc)]),
            ])
        });
        let mut stats = vec![branch("1", vec![leaf("type", "ACHIEVEMENTS"), branch("bits", bits.collect())])];
        stats.extend(STATS.iter().enumerate().map(|(i, (name, _, permission))| {
            branch(&(i + 2).to_string(), vec![
                leaf("type", "INT"),
                leaf("name", name),
                number("permission", *permission),
            ])
        }));
        Ok(file(&branch(&app.to_string(), vec![branch("stats", stats)])))
    }

    fn achievement(&self, id: &str) -> Option<(bool, u32)> {
        self.achievements.borrow().get(id).copied()
    }

    fn stat_int(&self, id: &str) -> Option<i32> {
        self.stats.borrow().get(id).copied()
    }

    fn stat_float(&self, _id: &str) -> Option<f32> {
        None
    }

    fn set_achievement(&self, id: &str, on: bool) -> bool {
        if self.refuses(id) {
            return false;
        }
        self.achievements.borrow_mut().insert(id.into(), (on, 0));
        true
    }

    fn set_stat_int(&self, id: &str, value: i32) -> bool {
        if self.refuses(id) {
            return false;
        }
        self.stats.borrow_mut().insert(id.into(), value);
        true
    }

    fn set_stat_float(&self, _id: &str, _value: f32) -> bool {
        false
    }

    fn store(&self) -> bool {
        self.stores.fetch_add(1, Ordering::SeqCst);
        if self.store_result == Some(8) {
            let (achievements, stats) = self.server.borrow().clone();
            self.achievements.replace(achievements);
            self.stats.replace(stats);
        } else {
            self.server.replace((self.achievements.borrow().clone(), self.stats.borrow().clone()));
            if self.demo {
                *DEMO.lock().unwrap() = Some(self.server.borrow().clone());
            }
        }
        let mut events = self.events.borrow_mut();
        if self.noise.get() {
            events.push(SteamEvent::StatsStored { game: 1, result: 2 });
        }
        events.extend(
            self.store_result.map(|result| SteamEvent::StatsStored { game: self.app.into(), result }),
        );
        true
    }

    fn reset(&self, achievements_too: bool) -> bool {
        self.stats.borrow_mut().values_mut().for_each(|v| *v = 0);
        if achievements_too {
            self.achievements.borrow_mut().values_mut().for_each(|a| *a = (false, 0));
        }
        true
    }
}
