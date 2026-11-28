//! Interactive dashboard (PRD §7).

pub mod app;
pub mod labels;
pub mod view;
mod worker;

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    self, Event as CEvent, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};

use crate::bounded;
use crate::probe::SystemProbe;
use crate::scan::ScanOptions;
use app::{App, Effect, Event, Input, Pane};

/// Click and wheel reports only (no motion tracking), in SGR encoding.
const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1006h";
const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1000l";

fn mouse(on: bool) {
    let mut out = std::io::stdout();
    let _ = out.write_all(if on { MOUSE_ON } else { MOUSE_OFF }.as_bytes());
    let _ = out.flush();
}

/// Run the dashboard until the user quits. Returns the exit code.
pub fn run(opts: ScanOptions) -> i32 {
    let mut terminal = ratatui::init();
    // ratatui's hook restores the screen; also release the mouse first.
    let restore = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        mouse(false);
        restore(info);
    }));
    mouse(true);
    let worker = worker::Worker::start(opts, Arc::new(SystemProbe));
    let mut app = App::new();
    let code = event_loop(&mut terminal, &mut app, &worker);
    mouse(false);
    ratatui::restore();
    code
}

pub fn map_key(code: KeyCode, mods: KeyModifiers, editing: bool) -> Option<Input> {
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    if ctrl {
        return match code {
            KeyCode::Char('c') => Some(Input::Quit),
            KeyCode::Char('d') => Some(Input::PageDown),
            KeyCode::Char('u') => Some(Input::PageUp),
            _ => None,
        };
    }
    Some(match code {
        KeyCode::Up => Input::Up,
        KeyCode::Down => Input::Down,
        KeyCode::Left => Input::Left,
        KeyCode::Right => Input::Right,
        KeyCode::PageUp => Input::PageUp,
        KeyCode::PageDown => Input::PageDown,
        KeyCode::Home => Input::Top,
        KeyCode::End => Input::Bottom,
        KeyCode::Tab => Input::NextPane,
        KeyCode::BackTab => Input::PrevPane,
        KeyCode::Enter => Input::Enter,
        KeyCode::Esc => Input::Esc,
        KeyCode::Backspace => Input::Backspace,
        KeyCode::Char(c) if editing => Input::Char(c),
        KeyCode::Char('k') => Input::Up,
        KeyCode::Char('j') => Input::Down,
        KeyCode::Char('h') => Input::Left,
        KeyCode::Char('l') => Input::Right,
        KeyCode::Char('g') => Input::Top,
        KeyCode::Char('G') => Input::Bottom,
        KeyCode::Char('1') => Input::Focus(Pane::Worktrees),
        KeyCode::Char('2') => Input::Focus(Pane::Findings),
        KeyCode::Char('3') => Input::Focus(Pane::Details),
        KeyCode::Char('r') => Input::Refresh,
        KeyCode::Char('s') => Input::Severity,
        KeyCode::Char('?') => Input::Help,
        KeyCode::Char('/') => Input::Filter,
        KeyCode::Char('q') => Input::Quit,
        KeyCode::Char(c) => Input::Char(c),
        _ => return None,
    })
}

fn map_mouse(
    kind: MouseEventKind,
    x: u16,
    y: u16,
    areas: &view::Areas,
    app: &App,
) -> Option<Input> {
    match kind {
        MouseEventKind::Down(MouseButton::Left) => view::click(areas, app, x, y),
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let pane = view::pane_at(areas, x, y)?;
            let step = if pane == Pane::Details { 3 } else { 1 };
            let delta = if kind == MouseEventKind::ScrollUp {
                -step
            } else {
                step
            };
            Some(Input::Scroll { pane, delta })
        }
        _ => None,
    }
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
        let Ok(size) = terminal.size() else {
            return 2;
        };
        let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
        let areas = view::layout(area, app);
        app.sync_viewport(view::viewport(&areas, app));
        if terminal
            .draw(|f| view::render(f, app, Instant::now()))
            .is_err()
        {
            return 2;
        }
        match event::poll(Duration::from_millis(100)) {
            Ok(true) => {
                let input = match event::read() {
                    Ok(CEvent::Key(k)) if k.kind == KeyEventKind::Press => {
                        map_key(k.code, k.modifiers, app.editing_filter)
                    }
                    Ok(CEvent::Mouse(m)) => map_mouse(m.kind, m.column, m.row, &areas, app),
                    Ok(_) => None,
                    Err(_) => return 2,
                };
                if let Some(input) = input {
                    effects.push(app.update(Event::Input(input), Instant::now()));
                }
            }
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
