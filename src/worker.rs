//! Thread dona da conexão com a Steam. Só ela lê e grava.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use crate::library::{Game, GameType, fold, parse_list};
use crate::schema::{self, StatKind};
use crate::session::{Change, Snapshot, StatValue};
use crate::steam::{Steam, SteamError, SteamEvent};

const PUMP: Duration = Duration::from_millis(100);
const ASSETS: &str = "https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps";
const COMMUNITY: &str = "https://cdn.steamstatic.com/steamcommunity/public/images/apps";

#[derive(Debug, Clone)]
pub enum Cmd {
    LoadGames,
    OpenById(u32),
    CoverUrl(u32),
    LoadGame,
    Save(Vec<Change>),
    Reset { achievements_too: bool },
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    Rejected(i32),
    Failed,
    Unconfirmed,
}

impl SaveOutcome {
    /// Só nestes casos a releitura mostra o que está na conta. Nos outros, a Steam
    /// pode devolver o que enviamos sem que tenha sido aceito.
    pub fn rereads(self) -> bool {
        matches!(self, Self::Saved | Self::Rejected(8) | Self::Failed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadError {
    Request,
    Steam(i32),
    Schema,
    Timeout,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Connected,
    ConnectFailed(SteamError),
    Games(Vec<Game>),
    GamesFailed,
    GameNamed { id: u32, name: String },
    CanOpen { id: u32, owned: bool },
    CoverUrl { id: u32, url: Option<String> },
    GameLoaded { name: String, snapshot: Snapshot },
    GameFailed(LoadError),
    SaveDone(SaveOutcome),
    ResetDone(SaveOutcome),
}

pub struct Config {
    /// Jogo aberto; `None` na lista de jogos.
    pub app: Option<u32>,
    /// Prazo para a Steam responder.
    pub timeout: Duration,
    /// Baixa o XML com a lista de jogos.
    pub list: fn() -> Option<String>,
}

pub fn spawn(
    connect: impl FnOnce() -> Result<Box<dyn Steam>, SteamError> + Send + 'static,
    config: Config,
    emit: impl Fn(Event) + Send + 'static,
) -> Sender<Cmd> {
    let (sender, commands) = channel();
    std::thread::spawn(move || match connect() {
        Ok(steam) => {
            emit(Event::Connected);
            Worker { steam, config, emit }.run(commands);
        }
        Err(error) => emit(Event::ConnectFailed(error)),
    });
    sender
}

struct Worker<E> {
    steam: Box<dyn Steam>,
    config: Config,
    emit: E,
}

impl<E: Fn(Event)> Worker<E> {
    fn run(&self, commands: Receiver<Cmd>) {
        loop {
            match commands.recv_timeout(PUMP) {
                Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(command) => {
                    if !self.handle(command) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.pump();
        }
    }

    /// Devolve `false` quando é preciso reconectar antes de continuar: uma resposta
    /// atrasada seria confundida com a do próximo pedido.
    fn handle(&self, command: Cmd) -> bool {
        match command {
            Cmd::LoadGames => (self.emit)(self.games().map_or(Event::GamesFailed, Event::Games)),
            Cmd::OpenById(id) => {
                (self.emit)(Event::CanOpen { id, owned: self.steam.owns(id) });
            }
            Cmd::CoverUrl(id) => (self.emit)(Event::CoverUrl { id, url: self.cover_url(id) }),
            Cmd::LoadGame => self.reload(),
            Cmd::Save(changes) => {
                let outcome = self.save(&changes);
                (self.emit)(Event::SaveDone(outcome));
                if outcome.rereads() {
                    self.reload();
                }
                return outcome != SaveOutcome::Unconfirmed;
            }
            Cmd::Reset { achievements_too } => {
                self.pump();
                // `reset` pode já enviar; o `store` garante que haja uma resposta.
                let sent = self.steam.reset(achievements_too) && self.steam.store();
                (self.emit)(Event::ResetDone(if sent {
                    self.stored()
                } else {
                    SaveOutcome::Failed
                }));
                return false;
            }
            Cmd::Stop => return false,
        }
        true
    }

    fn games(&self) -> Option<Vec<Game>> {
        let list = parse_list(&(self.config.list)()?).ok()?;
        let mut games: Vec<Game> = list
            .into_iter()
            .filter(|(id, _)| self.steam.owns(*id))
            .map(|(id, kind)| self.game(id, kind))
            .collect();
        games.sort_by_cached_key(|g| fold(&g.name));
        games.dedup_by_key(|g| g.id);
        Some(games)
    }

    fn game(&self, id: u32, kind: GameType) -> Game {
        Game { id, name: self.name(id), kind }
    }

    fn name(&self, id: u32) -> String {
        self.steam.app_data(id, "name").unwrap_or_else(|| format!("Jogo {id}"))
    }

    fn cover_url(&self, id: u32) -> Option<String> {
        let capsule = |language: &str| self.steam.app_data(id, &format!("small_capsule/{language}"));
        if let Some(file) = capsule(&self.steam.language()).or_else(|| capsule("english")) {
            return Some(format!("{ASSETS}/{id}/{file}"));
        }
        let logo = self.steam.app_data(id, "logo")?;
        Some(format!("{COMMUNITY}/{id}/{logo}.jpg"))
    }

    fn reload(&self) {
        let Some(app) = self.config.app else { return };
        (self.emit)(match self.snapshot(app) {
            Ok(snapshot) => Event::GameLoaded { name: self.name(app), snapshot },
            Err(error) => Event::GameFailed(error),
        });
    }

    fn snapshot(&self, app: u32) -> Result<Snapshot, LoadError> {
        self.pump(); // Descarta respostas atrasadas de pedidos anteriores.
        if !self.steam.request_stats() {
            return Err(LoadError::Request);
        }
        let reply = self.wait(|event| match event {
            SteamEvent::StatsReceived { game, result } if *game == u64::from(app) => Some(*result),
            _ => None,
        });
        match reply {
            Some(1) => {}
            Some(code) => return Err(LoadError::Steam(code)),
            None => return Err(LoadError::Timeout),
        }
        let bytes = self.steam.schema_bytes(app).map_err(|_| LoadError::Schema)?;
        let schema =
            schema::load(&bytes, app, &self.steam.language()).map_err(|_| LoadError::Schema)?;
        Ok(Snapshot {
            achievements: schema
                .achievements
                .into_iter()
                .filter_map(|def| {
                    let (on, time) = self.steam.achievement(&def.id)?;
                    Some((def, on, (on && time > 0).then_some(time)))
                })
                .collect(),
            stats: schema
                .stats
                .into_iter()
                .filter_map(|def| {
                    let value = match def.kind {
                        StatKind::Int => StatValue::Int(self.steam.stat_int(&def.id)?),
                        StatKind::Float => StatValue::Float(self.steam.stat_float(&def.id)?),
                    };
                    Some((def, value))
                })
                .collect(),
        })
    }

    fn save(&self, changes: &[Change]) -> SaveOutcome {
        if changes.is_empty() {
            return SaveOutcome::Failed;
        }
        self.pump();
        let applied = changes.iter().take_while(|c| self.apply(c, false)).count();
        if applied < changes.len() || !self.steam.store() {
            // Desfaz na memória da Steam, para nada parcial ser enviado depois.
            let undone = changes[..applied].iter().filter(|c| self.apply(c, true)).count();
            return if undone == applied { SaveOutcome::Failed } else { SaveOutcome::Unconfirmed };
        }
        self.stored()
    }

    fn stored(&self) -> SaveOutcome {
        match self.wait(|event| match event {
            SteamEvent::StatsStored { game, result } if self.config.app.map(u64::from) == Some(*game) => Some(*result),
            _ => None,
        }) {
            Some(1) => SaveOutcome::Saved,
            Some(code) => SaveOutcome::Rejected(code),
            None => SaveOutcome::Unconfirmed,
        }
    }

    fn apply(&self, change: &Change, undo: bool) -> bool {
        match change {
            Change::Ach { id, on, .. } => self.steam.set_achievement(id, *on != undo),
            Change::Stat { id, from, to, .. } => match if undo { from } else { to } {
                StatValue::Int(v) => self.steam.set_stat_int(id, *v),
                StatValue::Float(v) => self.steam.set_stat_float(id, *v),
            },
        }
    }

    fn wait(&self, wanted: impl Fn(&SteamEvent) -> Option<i32>) -> Option<i32> {
        let limit = Instant::now() + self.config.timeout;
        loop {
            let events = self.steam.poll();
            events.iter().for_each(|e| self.notice(e));
            if let Some(result) = events.iter().find_map(&wanted) {
                return Some(result);
            }
            if Instant::now() >= limit {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn pump(&self) {
        self.steam.poll().iter().for_each(|e| self.notice(e));
    }

    fn notice(&self, event: &SteamEvent) {
        if let SteamEvent::AppData(id) = event
            && self.config.app.is_none()
            && let Some(name) = self.steam.app_data(*id, "name")
        {
            (self.emit)(Event::GameNamed { id: *id, name });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeSteam, LIST};
    use crate::session::Session;
    use std::sync::atomic::Ordering;

    const APP: u32 = 410210;

    fn run(setup: fn(&mut FakeSteam), app: Option<u32>, commands: Vec<Cmd>) -> (Vec<Event>, usize) {
        let mut fake = FakeSteam::new(APP);
        setup(&mut fake);
        let stores = fake.stores.clone();
        let (tx, rx) = channel();
        let config =
            Config { app, timeout: Duration::from_millis(50), list: || Some(LIST.to_string()) };
        let sender = spawn(move || Ok(Box::new(fake)), config, move |e| tx.send(e).unwrap());
        for command in commands.into_iter().chain([Cmd::Stop]) {
            // A thread pode já ter encerrado depois de um salvamento sem confirmação.
            let _ = sender.send(command);
        }
        (rx.iter().collect(), stores.load(Ordering::SeqCst))
    }

    fn unlock(name: &str) -> Change {
        Change::Ach { id: name.into(), name: name.into(), on: true }
    }

    fn outcome(events: &[Event]) -> SaveOutcome {
        events.iter().find_map(|e| if let Event::SaveDone(o) = e { Some(*o) } else { None }).unwrap()
    }

    fn last_snapshot(events: Vec<Event>) -> Snapshot {
        let loaded = |e| if let Event::GameLoaded { snapshot, .. } = e { Some(snapshot) } else { None };
        events.into_iter().rev().find_map(loaded).unwrap()
    }

    #[test]
    fn lists_owned_games_sorted() {
        let (events, _) = run(|_| {}, None, vec![Cmd::LoadGames]);
        let Event::Games(games) = &events[1] else { panic!("{events:?}") };
        assert_eq!(games.len(), 10);
        assert_eq!(games[0].name, "Corrida Neon");
    }

    #[test]
    fn save_reports_saved_only_after_reply() {
        let (events, stores) = run(|_| {}, Some(APP), vec![Cmd::Save(vec![unlock("Velho amigo")])]);
        assert_eq!((outcome(&events), stores), (SaveOutcome::Saved, 1));
        assert!(last_snapshot(events).achievements.iter().any(|a| a.0.id == "Velho amigo" && a.1));
    }

    #[test]
    fn rejected_save_is_not_saved() {
        let (events, _) =
            run(|f| f.store_result = Some(8), Some(APP), vec![Cmd::Save(vec![unlock("Velho amigo")])]);
        assert_eq!(outcome(&events), SaveOutcome::Rejected(8));
    }

    #[test]
    fn silent_steam_is_unconfirmed() {
        let (events, _) =
            run(|f| f.store_result = None, Some(APP), vec![Cmd::Save(vec![unlock("Velho amigo")])]);
        assert_eq!(outcome(&events), SaveOutcome::Unconfirmed);
    }

    #[test]
    fn set_failure_never_stores_and_keeps_edits() {
        let mut session = Session::new(last_snapshot(run(|_| {}, Some(APP), vec![Cmd::LoadGame]).0));
        session.set(5, true);
        session.set(7, true);
        let changes = session.changes();
        let (events, stores) = run(
            |f| f.refuse = Some("Fim da neblina".into()),
            Some(APP),
            vec![Cmd::Save(changes.clone())],
        );
        assert_eq!((outcome(&events), stores), (SaveOutcome::Failed, 0));
        session.rebase(last_snapshot(events));
        assert_eq!(session.changes(), changes);
    }

    /// Salva com uma Steam que não confirma e devolve o que sobrou na tela.
    fn pending_after(setup: fn(&mut FakeSteam)) -> usize {
        let mut session = Session::new(last_snapshot(run(|_| {}, Some(APP), vec![Cmd::LoadGame]).0));
        session.set(5, true);
        let (events, _) = run(setup, Some(APP), vec![Cmd::Save(session.changes())]);
        for event in events {
            if let Event::GameLoaded { snapshot, .. } = event {
                session.rebase(snapshot);
            }
        }
        session.changes().len()
    }

    #[test]
    fn unconfirmed_or_rejected_save_keeps_edits() {
        assert_eq!(pending_after(|f| f.store_result = None), 1);
        assert_eq!(pending_after(|f| f.store_result = Some(8)), 1);
        assert_eq!(pending_after(|f| f.store_result = Some(2)), 1);
        assert_eq!(pending_after(|_| {}), 0);
    }

    #[test]
    fn nothing_is_saved_after_an_unconfirmed_save() {
        let save = || Cmd::Save(vec![unlock("Velho amigo")]);
        let (_, stores) = run(|f| f.store_result = None, Some(APP), vec![save(), save()]);
        assert_eq!(stores, 1);
    }

    #[test]
    fn reset_waits_for_reply() {
        let reset = || vec![Cmd::Reset { achievements_too: true }];
        let (events, _) = run(|f| f.store_result = None, Some(APP), reset());
        assert!(events.contains(&Event::ResetDone(SaveOutcome::Unconfirmed)), "{events:?}");
        let (events, _) = run(|_| {}, Some(APP), reset());
        assert!(events.contains(&Event::ResetDone(SaveOutcome::Saved)), "{events:?}");
    }

    #[test]
    fn other_game_event_is_ignored() {
        let (events, _) = run(
            |f| f.noise.set(true),
            Some(APP),
            vec![Cmd::LoadGame, Cmd::Save(vec![unlock("Velho amigo")])],
        );
        assert!(matches!(events[1], Event::GameLoaded { .. }), "{events:?}");
        assert_eq!(outcome(&events), SaveOutcome::Saved);
    }
}
