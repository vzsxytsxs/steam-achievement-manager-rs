use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::Sender;

use chrono::{Local, TimeZone};
use slint::{CloseRequestResponse, ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use crate::images::{self, Pixels, icon_url};
use crate::session::{Ach, Bulk, Change, Filter, Session, StatInputError};
use crate::ui::{AchRow, Ask, GameWindow, StatRow, config, connect, connect_error_text, image, tint};
use crate::worker::{self, Cmd, Event, LoadError, SaveOutcome};

const UPDATING: &str = "Atualizando...";

pub fn change_text(change: &Change) -> String {
    match change {
        Change::Ach { name, on: true, .. } => format!("Desbloquear: {name}"),
        Change::Ach { name, on: false, .. } => format!("Bloquear: {name}"),
        Change::Stat { name, from, to, .. } => format!("{name}: {from} → {to}"),
    }
}

pub fn outcome_text(outcome: &SaveOutcome) -> String {
    match outcome {
        SaveOutcome::Saved => "Alterações salvas na Steam.".into(),
        SaveOutcome::Rejected(code) => {
            format!("A Steam recusou parte das alterações (código {code}).")
        }
        SaveOutcome::Failed => "Não foi possível salvar. Suas alterações continuam aqui.".into(),
        SaveOutcome::Unconfirmed => {
            "A Steam não confirmou o salvamento. Clique em Atualizar para conferir.".into()
        }
    }
}

fn load_error_text(error: LoadError) -> String {
    match error {
        LoadError::Schema => "Não foi possível ler as conquistas deste jogo.".into(),
        LoadError::Timeout => "A Steam não respondeu. Confira se ela está aberta.".into(),
        LoadError::Request => "A Steam não aceitou o pedido. Confira se ela está aberta.".into(),
        LoadError::Steam(2) => "Este jogo não tem conquistas, ou a Steam não encontrou dados dele na sua conta.".into(),
        LoadError::Steam(code) => format!("A Steam respondeu com um erro (código {code})."),
    }
}

fn state_text(a: &Ach) -> String {
    match (a.def.protected, a.on != a.saved, a.on) {
        (true, ..) => "Protegida pelo jogo".into(),
        (_, true, true) => "Será desbloqueada".into(),
        (_, true, false) => "Será bloqueada".into(),
        (_, false, false) => "Bloqueada".into(),
        (_, false, true) => a
            .unlocked_at
            .and_then(|t| Local.timestamp_opt(t.into(), 0).single())
            .map_or("Desbloqueada".into(), |t| format!("Desbloqueada em {}", t.format("%d/%m/%Y"))),
    }
}

struct State {
    app: u32,
    demo: bool,
    generation: u32,
    worker: Sender<Cmd>,
    images: Sender<String>,
    session: Option<Session>,
    /// O que está digitado em cada estatística, mesmo que inválido.
    texts: Vec<(String, String)>,
    icons: HashMap<String, Image>,
    asked: HashSet<String>,
    saving: bool,
    /// Exatamente o que o resumo mostrou.
    confirmed: Vec<Change>,
}

struct Ui {
    window: GameWindow,
    achievements: Rc<VecModel<AchRow>>,
    stats: Rc<VecModel<StatRow>>,
    state: RefCell<State>,
}

thread_local!(static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) });

fn with(action: impl FnOnce(&Ui)) {
    if let Some(ui) = UI.with_borrow(|ui| ui.clone()) {
        action(&ui);
    }
}

fn on_ui(action: impl FnOnce(&Ui) + Send + 'static) {
    // Só falha quando a janela já fechou, e aí não há o que atualizar.
    let _ = slint::invoke_from_event_loop(move || with(action));
}

fn start_worker(app: u32, demo: bool, generation: u32) -> Sender<Cmd> {
    let sender =
        worker::spawn(move || connect(Some(app), demo), config(Some(app), demo), move |event| {
            on_ui(move |ui| {
                if ui.state.borrow().generation == generation {
                    ui.handle(event);
                }
            });
        });
    let _ = sender.send(Cmd::LoadGame);
    sender
}

