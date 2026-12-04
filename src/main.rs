mod sim;
mod ui;

use std::io::{self, Stdout};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{cursor, execute};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Size;

use sim::World;
use ui::Modal;

/// Render rate, independent of the simulation tick rate.
const FRAME_RATE: u32 = 30;
/// Cap on catch-up ticks per frame, so a stall (e.g. a suspended process)
/// doesn't trigger a burst of thousands of ticks.
const MAX_TICKS_PER_FRAME: u32 = 10;

type Term = Terminal<CrosstermBackend<Stdout>>;

struct App {
    world: World,
    modal: Option<Modal>,
    quit: bool,
}

impl App {
    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => self.handle_key(key),
            Event::Resize(width, height) => self.resize(Size::new(width, height)),
            _ => {}
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        // Raw mode swallows SIGINT, so honour Ctrl+C everywhere.
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        match (self.modal, key.code) {
            (Some(_), KeyCode::Esc | KeyCode::Char('q' | '?')) => self.modal = None,
            (Some(_), _) => {}
            (None, KeyCode::Esc | KeyCode::Char('q')) => self.quit = true,
            (None, KeyCode::Char('?')) => self.modal = Some(Modal::Help),
            (None, _) => {}
        }
    }

    fn resize(&mut self, terminal: Size) {
        let tank = ui::tank_size(terminal);
        self.world.resize(tank.width, tank.height);
    }
}

fn main() -> io::Result<()> {
    install_panic_hook();
    let mut terminal = setup_terminal()?;
    let result = run(&mut terminal);
    restore_terminal();
    result
}

fn run(terminal: &mut Term) -> io::Result<()> {
    let size = terminal.size()?;
    let tank = ui::tank_size(size);
    let mut app = App { world: World::new(tank.width, tank.height), modal: None, quit: false };

    let frame_duration = Duration::from_secs_f64(1.0 / FRAME_RATE as f64);
    let tick_duration = app.world.tick_duration();
    let mut accumulator = Duration::ZERO;
    let mut last = Instant::now();

    while !app.quit {
        let frame_start = Instant::now();
        terminal.draw(|frame| ui::draw(frame, &app.world, app.modal))?;

        // Handle input until this frame's time is up, without blocking past it.
        let deadline = frame_start + frame_duration;
        while !app.quit {
            let timeout = deadline.saturating_duration_since(Instant::now());
            if !event::poll(timeout)? {
                break;
            }
            app.handle_event(event::read()?);
        }

        // Fixed-timestep simulation, decoupled from the frame rate.
        let now = Instant::now();
        accumulator += now - last;
        last = now;
        let mut ticks = 0;
        while accumulator >= tick_duration && ticks < MAX_TICKS_PER_FRAME {
            app.world.step();
            accumulator -= tick_duration;
            ticks += 1;
        }
        if ticks == MAX_TICKS_PER_FRAME {
            accumulator = Duration::ZERO;
        }
    }
    Ok(())
}

fn setup_terminal() -> io::Result<Term> {
    terminal::enable_raw_mode()?;
    let mut stdout = io::stdout();
    if let Err(err) = execute!(stdout, EnterAlternateScreen, cursor::Hide) {
        restore_terminal();
        return Err(err);
    }
    Terminal::new(CrosstermBackend::new(stdout)).inspect_err(|_| restore_terminal())
}

/// Best-effort terminal restore. Safe to call more than once.
fn restore_terminal() {
    let _ = terminal::disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen, cursor::Show);
}

/// Restore the terminal before the default hook prints the panic message,
/// so the message is readable and the shell isn't left in raw mode.
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        default_hook(info);
    }));
}
