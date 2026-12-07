mod audio;
#[allow(dead_code)] // Not wired into the app yet.
mod content;
mod sim;
mod ui;

use std::io::{self, Stdout};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{cursor, execute};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Size;

use audio::{AudioManager, RadioCatalog};
use content::{ContentRegistry, FoodKind};
use sim::World;
use sim::builder::Nudge;
use sim::config::{self, SimulationConfig, step_volume};
use sim::storage;
use ui::builder::{BuilderAction, BuilderTab, builder_rows};
use ui::radio::RadioTuner;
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
    /// Where settings are saved, or `None` if this session can't save them.
    config_path: Option<PathBuf>,
    /// Sound effects and radio; silent if there's no sound device.
    audio: AudioManager,
}

impl App {
    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => self.handle_key(key),
            Event::Resize(width, height) => self.resize(Size::new(width, height)),
            Event::Mouse(mouse) => self.handle_mouse(mouse),
            _ => {}
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        // Raw mode swallows SIGINT, so honour Ctrl+C everywhere.
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.ui.modal == Some(Modal::Builder) {
            self.handle_builder_key(key.code);
            return;
        }
        if self.ui.modal == Some(Modal::Radio) {
            self.handle_radio_key(key.code);
            return;
        }
        if self.ui.modal == Some(Modal::Sculpt) {
            self.handle_sculpt_key(key.code);
            return;
        }
        match (self.ui.modal, key.code) {
            (Some(Modal::Away), KeyCode::Enter | KeyCode::Char(' ')) => self.close_modal(),
            // Shop navigation.
            (Some(Modal::Shop), KeyCode::Up | KeyCode::Char('k')) => self.move_shop(-1),
            (Some(Modal::Shop), KeyCode::Down | KeyCode::Char('j')) => self.move_shop(1),
            (Some(Modal::Shop), KeyCode::Enter | KeyCode::Char(' ')) => self.buy_shop_selection(),
            // Feed selector: Tab or the arrows choose, Enter or `f` drops it,
            // and a number key picks that food and drops it in one go.
            (
                Some(Modal::Feed),
                KeyCode::Tab | KeyCode::Down | KeyCode::Right | KeyCode::Char('j' | 'l'),
            ) => self.world.active_food = self.world.active_food.cycle(true),
            (
                Some(Modal::Feed),
                KeyCode::BackTab | KeyCode::Up | KeyCode::Left | KeyCode::Char('k' | 'h'),
            ) => self.world.active_food = self.world.active_food.cycle(false),
            (Some(Modal::Feed), KeyCode::Char(c)) if FoodKind::from_key(c).is_some() => {
                self.world.active_food = FoodKind::from_key(c).unwrap_or_default();
                self.feed_and_close();
            }
            (Some(Modal::Feed), KeyCode::Enter | KeyCode::Char(' ' | 'f')) => {
                self.feed_and_close();
            }
            (Some(Modal::Feed), KeyCode::Char('F')) => self.close_modal(),
            (Some(_), KeyCode::Esc | KeyCode::Char('q' | '?' | 's')) => self.close_modal(),
            (Some(_), _) => {}
            // Tab cycles the inspector; Esc closes it before it quits.
            (None, KeyCode::Tab) => self.cycle_selection(true),
            (None, KeyCode::BackTab) => self.cycle_selection(false),
            (None, KeyCode::Esc) if self.ui.selected.is_some() => self.ui.selected = None,
            (None, KeyCode::Esc | KeyCode::Char('q')) => self.quit = true,
            (None, KeyCode::Char('?')) => self.ui.modal = Some(Modal::Help),
            (None, KeyCode::Char('s')) => self.ui.modal = Some(Modal::Shop),
            (None, KeyCode::Char('b')) => self.ui.modal = Some(Modal::Builder),
            (None, KeyCode::Char('e')) => self.start_sculpting(),
            (None, KeyCode::Char('r')) => self.ui.modal = Some(Modal::Radio),
            (None, KeyCode::Char('n')) => self.cycle_station(true),
            (None, KeyCode::Char('N')) => self.cycle_station(false),
            (None, KeyCode::Char('f')) => {
                self.world.feed(self.world.active_food);
            }
            (None, KeyCode::Char('F')) => self.ui.modal = Some(Modal::Feed),
            (None, KeyCode::Char(c)) if FoodKind::from_key(c).is_some() => {
                self.world.active_food = FoodKind::from_key(c).unwrap_or_default();
                self.world.notify(format!(
                    "Food: {} — press f to drop it",
                    self.world.active_food.name()
                ));
            }
            (None, KeyCode::Char('+' | '=')) => {
                self.world.adjust_heater(1);
                self.save_config();
            }
            (None, KeyCode::Char('-' | '_')) => {
                self.world.adjust_heater(-1);
                self.save_config();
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

    /// Keys while the builder is open: arrows and Tab move between tabs and
    /// rows, Enter/Space act on the highlighted row.
    fn handle_builder_key(&mut self, code: KeyCode) {
        let rows = builder_rows(&self.world, self.ui.builder.tab);
        self.ui.builder.normalize(&rows);
        let action = self.ui.builder.selected_action(&rows);
        match code {
            KeyCode::Esc | KeyCode::Char('b' | 'q') => self.close_modal(),
            KeyCode::Right | KeyCode::Tab | KeyCode::Char('l') => self.switch_builder_tab(true),
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h') => {
                self.switch_builder_tab(false);
            }
            KeyCode::Down | KeyCode::Char('j') => self.ui.builder.move_selection(&rows, 1),
            KeyCode::Up | KeyCode::Char('k') => self.ui.builder.move_selection(&rows, -1),
            KeyCode::PageDown => self.ui.builder.move_selection(&rows, 10),
            KeyCode::PageUp => self.ui.builder.move_selection(&rows, -10),
            KeyCode::Char('r') if self.ui.builder.tab == BuilderTab::Content => {
                self.world.reload_content(ContentRegistry::load());
            }
            KeyCode::Enter | KeyCode::Char(' ') => match action {
                Some(BuilderAction::ToggleFreeBuild) => {
                    self.world.config.free_build = !self.world.config.free_build;
                    self.save_config();
                }
                Some(BuilderAction::Sculpt) => self.start_sculpting(),
                Some(BuilderAction::Placed(id)) => {
                    self.world.remove_decoration(id);
                }
                Some(BuilderAction::Add(id)) => self.builder_add(&id),
                Some(BuilderAction::Param(param)) => {
                    self.world.adjust_param(param, Nudge::Cycle);
                    self.save_config();
                }
                Some(BuilderAction::Info) | None => {}
            },
            KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => {
                if let Some(BuilderAction::Placed(id)) = action {
                    self.world.remove_decoration(id);
                }
            }
            KeyCode::Char(c @ (',' | '.' | '<' | '>' | '+' | '=' | '-' | '_')) => match action {
                Some(BuilderAction::Placed(id)) => {
                    let dx = match c {
                        ',' | '-' | '_' => -1,
                        '.' | '+' | '=' => 1,
                        '<' => -5,
                        _ => 5,
                    };
                    self.world.move_decoration(id, dx);
                }
                Some(BuilderAction::Param(param)) => {
                    let up = matches!(c, '.' | '>' | '+' | '=');
                    self.world
                        .adjust_param(param, if up { Nudge::Up } else { Nudge::Down });
                    self.save_config();
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Enter substrate sculpting, with the brush in the middle of the tank
    /// the first time.
    fn start_sculpting(&mut self) {
        let last = self.world.width.saturating_sub(1);
        self.ui.sculpt.x = if self.ui.sculpt.x == 0 {
            self.world.width / 2
        } else {
            self.ui.sculpt.x
        }
        .min(last);
        self.ui.modal = Some(Modal::Sculpt);
    }

    /// Keys while sculpting: the arrows move the brush and raise or lower the
    /// ground under it.
    fn handle_sculpt_key(&mut self, code: KeyCode) {
        let last = self.world.width.saturating_sub(1);
        let brush = &mut self.ui.sculpt;
        let step = |x: u16, dx: i32| (i32::from(x) + dx).clamp(0, i32::from(last)) as u16;
        match code {
            KeyCode::Esc | KeyCode::Char('e' | 'q') => self.close_modal(),
            KeyCode::Left | KeyCode::Char('h') => brush.x = step(brush.x, -1),
            KeyCode::Right | KeyCode::Char('l') => brush.x = step(brush.x, 1),
            KeyCode::PageUp | KeyCode::Char('H') => brush.x = step(brush.x, -5),
            KeyCode::PageDown | KeyCode::Char('L') => brush.x = step(brush.x, 5),
            KeyCode::Home => brush.x = 0,
            KeyCode::End => brush.x = last,
            KeyCode::Tab => brush.tool = brush.tool.cycle(true),
            KeyCode::BackTab => brush.tool = brush.tool.cycle(false),
            KeyCode::Char('[') => brush.radius = brush.radius.saturating_sub(1),
            KeyCode::Char(']') => {
                brush.radius = (brush.radius + 1).min(sim::terrain::MAX_BRUSH_RADIUS);
            }
            KeyCode::Up | KeyCode::Char('k' | '+' | '=') => {
                self.world
                    .sculpt(brush.x, sim::terrain::Sculpt::Raise, brush.radius);
            }
            KeyCode::Down | KeyCode::Char('j' | '-' | '_') => {
                self.world
                    .sculpt(brush.x, sim::terrain::Sculpt::Lower, brush.radius);
            }
            KeyCode::Char('s') => {
                self.world
                    .sculpt(brush.x, sim::terrain::Sculpt::Smooth, brush.radius);
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                self.world.sculpt(brush.x, brush.tool, brush.radius);
            }
            KeyCode::Char('0') | KeyCode::Delete | KeyCode::Backspace
                if self.world.flatten_terrain() =>
            {
                self.world.notify("Substrate levelled flat");
            }
            _ => {}
        }
    }

    /// Keys while the radio tuner is open. Closing it leaves the radio
    /// playing.
    fn handle_radio_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc | KeyCode::Char('r' | 'q') => self.close_modal(),
            KeyCode::Right | KeyCode::Tab | KeyCode::Char('l') => {
                self.ui.radio.switch_band(true);
                self.audio.dial_click(&self.world.config);
            }
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h') => {
                self.ui.radio.switch_band(false);
                self.audio.dial_click(&self.world.config);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.ui.radio.step(1) {
                    self.audio.dial_click(&self.world.config);
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.ui.radio.step(-1) {
                    self.audio.dial_click(&self.world.config);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.toggle_radio(),
            KeyCode::Char(c @ ('+' | '=' | ']' | '-' | '_' | '[')) => {
                let up = matches!(c, '+' | '=' | ']');
                let config = &mut self.world.config;
                config.radio_volume = step_volume(config.radio_volume, up);
                self.save_config();
            }
            KeyCode::Char('d') => {
                let config = &mut self.world.config;
                config.tuner_docked = !config.tuner_docked;
                let state = if config.tuner_docked {
                    "Tuner docked in the bottom panel"
                } else {
                    "Tuner undocked"
                };
                self.world.notify(state);
                self.save_config();
            }
            KeyCode::Char('b') => {
                let config = &mut self.world.config;
                config.bubbler_sfx_enabled = !config.bubbler_sfx_enabled;
                let state = if config.bubbler_sfx_enabled {
                    "on"
                } else {
                    "off"
                };
                self.world.notify(format!("Air bubbler sounds {state}"));
                self.save_config();
            }
            KeyCode::Char('m') => {
                let config = &mut self.world.config;
                config.audio_enabled = !config.audio_enabled;
                let state = if config.audio_enabled {
                    "Sound on"
                } else {
                    "All sound muted"
                };
                self.world.notify(state);
                self.save_config();
            }
            _ => {}
        }
    }

    /// Play the station under the needle, or switch the radio off if that
    /// station is already on.
    fn toggle_radio(&mut self) {
        let Some(station) = self.ui.radio.selected().cloned() else {
            return;
        };
        let status = self.audio.status();
        if status.radio_on() && status.station_id.as_deref() == Some(station.id.as_str()) {
            self.audio.stop_radio();
            self.world.config.radio_enabled = false;
            self.world.notify("Radio off");
        } else {
            self.audio.play_station(&station);
            self.world.config.radio_enabled = true;
            self.world.config.last_radio_station_id = Some(station.id.clone());
            self.world.notify(format!("Tuning in to {}", station.name));
        }
        self.save_config();
    }

    /// Step to the next (or previous) station from the main view, while the
    /// tuner is docked or the radio is on. A radio that's on retunes; one
    /// that's off just moves its dial.
    fn cycle_station(&mut self, forward: bool) {
        let status = self.audio.status();
        // `radio_enabled` also covers a station that failed to connect.
        let on = status.radio_on() || self.world.config.radio_enabled;
        if !on && !self.world.config.tuner_docked {
            return;
        }
        // Count from what's playing, even if the dial was left elsewhere.
        if status.radio_on()
            && let Some(id) = &status.station_id
        {
            self.ui.radio.select_id(id);
        }
        let Some(station) = self.ui.radio.cycle_station(forward).cloned() else {
            return;
        };
        self.audio.dial_click(&self.world.config);
        if on {
            self.audio.play_station(&station);
            self.world.notify(format!("Tuning in to {}", station.name));
        } else {
            self.world.notify(format!("Dial set to {}", station.name));
        }
        self.world.config.last_radio_station_id = Some(station.id);
        self.save_config();
    }

    fn switch_builder_tab(&mut self, forward: bool) {
        self.ui.builder.tab = self.ui.builder.tab.cycle(forward);
        let rows = builder_rows(&self.world, self.ui.builder.tab);
        self.ui.builder.normalize(&rows);
    }

    /// Place or spawn `id`, free in free-build mode. A new decoration gets
    /// the highlight so it can be slid into place straight away.
    fn builder_add(&mut self, id: &str) {
        let before = self.world.decorations.last().map(|d| d.id);
        let charge = !self.world.config.free_build;
        if self.world.acquire(id, charge).is_ok()
            && let Some(placed) = self.world.decorations.last().map(|d| d.id)
            && Some(placed) != before
        {
            let rows = builder_rows(&self.world, self.ui.builder.tab);
            self.ui
                .builder
                .select_action(&rows, &BuilderAction::Placed(placed));
        }
    }

    /// Persist the settings; a failure shows in the HUD.
    fn save_config(&mut self) {
        if let Some(path) = &self.config_path
            && let Err(err) = self.world.config.save(path)
        {
            let msg = format!("Couldn't save settings to {}: {err}", path.display());
            self.world.notify(msg);
        }
    }

    /// Drop the selected food and close the feed selector.
    fn feed_and_close(&mut self) {
        self.world.feed(self.world.active_food);
        self.close_modal();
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

    /// A left click in the tank inspects the creature under the pointer, or
    /// closes the inspector when it lands on open water.
    fn handle_mouse(&mut self, mouse: MouseEvent) {
        if self.ui.modal == Some(Modal::Sculpt) {
            self.sculpt_with_mouse(mouse);
            return;
        }
        if self.ui.modal.is_some() || mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }
        let Ok((cols, rows)) = terminal::size() else {
            return;
        };
        let tank = ui::tank_rect(Size::new(cols, rows));
        let at = ratatui::layout::Position::new(mouse.column, mouse.row);
        if !tank.contains(at) {
            return;
        }
        // A click on the inspector card itself leaves the selection alone.
        if self.ui.selected.is_some() && ui::inspector_rect(tank).contains(at) {
            return;
        }
        let x = f32::from(mouse.column - tank.x);
        let y = f32::from(mouse.row - tank.y);
        self.ui.selected = self.world.creature_at(x, y);
    }

    /// Click or drag in the tank while sculpting: the left button uses the
    /// selected tool, the right button digs and the middle button smooths.
    fn sculpt_with_mouse(&mut self, mouse: MouseEvent) {
        use sim::terrain::Sculpt;
        let tool =
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Left)
                | MouseEventKind::Drag(MouseButton::Left) => self.ui.sculpt.tool,
                MouseEventKind::Down(MouseButton::Right)
                | MouseEventKind::Drag(MouseButton::Right) => Sculpt::Lower,
                MouseEventKind::Down(MouseButton::Middle)
                | MouseEventKind::Drag(MouseButton::Middle) => Sculpt::Smooth,
                MouseEventKind::ScrollUp => {
                    self.ui.sculpt.radius =
                        (self.ui.sculpt.radius + 1).min(sim::terrain::MAX_BRUSH_RADIUS);
                    return;
                }
                MouseEventKind::ScrollDown => {
                    self.ui.sculpt.radius = self.ui.sculpt.radius.saturating_sub(1);
                    return;
                }
                _ => return,
            };
        let Ok((cols, rows)) = terminal::size() else {
            return;
        };
        let tank = ui::tank_rect(Size::new(cols, rows));
        if !tank.contains(ratatui::layout::Position::new(mouse.column, mouse.row)) {
            return;
        }
        let x = mouse.column - tank.x;
        self.ui.sculpt.x = x.min(self.world.width.saturating_sub(1));
        self.world
            .sculpt(self.ui.sculpt.x, tool, self.ui.sculpt.radius);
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
    let config_path = config::config_path();
    let (sim_config, config_found, config_warning) =
        match config_path.as_deref().map(SimulationConfig::load) {
            Some(Ok(Some(found))) => (found, true, None),
            Some(Ok(None)) | None => (SimulationConfig::default(), false, None),
            Some(Err(err)) => (
                SimulationConfig::default(),
                false,
                Some(format!("Couldn't read settings, using defaults ({err})")),
            ),
        };
    let config_free_build = sim_config.free_build;
    let (radio_catalog, radio_warnings) = RadioCatalog::load();
    let radio_tuner = RadioTuner::new(radio_catalog, sim_config.last_radio_station_id.as_deref());
    let restored = storage::restore(
        save_path.as_deref(),
        tank.width,
        tank.height,
        sim_config,
        ContentRegistry::load(),
        storage::unix_now(),
    );
    let mut app = App {
        world: restored.world,
        ui: UiState {
            radio: radio_tuner,
            ..UiState::default()
        },
        quit: false,
        save_path: save_path.filter(|_| restored.can_save),
        // Don't overwrite a settings file we couldn't read.
        config_path: config_path.filter(|_| config_warning.is_none()),
        audio: AudioManager::new(),
    };
    app.world.sync_heater(config_found);
    // The save remembers whether this tank is a Free-Build sandbox; keep
    // the settings file in step with it.
    if !config_found || app.world.config.free_build != config_free_build {
        app.save_config();
    }
    if let Some(report) = restored.report {
        app.ui.away = Some(report);
        app.ui.modal = Some(Modal::Away);
    }
    if let Some(warning) = restored
        .warning
        .or(config_warning)
        .or(radio_warnings.into_iter().next())
    {
        app.world.notify(warning);
    }
    // Nothing that happened before the first frame should make a sound.
    app.world.drain_sound_events();
    // Switch the radio back on if it was playing when the tank was closed.
    if app.world.config.radio_enabled
        && let Some(station) = app
            .world
            .config
            .last_radio_station_id
            .as_deref()
            .and_then(|id| app.ui.radio.catalog.get(id))
            .cloned()
    {
        app.audio.play_station(&station);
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
        app.ui.audio = app.audio.status();
        terminal.draw(|frame| ui::draw(frame, &app.world, &mut app.ui))?;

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

        // Sounds for whatever happened this frame, from keys or the sim.
        let events = app.world.drain_sound_events();
        app.audio.update(&app.world.config, &events);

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
    if let Err(err) = execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        cursor::Hide
    ) {
        restore_terminal();
        return Err(err);
    }
    Terminal::new(CrosstermBackend::new(stdout)).inspect_err(|_| restore_terminal())
}

/// Best-effort terminal restore. Safe to call more than once.
fn restore_terminal() {
    let _ = terminal::disable_raw_mode();
    let _ = execute!(
        io::stdout(),
        DisableMouseCapture,
        LeaveAlternateScreen,
        cursor::Show
    );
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
