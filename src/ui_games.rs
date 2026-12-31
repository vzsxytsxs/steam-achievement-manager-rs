use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::process::{Child, Command};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use crate::images::{self, Pixels};
use crate::library::{Game, GameType, fold, search, unlisted_id};
use crate::ui::{GameCard, GameRow, GamesWindow, config, connect, connect_error_text, image, tint};
use crate::worker::{self, Cmd, Event};

const KINDS: [Option<GameType>; 5] =
    [None, Some(GameType::Game), Some(GameType::Demo), Some(GameType::Mod), Some(GameType::Other)];

/// Processos dos jogos abertos, para não abrir o mesmo duas vezes.
#[derive(Default)]
pub struct OpenGames(HashMap<u32, Child>);

impl OpenGames {
    pub fn open(
        &mut self,
        id: u32,
        launch: impl FnOnce() -> std::io::Result<Child>,
    ) -> std::io::Result<bool> {
        if let Some(child) = self.0.get_mut(&id)
            && child.try_wait()?.is_none()
        {
            return Ok(false);
        }
        self.0.insert(id, launch()?);
        Ok(true)
    }
}

struct State {
    demo: bool,
    /// Descarta avisos de uma conexão anterior.
    generation: u32,
    worker: Sender<Cmd>,
    images: Sender<String>,
    games: Vec<Game>,
    /// Texto no lugar da lista: carregando ou erro.
    problem: Option<(String, bool)>,
    covers: HashMap<u32, Image>,
    asked: HashSet<u32>,
    urls: HashMap<String, u32>,
    rows: Vec<Rc<VecModel<GameCard>>>,
    checked_id: Option<(u32, bool)>,
    open: OpenGames,
    last_open: Option<(u32, Instant)>,
}

struct Ui {
    window: GamesWindow,
    state: RefCell<State>,
}

thread_local!(static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) });

fn on_ui(action: impl FnOnce(&Ui) + Send + 'static) {
    // Só falha quando a janela já fechou, e aí não há o que atualizar.
    let _ = slint::invoke_from_event_loop(move || {
        let ui = UI.with_borrow(|ui| ui.clone());
        if let Some(ui) = ui {
            action(&ui);
        }
    });
}

fn start_worker(demo: bool, generation: u32) -> Sender<Cmd> {
    let sender = worker::spawn(move || connect(None, demo), config(None, demo), move |event| {
        on_ui(move |ui| {
            if ui.state.borrow().generation == generation {
                ui.handle(event);
            }
        });
    });
    // Se a conexão falhar, o pedido some junto com a thread e a tela avisa.
    let _ = sender.send(Cmd::LoadGames);
    sender
}

pub fn run(demo: bool) -> Result<(), slint::PlatformError> {
    let window = GamesWindow::new()?;
    let state = State {
        demo,
        generation: 0,
        worker: start_worker(demo, 0),
        images: images::spawn(|url, pixels| on_ui(move |ui| ui.cover_ready(&url, pixels))),
        games: vec![],
        problem: Some(("Carregando jogos...".into(), false)),
        covers: HashMap::new(),
        asked: HashSet::new(),
        urls: HashMap::new(),
        rows: vec![],
        checked_id: None,
        open: OpenGames::default(),
        last_open: None,
    };
    let ui = Rc::new(Ui { window, state: RefCell::new(state) });
    UI.set(Some(ui.clone()));

    ui.window.on_filter_changed(|| with(Ui::show));
    ui.window.on_reload(|| with(Ui::reload));
    ui.window.on_open(|id| with(|ui| ui.open(id as u32)));
    ui.window.on_need_cover(|id| with(|ui| ui.need_cover(id as u32)));
    ui.show();
    let result = ui.window.run();
    let _ = ui.state.borrow().worker.send(Cmd::Stop);
    UI.set(None);
    result
}

fn with(action: impl FnOnce(&Ui)) {
    if let Some(ui) = UI.with_borrow(|ui| ui.clone()) {
        action(&ui);
    }
}

impl Ui {
    fn handle(&self, event: Event) {
        let mut state = self.state.borrow_mut();
        match event {
            Event::Games(games) => {
                state.games = games;
                state.problem = None;
                self.window.set_loading(false);
            }
            Event::GamesFailed => {
                state.problem = Some((
                    "Não foi possível baixar a lista de jogos. Confira a internet e o firewall. Você ainda pode buscar pelo ID.".into(),
                    true,
                ));
                self.window.set_loading(false);
            }
            Event::ConnectFailed(error) => {
                state.problem = Some((connect_error_text(error), true));
                self.window.set_loading(false);
            }
            Event::GameNamed { id, name } => {
                let Some(game) = state.games.iter_mut().find(|g| g.id == id) else { return };
                if game.name == name {
                    return;
                }
                game.name = name;
                state.games.sort_by_cached_key(|g| fold(&g.name));
            }
            Event::CanOpen { id, owned } => state.checked_id = Some((id, owned)),
            Event::CoverUrl { id, url } => {
                if let Some(url) = url {
                    state.urls.insert(url.clone(), id);
                    let _ = state.images.send(url);
                }
                return;
            }
            _ => return,
        }
        drop(state);
        self.show();
    }