pub fn run(app: u32, demo: bool) -> Result<(), slint::PlatformError> {
    let window = GameWindow::new()?;
    window.set_name(format!("Jogo {app}").into());
    window.set_message("Carregando conquistas...".into());
    let state = State {
        app,
        demo,
        generation: 0,
        worker: start_worker(app, demo, 0),
        images: images::spawn(|url, pixels| on_ui(move |ui| ui.icon_ready(&url, pixels))),
        session: None,
        texts: vec![],
        icons: HashMap::new(),
        asked: HashSet::new(),
        saving: false,
        confirmed: vec![],
    };
    let ui = Rc::new(Ui {
        window,
        achievements: Rc::default(),
        stats: Rc::default(),
        state: RefCell::new(state),
    });
    UI.set(Some(ui.clone()));

    let w = &ui.window;
    w.set_achievements(ModelRc::from(ui.achievements.clone()));
    w.set_stats(ModelRc::from(ui.stats.clone()));
    w.on_refilter(|| with(Ui::show_achievements));
    w.on_toggle(|index| with(|ui| ui.toggle(index as usize)));
    w.on_bulk(|op| with(|ui| ui.bulk([Bulk::On, Bulk::Off, Bulk::Invert][op as usize])));
    w.on_need_icon(|index| with(|ui| ui.need_icon(index as usize)));
    w.on_stat_edited(|index, text| with(|ui| ui.stat_edited(index as usize, &text)));
    w.on_discard(|| with(Ui::discard));
    w.on_request_save(|| with(Ui::request_save));
    w.on_request_reload(|| {
        with(|ui| if ui.dirty() { ui.window.set_ask(Ask::DiscardReload) } else { ui.reload(UPDATING) });
    });
    w.on_save(|| with(Ui::save));
    w.on_reload(|| with(|ui| ui.reload(UPDATING)));
    w.on_reset(|all| {
        with(|ui| ui.send(Cmd::Reset { achievements_too: all }, "Zerando progresso..."));
    });
    w.on_leave(|| with(|ui| ui.window.hide().unwrap_or_default()));
    w.window().on_close_requested(|| {
        let mut response = CloseRequestResponse::HideWindow;
        with(|ui| {
            if ui.state.borrow().saving {
                response = CloseRequestResponse::KeepWindowShown;
            } else if ui.dirty() {
                ui.window.set_ask(Ask::DiscardClose);
                response = CloseRequestResponse::KeepWindowShown;
            }
        });
        response
    });
    let result = ui.window.run();
    let _ = ui.state.borrow().worker.send(Cmd::Stop);
    UI.set(None);
    result
}

impl Ui {
    fn handle(&self, event: Event) {
        match event {
            Event::ConnectFailed(error) => self.fail(connect_error_text(error)),
            Event::GameFailed(error) => self.fail(load_error_text(error)),
            Event::GameLoaded { name, snapshot } => {
                let mut state = self.state.borrow_mut();
                state.saving = false;
                match &mut state.session {
                    Some(session) => session.rebase(snapshot),
                    None => state.session = Some(Session::new(snapshot)),
                }
                drop(state);
                self.window.set_name(name.into());
                self.window.set_message(SharedString::new());
                self.window.set_busy(false);
                self.finish_updating();
                self.show_all();
            }
            Event::SaveDone(outcome) => {
                self.window.set_notice(outcome_text(&outcome).into());
                if !outcome.rereads() {
                    self.state.borrow_mut().saving = false;
                    self.window.set_busy(false);
                }
            }
            Event::ResetDone(done) => {
                if done == SaveOutcome::Saved
                    && let Some(session) = &mut self.state.borrow_mut().session {
                    session.discard();
                }
                self.state.borrow_mut().saving = false;
                self.show_all();
                self.reload(match done {
                    SaveOutcome::Saved => "Progresso zerado.",
                    SaveOutcome::Unconfirmed => "A Steam não confirmou se zerou o progresso.",
                    _ => "A Steam recusou zerar o progresso.",
                });
            }
            _ => {}
        }
    }

    /// Com o jogo já na tela, mantém o que a pessoa marcou e só avisa embaixo.
    fn fail(&self, text: String) {
        let mut state = self.state.borrow_mut();
        state.saving = false;
        let loaded = state.session.is_some();
        drop(state);
        self.window.set_busy(false);
        self.finish_updating();
        if loaded {
            let before = self.window.get_notice();
            self.window.set_notice(format!("{before} {text}").trim().into());
        } else {
            self.window.set_message(text.into());
            self.window.set_can_retry(true);
        }
    }

