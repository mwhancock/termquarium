#[allow(dead_code)] // Not wired into the app yet.
mod content;
mod sim;
mod ui;

use std::io::{self, Stdout};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{cursor, execute};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Size;

use content::ContentRegistry;
use sim::World;
use sim::config::SimulationConfig;
use sim::storage;
use ui::{Modal, UiState};

/// Render rate, independent of the simulation tick rate.
const FRAME_RATE: u32 = 30;
/// Cap on catch-up ticks per frame, so a stall (e.g. a suspended process)
/// doesn't trigger a burst of thousands of ticks.
const MAX_TICKS_PER_FRAME: u32 = 10;

type Term = Terminal<CrosstermBackend<Stdout>>;

struct App {
    world: World,
    ui: UiState,
    quit: bool,
    /// Where the tank is saved, or `None` if this session can't save.
    save_path: Option<PathBuf>,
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
        match (self.ui.modal, key.code) {
            (Some(Modal::Away), KeyCode::Enter | KeyCode::Char(' ')) => self.close_modal(),
            // Shop navigation.
            (Some(Modal::Shop), KeyCode::Up | KeyCode::Char('k')) => self.move_shop(-1),
            (Some(Modal::Shop), KeyCode::Down | KeyCode::Char('j')) => self.move_shop(1),
            (Some(Modal::Shop), KeyCode::Enter | KeyCode::Char(' ')) => self.buy_shop_selection(),
            (Some(_), KeyCode::Esc | KeyCode::Char('q' | '?' | 's')) => self.close_modal(),
            (Some(_), _) => {}
            // Tab cycles the inspector; Esc closes it before it quits.
            (None, KeyCode::Tab) => self.cycle_selection(true),
            (None, KeyCode::BackTab) => self.cycle_selection(false),
            (None, KeyCode::Esc) if self.ui.selected.is_some() => self.ui.selected = None,
            (None, KeyCode::Esc | KeyCode::Char('q')) => self.quit = true,
            (None, KeyCode::Char('?')) => self.ui.modal = Some(Modal::Help),
            (None, KeyCode::Char('s')) => self.ui.modal = Some(Modal::Shop),
            (None, KeyCode::Char('f')) => {
                self.world.feed();
            }
            (None, KeyCode::Char('w')) => self.world.water_change(),
            (None, KeyCode::Char('m')) => {
                self.world.medicate();
            }
            (None, KeyCode::Char('c')) => {
                self.world.net_dead();
            }
            (None, KeyCode::Char('t')) => {
                self.world.trim_plants();
            }
            (None, _) => {}
        }
    }

    fn close_modal(&mut self) {
        self.ui.modal = None;
        // The away summary is only ever shown once.
        self.ui.away = None;
    }

    /// Save the tank now, if this session can. Reports to the caller only;
    /// see [`Self::autosave`] for the in-game version.
    fn save(&self) -> io::Result<()> {
        match &self.save_path {
            Some(path) => storage::save(&self.world, path, storage::unix_now()).map_err(|err| {
                io::Error::new(
                    err.kind(),
                    format!("couldn't save the tank to {}: {err}", path.display()),
                )
            }),
            None => Ok(()),
        }
    }

    /// Periodic save; a failure shows in the HUD rather than stopping play.
    fn autosave(&mut self) {
        if let Err(err) = self.save() {
            self.world.notify(format!("Autosave failed: {err}"));
        }
    }

    /// Select the next (or previous) living creature for the inspector.
    fn cycle_selection(&mut self, forward: bool) {
        self.ui.selected = self.world.cycle_creature(self.ui.selected, forward);
    }

    /// Move the shop highlight, wrapping around the catalog.
    fn move_shop(&mut self, delta: i32) {
        let len = self.world.shop_items().len();
        if len == 0 {
            self.ui.shop_selected = 0;
            return;
        }
        let current = self.ui.shop_selected.min(len - 1) as i32;
        self.ui.shop_selected = (current + delta).rem_euclid(len as i32) as usize;
    }

    /// Buy the highlighted shop entry, if the player can afford it.
    fn buy_shop_selection(&mut self) {
        let items = self.world.shop_items();
        if let Some(item) = items.get(self.ui.shop_selected) {
            let _ = self.world.buy(&item.species_id);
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
    let save_path = storage::save_path();
    let restored = storage::restore(
        save_path.as_deref(),
        tank.width,
        tank.height,
        SimulationConfig::default(),
        ContentRegistry::load(),
        storage::unix_now(),
    );
    let mut app = App {
        world: restored.world,
        ui: UiState::default(),
        quit: false,
        save_path: save_path.filter(|_| restored.can_save),
    };
    if let Some(report) = restored.report {
        app.ui.away = Some(report);
        app.ui.modal = Some(Modal::Away);
    }
    if let Some(warning) = restored.warning {
        app.world.notify(warning);
    }

    // Save on the way out even if the loop failed: the tank itself is fine.
    let played = play(terminal, &mut app);
    let saved = app.save();
    played.and(saved)
}

/// The main loop: draw, handle input, step the simulation, autosave.
fn play(terminal: &mut Term, app: &mut App) -> io::Result<()> {
    let frame_duration = Duration::from_secs_f64(1.0 / FRAME_RATE as f64);
    let tick_duration = app.world.tick_duration();
    let mut accumulator = Duration::ZERO;
    let mut last = Instant::now();
    let mut last_save = Instant::now();

    while !app.quit {
        let frame_start = Instant::now();
        terminal.draw(|frame| ui::draw(frame, &app.world, &app.ui))?;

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

        if last_save.elapsed() >= storage::AUTOSAVE_INTERVAL {
            app.autosave();
            last_save = Instant::now();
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