    fn show(&self) {
        let mut state = self.state.borrow_mut();
        let query = self.window.get_query();
        let kind = KINDS.get(self.window.get_kind() as usize).copied().flatten();
        let found = search(&state.games, &query, kind);
        let count = found.len();
        let cards: Vec<GameCard> = found
            .into_iter()
            .map(|game| {
                let cover = state.covers.get(&game.id);
                GameCard {
                    id: game.id as i32,
                    name: (&game.name).into(),
                    tint: tint(game.id),
                    ready: cover.is_some(),
                    cover: cover.cloned().unwrap_or_default(),
                }
            })
            .collect();
        let columns = self.window.get_columns().max(1) as usize;
        state.rows = cards.chunks(columns).map(|c| Rc::new(VecModel::from(c.to_vec()))).collect();
        let rows: Vec<GameRow> =
            state.rows.iter().map(|r| GameRow { cards: ModelRc::from(r.clone()) }).collect();

        let mut open_id = 0;
        let (message, retry) = match (&state.problem, unlisted_id(&state.games, &query)) {
            // Sem carregar a lista ou com ela pronta, um ID desconhecido pode ser aberto.
            (problem, Some(id)) if count == 0 && !self.window.get_loading() => {
                match state.checked_id {
                    Some((checked, true)) if checked == id => {
                        open_id = id as i32;
                        (format!("O jogo {id} não está na lista, mas é da sua conta."), false)
                    }
                    Some((checked, false)) if checked == id => {
                        (format!("O jogo {id} não está na sua conta."), false)
                    }
                    _ => {
                        let sent = state.worker.send(Cmd::OpenById(id)).is_ok();
                        match problem {
                            Some((text, retry)) if !sent => (text.clone(), *retry),
                            _ => ("Procurando...".into(), false),
                        }
                    }
                }
            }
            (Some((text, retry)), _) => (text.clone(), *retry),
            (None, _) if state.games.is_empty() => ("Nenhum jogo encontrado na sua conta.".into(), true),
            (None, _) if count == 0 => {
                ("Nenhum jogo encontrado. Confira o nome, o ID ou o tipo escolhido.".into(), false)
            }
            _ => (String::new(), false),
        };
        let total = state.games.len();
        drop(state);

        self.window.set_message(message.into());
        self.window.set_can_retry(retry);
        self.window.set_open_id(open_id);
        self.window.set_status(format!("{count} de {total} jogos").into());
        self.window.set_rows(ModelRc::new(VecModel::from(rows)));
    }

    fn reload(&self) {
        let mut state = self.state.borrow_mut();
        let _ = state.worker.send(Cmd::Stop);
        state.generation += 1;
        state.worker = start_worker(state.demo, state.generation);
        state.problem = Some(("Carregando jogos...".into(), false));
        state.games.clear();
        state.checked_id = None;
        let covers: HashSet<u32> = state.covers.keys().copied().collect();
        state.asked = covers; // Tenta de novo só as capas que faltam.
        drop(state);
        self.window.set_loading(true);
        self.show();
    }

    fn need_cover(&self, id: u32) {
        let mut state = self.state.borrow_mut();
        if state.asked.insert(id) {
            let _ = state.worker.send(Cmd::CoverUrl(id));
        }
    }

    fn cover_ready(&self, url: &str, pixels: Option<Pixels>) {
        let Some(pixels) = pixels else { return };
        let mut state = self.state.borrow_mut();
        let Some(id) = state.urls.remove(url) else { return };
        let cover = image(&pixels);
        state.covers.insert(id, cover.clone());
        let rows = state.rows.clone();
        drop(state);
        for row in rows {
            let Some(index) = row.iter().position(|c| c.id == id as i32) else { continue };
            let mut card = row.row_data(index).unwrap();
            card.cover = cover;
            card.ready = true;
            row.set_row_data(index, card);
            return;
        }
    }

    fn open(&self, id: u32) {
        let mut state = self.state.borrow_mut();
        // O segundo clique de um clique duplo não merece aviso.
        if state.last_open.is_some_and(|(last, at)| last == id && at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        state.last_open = Some((id, Instant::now()));
        let demo = state.demo;
        let opened = state.open.open(id, || {
            let mut command = Command::new(std::env::current_exe()?);
            if demo {
                command.arg("--demo");
            }
            command.arg(id.to_string()).spawn()
        });
        drop(state);
        match opened {
            Ok(true) => {}
            Ok(false) => self.window.set_notice("Este jogo já está aberto em outra janela.".into()),
            Err(error) => {
                self.window.set_notice(format!("Não foi possível abrir o jogo: {error}").into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_game_opens_once() {
        let mut open = OpenGames::default();
        let wait = || Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn();
        assert!(open.open(1, wait).unwrap());
        assert!(!open.open(1, || panic!("abriu duas vezes")).unwrap());
        assert!(open.open(2, wait).unwrap());
        for child in open.0.values_mut() {
            child.kill().unwrap();
            child.wait().unwrap();
        }
        assert!(open.open(1, wait).unwrap());
        open.0.get_mut(&1).unwrap().kill().unwrap();
    }
}