    fn finish_updating(&self) {
        if self.window.get_notice() == UPDATING {
            self.window.set_notice(SharedString::new());
        }
    }

    fn dirty(&self) -> bool {
        self.window.get_pending() > 0 || self.window.get_invalid()
    }

    fn show_all(&self) {
        let mut state = self.state.borrow_mut();
        let Some(session) = &state.session else { return };
        let texts = session.stats.iter().map(|s| (s.value.to_string(), String::new())).collect();
        let total = session.achievements.len();
        let saved = session.achievements.iter().filter(|a| a.saved).count();
        state.texts = texts;
        drop(state);
        let progress = match total {
            0 => String::new(),
            _ => format!("{saved} de {total} conquistas desbloqueadas"),
        };
        self.window.set_progress(progress.into());
        self.show_achievements();
        self.show_stats();
    }

    fn ach_row(&self, state: &State, index: usize) -> AchRow {
        let a = &state.session.as_ref().unwrap().achievements[index];
        let icon = state.icons.get(icon_file(a));
        AchRow {
            index: index as i32,
            name: (&a.def.name).into(),
            desc: (&a.def.desc).into(),
            state: state_text(a).into(),
            on: a.on,
            changed: a.on != a.saved,
            protected: a.def.protected,
            tint: tint(state.app),
            initial: a.def.name.chars().next().map(String::from).unwrap_or_default().into(),
            ready: icon.is_some(),
            icon: icon.cloned().unwrap_or_default(),
        }
    }

    fn visible(&self, session: &Session) -> Vec<usize> {
        let filter = [Filter::All, Filter::Locked, Filter::Unlocked][self.window.get_filter() as usize];
        session.visible(filter, &self.window.get_query())
    }

    fn show_achievements(&self) {
        let state = self.state.borrow();
        let Some(session) = &state.session else { return };
        let rows: Vec<AchRow> =
            self.visible(session).into_iter().map(|i| self.ach_row(&state, i)).collect();
        drop(state);
        self.achievements.set_vec(rows);
        self.show_pending();
    }

    /// Atualiza as linhas no lugar, para não perder o foco nem a rolagem.
    fn refresh_achievements(&self) {
        for position in 0..self.achievements.row_count() {
            let old = self.achievements.row_data(position).unwrap();
            let new = self.ach_row(&self.state.borrow(), old.index as usize);
            if new != old {
                self.achievements.set_row_data(position, new);
            }
        }
        self.show_pending();
    }

    fn show_stats(&self) {
        let state = self.state.borrow();
        let Some(session) = &state.session else { return };
        let rows: Vec<StatRow> = session
            .stats
            .iter()
            .zip(&state.texts)
            .map(|(s, (text, error))| StatRow {
                name: (&s.def.name).into(),
                note: if s.def.protected {
                    "Protegida pelo jogo".into()
                } else if s.def.increment_only {
                    format!("Valor atual: {} (só aumenta)", s.saved).into()
                } else {
                    format!("Valor atual: {}", s.saved).into()
                },
                text: text.into(),
                error: error.into(),
                changed: s.value != s.saved,
                protected: s.def.protected,
            })
            .collect();
        drop(state);
        if rows.len() != self.stats.row_count() {
            self.stats.set_vec(rows);
        } else {
            for (i, row) in rows.into_iter().enumerate() {
                if self.stats.row_data(i).as_ref() != Some(&row) {
                    self.stats.set_row_data(i, row);
                }
            }
        }
        self.show_pending();
    }

    fn show_pending(&self) {
        let state = self.state.borrow();
        let pending = state.session.as_ref().map_or(0, |s| s.changes().len());
        let invalid = state.texts.iter().any(|(_, error)| !error.is_empty());
        drop(state);
        self.window.set_pending(pending as i32);
        self.window.set_invalid(invalid);
    }

    fn edit(&self, change: impl FnOnce(&mut Session)) {
        if let Some(session) = &mut self.state.borrow_mut().session {
            change(session);
        }
        self.window.set_notice(SharedString::new());
    }

    fn toggle(&self, index: usize) {
        self.edit(|s| {
            let on = !s.achievements[index].on;
            s.set(index, on);
        });
        self.refresh_achievements();
    }

    fn bulk(&self, op: Bulk) {
        self.edit(|s| {
            let visible = self.visible(s);
            s.bulk(&visible, op);
        });
        self.refresh_achievements();
    }

