//! Interactive dashboard (PRD §7).

pub mod app;
pub mod view;
mod worker;

use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event as CEvent, KeyCode, KeyEventKind, KeyModifiers};

use crate::bounded;
use crate::probe::SystemProbe;
use crate::scan::ScanOptions;
use app::{App, Effect, Event, Input};

/// Run the dashboard until the user quits. Returns the exit code.
pub fn run(opts: ScanOptions) -> i32 {
    let mut terminal = ratatui::init();
    let worker = worker::Worker::start(opts, Arc::new(SystemProbe));
    let mut app = App::new();
    let code = event_loop(&mut terminal, &mut app, &worker);
    ratatui::restore();
    code
}

fn map_key(code: KeyCode, mods: KeyModifiers, editing: bool) -> Option<Input> {
    if mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
        return Some(Input::Quit);
    }
    Some(match code {
        KeyCode::Up => Input::Up,
        KeyCode::Down => Input::Down,
        KeyCode::Tab | KeyCode::BackTab => Input::Tab,
        KeyCode::Enter => Input::Enter,
        KeyCode::Esc => Input::Esc,
        KeyCode::Backspace => Input::Backspace,
        KeyCode::Char(c) if editing => Input::Char(c),
        KeyCode::Char('k') => Input::Up,
        KeyCode::Char('j') => Input::Down,
        KeyCode::Char('r') => Input::Refresh,
        KeyCode::Char('?') => Input::Help,
        KeyCode::Char('/') => Input::Filter,
        KeyCode::Char('q') => Input::Quit,
        KeyCode::Char(c) => Input::Char(c),
        _ => return None,
    })
}

fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    worker: &worker::Worker,
) -> i32 {
    loop {
        let now = Instant::now();
        let mut effects = vec![app.update(
            Event::Tick {
                abandoned: bounded::abandoned(),
            },
            now,
        )];
        while let Ok(result) = worker.results.try_recv() {
            effects.push(app.update(Event::ScanDone(result), Instant::now()));
        }
        if terminal
            .draw(|f| view::render(f, app, Instant::now()))
            .is_err()
        {
            return 2;
        }
        match event::poll(Duration::from_millis(100)) {
            Ok(true) => match event::read() {
                Ok(CEvent::Key(k)) if k.kind == KeyEventKind::Press => {
                    if let Some(input) = map_key(k.code, k.modifiers, app.editing_filter) {
                        effects.push(app.update(Event::Input(input), Instant::now()));
                    }
                }
                Ok(_) => {}
                Err(_) => return 2,
            },
            Ok(false) => {}
            Err(_) => return 2,
        }
        for effect in effects {
            match effect {
                Effect::Quit => return 0,
                Effect::StartScan => worker.request(),
                Effect::None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;