    fn stat_edited(&self, index: usize, text: &str) {
        let mut error = "";
        self.edit(|s| {
            error = match s.set_stat(index, text) {
                Ok(()) => "",
                Err(StatInputError::Invalid) => "Valor inválido",
                Err(StatInputError::Protected) => "Protegida pelo jogo",
                Err(StatInputError::OnlyIncreases) => "Esta estatística só pode aumentar",
            };
        });
        self.state.borrow_mut().texts[index] = (text.into(), error.into());
        self.show_stats();
    }

    fn discard(&self) {
        self.edit(Session::discard);
        self.show_all();
    }

    fn request_save(&self) {
        let mut state = self.state.borrow_mut();
        let changes = state.session.as_ref().map(Session::changes).unwrap_or_default();
        if changes.is_empty() {
            return;
        }
        let lines: Vec<SharedString> = changes.iter().map(|c| change_text(c).into()).collect();
        state.confirmed = changes;
        drop(state);
        self.window.set_summary(ModelRc::new(VecModel::from(lines)));
        self.window.set_ask(Ask::Save);
    }

    fn save(&self) {
        let changes = std::mem::take(&mut self.state.borrow_mut().confirmed);
        self.send(Cmd::Save(changes), "Salvando na Steam...");
    }

    fn send(&self, command: Cmd, notice: &str) {
        let mut state = self.state.borrow_mut();
        if state.worker.send(command).is_err() {
            drop(state);
            self.window.set_notice("É preciso reconectar à Steam. Clique em Atualizar.".into());
            return;
        }
        state.saving = true;
        self.window.set_busy(true);
        self.window.set_notice(notice.into());
    }

    /// Reconecta sempre: a Steam pode ter sido fechada e aberta de novo.
    fn reload(&self, notice: &str) {
        let mut state = self.state.borrow_mut();
        let _ = state.worker.send(Cmd::Stop);
        state.generation += 1;
        state.worker = start_worker(state.app, state.demo, state.generation);
        let icons: HashSet<String> = state.icons.keys().cloned().collect();
        state.asked = icons;
        let loaded = state.session.is_some();
        drop(state);
        self.window.set_busy(true);
        self.window.set_can_retry(false);
        if loaded {
            self.window.set_notice(notice.into());
        } else {
            self.window.set_message("Carregando conquistas...".into());
        }
    }

    fn need_icon(&self, index: usize) {
        let mut state = self.state.borrow_mut();
        let Some(a) = state.session.as_ref().and_then(|s| s.achievements.get(index)) else { return };
        let file = icon_file(a).to_string();
        if !file.is_empty() && state.asked.insert(file.clone()) {
            let _ = state.images.send(icon_url(state.app, &file));
        }
    }

    fn icon_ready(&self, url: &str, pixels: Option<Pixels>) {
        let (Some(pixels), Some((_, file))) = (pixels, url.rsplit_once('/')) else { return };
        self.state.borrow_mut().icons.insert(file.into(), image(&pixels));
        self.refresh_achievements();
    }
}

/// O ícone acompanha o estado salvo, como na Steam.
fn icon_file(a: &Ach) -> &str {
    if a.saved { &a.def.icon } else { &a.def.icon_locked }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::StatValue;

    #[test]
    fn change_texts() {
        let ach = |on| Change::Ach { id: "x".into(), name: "Sem naufrágios".into(), on };
        assert_eq!(change_text(&ach(true)), "Desbloquear: Sem naufrágios");
        assert_eq!(change_text(&ach(false)), "Bloquear: Sem naufrágios");
        let stat = Change::Stat {
            id: "x".into(),
            name: "Barcos resgatados".into(),
            from: StatValue::Int(112),
            to: StatValue::Int(150),
        };
        assert_eq!(change_text(&stat), "Barcos resgatados: 112 → 150");
    }

    #[test]
    fn only_saved_says_saved() {
        assert_eq!(outcome_text(&SaveOutcome::Saved), "Alterações salvas na Steam.");
        assert_eq!(
            outcome_text(&SaveOutcome::Rejected(8)),
            "A Steam recusou parte das alterações (código 8)."
        );
        assert!(outcome_text(&SaveOutcome::Failed).contains("continuam aqui"));
        assert!(outcome_text(&SaveOutcome::Unconfirmed).contains("não confirmou"));
    }
}
