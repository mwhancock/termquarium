//! `ratatui` renderer. Reads the [`World`] and draws it; never mutates it.

pub mod builder;
pub mod radio;
pub mod sprites;

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Position, Rect, Size};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Widget};

use crate::audio::AudioStatus;
use crate::content::{FoodKind, Layer, Point};
use crate::sim::World;
use crate::sim::config::LightingMode;
use crate::sim::daylight::LightPhase;
use crate::sim::entities::{ColorVariant, CreatureRef, LifeStage, sprite_extent};
use crate::sim::hardscape::PLUME_BUBBLES_PER_MINUTE;
use crate::sim::inspect::{CreatureInfo, Status};
use crate::sim::invertebrates::ShopCategory;
use crate::sim::storage::OfflineReport;
use crate::sim::structures::{HostKind, HostRef};
use crate::ui::builder::{BuilderAction, BuilderState, draw_builder};
use crate::ui::radio::{MiniTuner, RadioTuner, draw_radio};
use crate::ui::sprites::{SpriteAtlas, sprite_origin};

/// Modal overlays. While one is open, it owns `q`/`Esc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modal {
    Help,
    Shop,
    /// The compact food picker (`F`).
    Feed,
    /// The "While you were away..." summary shown on start-up.
    Away,
    /// The tabbed builder (`b`): aquascape, parameters, content packs.
    Builder,
    /// The internet radio tuner (`r`).
    Radio,
    /// Substrate sculpting (`e`): shape mounds and dips in the tank floor.
    Sculpt,
}

/// The sculpting brush and where it points (see [`Modal::Sculpt`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SculptState {
    /// Column under the brush.
    pub x: u16,
    pub tool: crate::sim::terrain::Sculpt,
    /// Columns either side of `x` the brush reaches.
    pub radius: u16,
}

impl Default for SculptState {
    fn default() -> Self {
        Self {
            x: 0,
            tool: crate::sim::terrain::Sculpt::Raise,
            radius: 2,
        }
    }
}

/// Transient UI state the simulation does not need to know about.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UiState {
    pub modal: Option<Modal>,
    /// Selected row in the shop overlay.
    pub shop_selected: usize,
    /// Creature shown in the inspector card, cycled with `Tab`.
    pub selected: Option<CreatureRef>,
    /// What [`Modal::Away`] reports.
    pub away: Option<OfflineReport>,
    /// Tab and highlight of [`Modal::Builder`].
    pub builder: BuilderState,
    /// Brush of [`Modal::Sculpt`].
    pub sculpt: SculptState,
    /// Band and dial position of [`Modal::Radio`].
    pub radio: RadioTuner,
    /// What the sound system is doing, refreshed every frame.
    pub audio: AudioStatus,
}

/// Water by day, at dawn/dusk, and at night.
const WATER_DAY: Color = Color::Rgb(10, 34, 64);
const WATER_DUSK: Color = Color::Rgb(36, 22, 56);
const WATER_NIGHT: Color = Color::Rgb(3, 8, 24);
const SAND: Color = Color::Rgb(194, 160, 104);
const PEBBLE: Color = Color::Rgb(140, 120, 96);
const WEED: Color = Color::Rgb(64, 180, 96);
const FLAKE: Color = Color::Rgb(232, 176, 96);
const WAFER: Color = Color::Rgb(196, 150, 92);
const BLOODWORM: Color = Color::Rgb(220, 60, 70);
const VEGGIE: Color = Color::Rgb(120, 200, 90);
const ROTTING_FOOD: Color = Color::Rgb(120, 110, 60);
const WASTE: Color = Color::Rgb(110, 84, 60);
const BUBBLE: Color = Color::Rgb(170, 220, 255);
const ALGAE: Color = Color::Rgb(46, 112, 62);
/// Algae on plants and hardscape: olive, so it shows against green leaves.
const FILM: Color = Color::Rgb(128, 122, 48);
const EGG: Color = Color::Rgb(214, 196, 150);
const BERRY: Color = Color::Rgb(235, 120, 130);
const HEART: Color = Color::Rgb(255, 120, 170);
const MARKER: Color = Color::Rgb(255, 230, 120);

/// Split the screen into the tank (80% of the height) and the HUD below it.
fn layout(area: Rect) -> [Rect; 2] {
    Layout::vertical([Constraint::Percentage(80), Constraint::Fill(1)]).areas(area)
}

fn tank_block() -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .title(" termquarium ")
        .title_alignment(Alignment::Center)
}

/// Size of the tank interior for a given terminal size.
///
/// The simulation uses this as its coordinate space, so it must match what
/// [`draw`] renders into.
/// Where the tank interior sits on a terminal of this size: a creature at
/// tank cell `(x, y)` is drawn at `(rect.x + x, rect.y + y)`.
pub fn tank_rect(terminal: Size) -> Rect {
    let [tank, _] = layout(Rect::from((Position::ORIGIN, terminal)));
    tank_block().inner(tank)
}

pub fn tank_size(terminal: Size) -> Size {
    let [tank, _] = layout(Rect::from((Position::ORIGIN, terminal)));
    tank_block().inner(tank).as_size()
}

pub fn draw(frame: &mut Frame, world: &World, ui: &mut UiState) {
    let [tank_area, hud_area] = layout(frame.area());

    let block = tank_block();
    let inner = block.inner(tank_area);
    frame.render_widget(block, tank_area);
    frame.render_widget(Tank { world }, inner);
    let radio = ui.audio.radio_on().then(|| {
        let name = ui.audio.station_name.clone().unwrap_or_default();
        if world.config.audio_enabled {
            name
        } else {
            format!("{name} (muted)")
        }
    });
    frame.render_widget(
        Hud {
            world,
            food: world.active_food,
            radio,
            dock: world.config.tuner_docked.then_some(MiniTuner {
                tuner: &ui.radio,
                status: &ui.audio,
                config: &world.config,
                tick: world.tick,
            }),
        },
        hud_area,
    );

    if let Some(info) = ui.selected.and_then(|who| world.inspect(who)) {
        draw_selection_marker(frame.buffer_mut(), inner, world, &info);
        draw_inspector(frame, inner, &info);
    }

    match ui.modal {
        Some(Modal::Help) => draw_help(frame),
        Some(Modal::Shop) => draw_shop(frame, world, ui.shop_selected),
        Some(Modal::Feed) => draw_feed(frame, world, world.active_food),
        Some(Modal::Away) => {
            if let Some(report) = &ui.away {
                draw_away(frame, world, report);
            }
        }
        Some(Modal::Radio) => {
            let area = frame.area();
            draw_radio(frame, area, &ui.radio, &ui.audio, &world.config, world.tick);
        }
        Some(Modal::Builder) => {
            draw_builder(frame, inner, world, &mut ui.builder);
            let rows = builder::builder_rows(world, ui.builder.tab);
            if let Some(BuilderAction::Placed(id)) = ui.builder.selected_action(&rows) {
                draw_decoration_marker(frame.buffer_mut(), inner, world, id);
            }
        }
        Some(Modal::Sculpt) => draw_sculpt(frame, inner, world, &ui.sculpt),
        None => {}
    }
}

/// The sculpting overlay: a brush marker on the ground and a key bar along
/// the top of the tank.
fn draw_sculpt(frame: &mut Frame, tank: Rect, world: &World, brush: &SculptState) {
    let buf = frame.buffer_mut();
    let width = tank.width.min(world.width);
    let lo = brush.x.saturating_sub(brush.radius);
    let hi = brush
        .x
        .saturating_add(brush.radius)
        .min(width.saturating_sub(1));
    for x in lo..=hi.max(lo) {
        if x >= width {
            break;
        }
        let ground = world.floor_row(x);
        let y = ground.saturating_sub(u16::from(x != brush.x));
        let (glyph, bold) = if x == brush.x {
            ('▼', true)
        } else {
            ('·', false)
        };
        if y < tank.height
            && let Some(cell) = buf.cell_mut((tank.x + x, tank.y + y))
        {
            let mut style = Style::new().fg(MARKER);
            if bold {
                style = style.add_modifier(Modifier::BOLD);
            }
            cell.set_char(glyph).set_style(style);
        }
    }

    let tools: Vec<Span> = crate::sim::terrain::Sculpt::ALL
        .iter()
        .map(|&t| {
            if t == brush.tool {
                Span::styled(
                    format!(" {} ", t.label()),
                    Style::new().fg(Color::Black).bg(Color::LightCyan).bold(),
                )
            } else {
                Span::styled(format!(" {} ", t.label()), Style::new().fg(Color::White))
            }
        })
        .collect();
    let mut spans = vec![Span::styled(
        " SCULPT ",
        Style::new().fg(Color::Black).bg(Color::LightYellow).bold(),
    )];
    spans.extend(tools);
    spans.push(Span::styled(
        format!(
            " brush {} · height {}/{} ",
            brush.radius * 2 + 1,
            world.terrain_height(brush.x),
            world.terrain_cap()
        ),
        Style::new().fg(Color::LightCyan),
    ));
    spans.push(Span::styled(
        "←→ move  ↑ raise  ↓ lower  s smooth  Tab tool  [ ] brush  0 flatten  mouse drag  Esc done",
        Style::new().fg(Color::Gray),
    ));
    let bar = Rect::new(tank.x, tank.y, tank.width, 1.min(tank.height));
    frame.render_widget(Clear, bar);
    frame.render_widget(Paragraph::new(Line::from(spans)), bar);
}

/// The water colour for the lights right now: deep blue by day, violet at
/// dawn and dusk, near-black at night, blended smoothly in between, then
/// shaded by any overgrown canopy.
fn water_color(world: &World) -> Color {
    let blend = |a: Color, b: Color, t: f32| match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let mix =
                |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
            Color::Rgb(mix(r1, r2), mix(g1, g2), mix(b1, b2))
        }
        _ => b,
    };
    let d = world.daylight().clamp(0.0, 1.0);
    let tint = if d < 0.5 {
        blend(WATER_NIGHT, WATER_DUSK, d * 2.0)
    } else {
        blend(WATER_DUSK, WATER_DAY, (d - 0.5) * 2.0)
    };
    dim_color(tint, world.tank_light())
}

/// A bubble's glyph for how far it has risen: a speck (`.`) near where it
/// starts, growing to `o` and then `O` as the pressure drops near the top.
fn rising_glyph(y: f32, water_rows: u16, mid: char) -> char {
    let frac = y / f32::from(water_rows.max(1));
    if frac < 0.34 {
        'O'
    } else if frac < 0.67 {
        mid
    } else {
        '.'
    }
}

/// Columns of bubbles `(x, y)` rising from every aerator (see
/// [`PLUME_BUBBLES_PER_MINUTE`]), animated by the tick.
fn aerator_bubbles(world: &World) -> Vec<(i32, i32)> {
    const SPACING: u64 = 3;
    const WOBBLE: [i32; 8] = [0, 0, 1, 1, 0, 0, -1, -1];
    let mut out = Vec::new();
    for placed in world.visible_decorations() {
        let Some(def) = world.registry.decor.get(&placed.decor_id) else {
            continue;
        };
        if def.stats.bubbles_per_minute < PLUME_BUBBLES_PER_MINUTE {
            continue;
        }
        let Some((bx, by)) = world.decoration_point(placed, def, "bubbles") else {
            continue;
        };
        let (bx, by) = (bx.round() as i32, by.round() as i32);
        let t = (world.tick / 2).wrapping_add(placed.anim_offset);
        for y in 0..by {
            let rise = y as u64 + t;
            if !rise.is_multiple_of(SPACING) {
                continue;
            }
            let bubble = rise / SPACING;
            let wobble = WOBBLE[((bubble + y as u64 / 2) % WOBBLE.len() as u64) as usize];
            out.push((bx + wobble, y));
        }
    }
    out
}

/// A `▼` over the decoration the builder has highlighted.
fn draw_decoration_marker(buf: &mut Buffer, tank: Rect, world: &World, placed_id: u64) {
    let Some(placed) = world.decorations.iter().find(|d| d.id == placed_id) else {
        return;
    };
    let Some(def) = world.registry.decor.get(&placed.decor_id) else {
        return;
    };
    let Some((_, _, top, _)) = world.decoration_footprint(placed, def) else {
        return;
    };
    let y = top.saturating_sub(1);
    if placed.x < tank.width.min(world.width)
        && y < tank.height
        && let Some(cell) = buf.cell_mut((tank.x + placed.x, tank.y + y))
    {
        cell.set_char('▼')
            .set_style(Style::new().fg(MARKER).add_modifier(Modifier::BOLD));
    }
}

struct Tank<'a> {
    world: &'a World,
}

impl Widget for Tank<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let world = self.world;
        // The sim may lag a resize by a frame; draw only what both agree on.
        let width = area.width.min(world.width);
        let height = area.height.min(world.height);
        if width == 0 || height == 0 {
            return;
        }
        let water_bg = water_color(world);
        buf.set_style(area, Style::new().bg(water_bg));
        // The gravel catches less light after dark.
        let floor_light = 0.55 + 0.45 * world.daylight().clamp(0.0, 1.0);

        let put = |buf: &mut Buffer, x: u16, y: u16, ch: char, style: Style| {
            if x < width
                && y < height
                && let Some(cell) = buf.cell_mut((area.x + x, area.y + y))
            {
                cell.set_char(ch).set_style(style);
            }
        };

        let water_rows = world.water_rows();
        for row in 0..world.substrate_rows() {
            let y = water_rows + row;
            let color = dim_color(if row == 0 { SAND } else { PEBBLE }, floor_light);
            for x in 0..width {
                put(
                    buf,
                    x,
                    y,
                    world.substrate_glyph(x, row),
                    Style::new().fg(color),
                );
            }
        }

        // Mounds of gravel piled above the flat floor.
        for x in 0..width {
            let height = world.terrain_height(x);
            for k in 0..height {
                let Some(y) = (water_rows - 1).checked_sub(k) else {
                    break;
                };
                let top = k + 1 == height;
                let color = dim_color(if top { SAND } else { PEBBLE }, floor_light);
                put(
                    buf,
                    x,
                    y,
                    world.substrate_glyph(x, if top { 0 } else { 1 }),
                    Style::new().fg(color),
                );
            }
        }

        // A subtle film of algae on the glass and the gravel.
        let algae_style = Style::new().fg(ALGAE);
        for patch in world.algae.iter().filter(|a| !a.surface.is_structure()) {
            put(buf, patch.x, patch.y, patch.glyph(), algae_style);
        }
        // Fouling tints the host's own art, so its shape stays readable; only
        // a thick patch swaps in the algae glyph.
        let foul = |buf: &mut Buffer, kind: HostKind, id: u64| {
            let host = HostRef { kind, id };
            for patch in &world.algae {
                if patch.hold.is_some_and(|h| h.host == host)
                    && patch.x < width
                    && patch.y < height
                    && let Some(cell) = buf.cell_mut((area.x + patch.x, area.y + patch.y))
                {
                    cell.set_fg(FILM);
                    if patch.growth >= 0.75 {
                        cell.set_char(patch.glyph());
                    }
                }
            }
        };

        // Background hardscape (river rocks, slate, driftwood, caves, castle).
        let visible_water = water_rows.min(height);
        let atlas = SpriteAtlas::from_registry(&world.registry);
        let ground = world.terrain_profile();
        for placed in world.visible_decorations() {
            if let Some(def) = world.registry.decor.get(&placed.decor_id)
                && def.placement.layer == Layer::Background
            {
                let lift = world.terrain_height(placed.x);
                atlas.draw_decoration(
                    placed,
                    def,
                    world.tick,
                    area,
                    width,
                    visible_water,
                    lift,
                    buf,
                );
                foul(buf, HostKind::Hardscape, placed.id);
            }
        }

        // Living aquatic plants grow up from the substrate (or float at the surface).
        for plant in world.visible_plants() {
            if let Some(def) = world.registry.plants.get(&plant.species_id) {
                let rows = world.plant_rows(plant).min(visible_water);
                atlas.draw_plant(plant, def, world.tick, area, width, rows, buf);
                foul(buf, HostKind::Plant, plant.id);
            }
        }

        // Aerator streams rise behind the fish.
        let stream = Style::new().fg(BUBBLE);
        for (x, y) in aerator_bubbles(world) {
            if x >= 0 && y >= 0 {
                let glyph = rising_glyph(y as f32, water_rows, 'o');
                put(buf, x as u16, y as u16, glyph, stream);
            }
        }

        // Particles sit behind the fish. Positions are clamped by the sim, but
        // `put` still clips in case the sim lags a resize.
        let cell = |x: f32, y: f32| (x.round().max(0.0) as u16, y.round().max(0.0) as u16);
        for waste in &world.waste {
            let (x, y) = cell(waste.x, waste.y);
            put(
                buf,
                x,
                y,
                if waste.settled_secs.is_some() {
                    '_'
                } else {
                    ','
                },
                Style::new().fg(WASTE),
            );
        }
        for food in &world.food {
            let (x, y) = cell(food.x, food.y);
            let color = if food.is_rotting() {
                ROTTING_FOOD
            } else {
                food_color(food.kind)
            };
            put(buf, x, y, food.glyph, Style::new().fg(color));
        }

        // Draw fish sprites above the substrate, clipped safely to the visible water region.
        // Corpses first so living fish swim in front of them.
        for fish in world
            .fish
            .iter()
            .filter(|f| !f.is_alive())
            .chain(world.fish.iter().filter(|f| f.is_alive()))
        {
            atlas.draw_fish(fish, world.tick, area, width, visible_water, &ground, buf);
        }

        // Foreground decorations (treasure chest, air stone) sit in front of fish.
        for placed in world.visible_decorations() {
            if let Some(def) = world.registry.decor.get(&placed.decor_id)
                && def.placement.layer == Layer::Foreground
            {
                let lift = world.terrain_height(placed.x);
                atlas.draw_decoration(
                    placed,
                    def,
                    world.tick,
                    area,
                    width,
                    visible_water,
                    lift,
                    buf,
                );
                foul(buf, HostKind::Hardscape, placed.id);
            }
        }

        // Cleaners sit on the glass and gravel, in front of the fish.
        for inv in &world.invertebrates {
            atlas.draw_invertebrate(inv, world.tick, area, width, visible_water, &ground, buf);
        }
        // Snail egg clutches cling to the glass near the waterline.
        for clutch in &world.egg_clutches {
            let style = if clutch.progress() >= 0.75 {
                Style::new().fg(BERRY)
            } else {
                Style::new().fg(EGG)
            };
            put(buf, clutch.x, clutch.y, clutch.glyph(), style);
        }

        // Fish eggs stuck to their leaf or slate, reddening as they develop.
        for nest in world.nests.iter().filter(|n| !n.hatched()) {
            let style = if nest.progress() >= 0.75 {
                Style::new().fg(BERRY)
            } else {
                Style::new().fg(EGG)
            };
            let (x, y) = cell(nest.x, nest.y);
            for k in 0..nest.eggs.clamp(1, 3) {
                put(buf, (x + k).saturating_sub(1), y, '°', style);
            }
        }

        let heart = Style::new().fg(HEART).add_modifier(Modifier::BOLD);
        for h in &world.hearts {
            let (x, y) = cell(h.x, h.y);
            put(buf, x, y, '<', heart);
            put(buf, x.saturating_add(1), y, '3', heart);
        }

        for bubble in &world.bubbles {
            let (x, y) = cell(bubble.x, bubble.y);
            let glyph = rising_glyph(bubble.y, water_rows, bubble.glyph);
            put(buf, x, y, glyph, Style::new().fg(BUBBLE));
        }
        if world.ripple_secs > 0.0 {
            let ripple = Style::new().fg(BUBBLE);
            for x in 0..width {
                let glyph = if (x as u64 + world.tick / 2) % 4 < 2 {
                    '~'
                } else {
                    '-'
                };
                put(buf, x, 0, glyph, ripple);
            }
        }
    }
}

/// The colour a fresh piece of `kind` is drawn in.
fn food_color(kind: FoodKind) -> Color {
    match kind {
        FoodKind::Flakes => FLAKE,
        FoodKind::Wafers => WAFER,
        FoodKind::Bloodworms => BLOODWORM,
        FoodKind::Veggie => VEGGIE,
    }
}

struct Hud<'a> {
    world: &'a World,
    /// The food `f` drops.
    food: FoodKind,
    /// The station the radio is playing, if it's on.
    radio: Option<String>,
    /// The compact tuner, if it's docked.
    dock: Option<MiniTuner<'a>>,
}

impl Widget for Hud<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let world = self.world;
        let quality = world.water_quality;
        let quality_color = match quality {
            q if q >= 70.0 => Color::Green,
            q if q >= 40.0 => Color::Yellow,
            _ => Color::Red,
        };
        let ph_color = ph_color(world.ph);
        let nh3_color = ammonia_color(world.ammonia);
        let no3_color = nitrate_color(world.nitrate);
        let light_color = match world.light_phase() {
            LightPhase::Day => Color::LightYellow,
            LightPhase::Dusk => Color::Rgb(255, 170, 60),
            LightPhase::Night => Color::LightBlue,
        };
        let alive = world.fish.iter().filter(|f| f.is_alive()).count();
        let sick = world.fish.iter().filter(|f| f.is_sick()).count();
        let dead = world.fish.len() - alive;

        let key_style = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        let meta_key_style = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
        let desc_style = Style::new().fg(Color::Gray);
        let key_spans = vec![
            Span::styled(" f", key_style),
            Span::styled(" feed ", desc_style),
            Span::styled(
                self.food.short_name(),
                Style::new()
                    .fg(food_color(self.food))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ", desc_style),
            Span::styled("F", key_style),
            Span::styled(" foods  ", desc_style),
            Span::styled("+/-", key_style),
            Span::styled(" heat  ", desc_style),
            Span::styled("w", key_style),
            Span::styled(" water  ", desc_style),
            Span::styled("t", key_style),
            Span::styled(" trim  ", desc_style),
            Span::styled("m", key_style),
            Span::styled(" meds  ", desc_style),
            Span::styled("c", key_style),
            Span::styled(" net  ", desc_style),
        ];
        // Where the hints split when they need two rows.
        let split = key_spans.len();
        let key_spans = [
            key_spans,
            vec![
                Span::styled("s", key_style),
                Span::styled(" shop  ", desc_style),
                Span::styled("b", key_style),
                Span::styled(" build  ", desc_style),
                Span::styled("r", key_style),
                Span::styled(" radio  ", desc_style),
                Span::styled("Tab", key_style),
                Span::styled(" inspect  ", desc_style),
                Span::styled("?", meta_key_style),
                Span::styled(" help  ", desc_style),
                Span::styled("q", meta_key_style),
                Span::styled(" quit ", desc_style),
            ],
        ]
        .concat();
        let keys_right = Line::from(key_spans.clone()).right_aligned();
        let keys_left = Line::from(key_spans.clone());

        // Hints split over two rows, with the second row indented.
        let (first, second) = key_spans.split_at(split);
        let first = Line::from(first.to_vec());
        let mut second = second.to_vec();
        second.insert(0, Span::raw(" "));
        let second = Line::from(second);

        let block = Block::bordered().border_type(BorderType::Rounded);
        let inner = block.inner(area);
        // The docked tuner sits right of the rows under the stats, always
        // leaving the notice a full-width row below it where there is one.
        let dock_rows: u16 = match inner.height {
            0..=2 => 0,
            3 => 1,
            _ => 2,
        };
        // What the hints need beside it: one row each way when short.
        let hints_width = if dock_rows == 2 {
            first.width().max(second.width())
        } else {
            keys_left.width()
        };
        let docked = self.dock.is_some()
            && dock_rows > 0
            && usize::from(inner.width) >= hints_width + usize::from(MiniTuner::width(dock_rows));
        let dock_rows = if docked { dock_rows } else { 0 };
        let dock_width = if docked {
            MiniTuner::width(dock_rows)
        } else {
            0
        };
        let left_width = inner.width - dock_width;

        let label_style = Style::new().fg(Color::Gray);
        let value_style = Style::new().fg(Color::White).add_modifier(Modifier::BOLD);
        let sep = Span::styled(" │ ", label_style);
        let mut spans = vec![
            Span::styled(" Tick ", label_style),
            Span::styled(world.tick.to_string(), value_style),
            sep.clone(),
            Span::styled("Temp ", label_style),
            Span::styled(
                format!("{:.1} °C", world.temperature_c),
                Style::new()
                    .fg(Color::LightCyan)
                    .add_modifier(Modifier::BOLD),
            ),
            // While the heater is still getting there, show where it's headed.
            Span::styled(
                if (world.heater_setpoint_c - world.temperature_c).abs() > 0.15 {
                    format!(" → {:.1}", world.heater_setpoint_c)
                } else {
                    String::new()
                },
                Style::new()
                    .fg(Color::LightYellow)
                    .add_modifier(Modifier::BOLD),
            ),
            sep.clone(),
            Span::styled("Water ", label_style),
            Span::styled(
                format!("{:.0}%", quality.floor()),
                Style::new().fg(quality_color).add_modifier(Modifier::BOLD),
            ),
            sep.clone(),
            Span::styled("pH ", label_style),
            Span::styled(
                format!("{:.1}", world.ph),
                Style::new().fg(ph_color).add_modifier(Modifier::BOLD),
            ),
            sep.clone(),
            Span::styled("NH3 ", label_style),
            Span::styled(
                format!("{:.1}", world.ammonia),
                Style::new().fg(nh3_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" NO3 ", label_style),
            Span::styled(
                format!("{:.0}", world.nitrate.round()),
                Style::new().fg(no3_color).add_modifier(Modifier::BOLD),
            ),
            sep.clone(),
            Span::styled("Fish ", label_style),
            Span::styled(alive.to_string(), value_style),
            sep.clone(),
            Span::styled("TP ", label_style),
            Span::styled(
                format!("{:.0}", world.tank_points.floor()),
                Style::new()
                    .fg(Color::LightYellow)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if sick > 0 {
            spans.extend([
                sep.clone(),
                Span::styled(
                    format!("{sick} sick"),
                    Style::new()
                        .fg(Color::LightGreen)
                        .add_modifier(Modifier::BOLD),
                ),
            ]);
        }
        if dead > 0 {
            spans.extend([
                sep.clone(),
                Span::styled(
                    format!("{dead} dead"),
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                ),
            ]);
        }
        if world.is_overgrown() {
            let light_pct = (world.tank_light() * 100.0).round() as u16;
            spans.extend([
                sep.clone(),
                Span::styled(
                    format!("Overgrown ({light_pct}%)"),
                    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                ),
            ]);
        }
        if !world.medicine_ready() {
            let secs = world
                .medicine_cooldown_ticks
                .div_ceil(world.tick_rate.max(1) as u64);
            spans.extend([
                sep.clone(),
                Span::styled(
                    format!("Meds {secs}s"),
                    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                ),
            ]);
        }
        if world.config.free_build {
            spans.extend([
                sep.clone(),
                Span::styled(
                    "Free build",
                    Style::new()
                        .fg(Color::LightGreen)
                        .add_modifier(Modifier::BOLD),
                ),
            ]);
        }
        // The docked tuner already says what's on.
        if let Some(station) = self.radio.as_ref().filter(|_| !docked) {
            let name: String = station.chars().take(28).collect();
            spans.extend([
                sep.clone(),
                Span::styled(format!("♪ {name}"), Style::new().fg(Color::LightMagenta)),
            ]);
        }
        // The tank clock, coloured by the lights, goes last so a narrow
        // terminal drops it first. Pinned lights show which phase they hold.
        spans.extend([
            sep.clone(),
            Span::styled(
                {
                    let (h, m) = world.clock_hm();
                    match world.config.lighting_mode {
                        LightingMode::Auto => format!("{h:02}:{m:02}"),
                        mode => format!("{h:02}:{m:02} {}", mode.label()),
                    }
                },
                Style::new().fg(light_color).add_modifier(Modifier::BOLD),
            ),
        ]);
        let stats = Line::from(spans);

        // Too small for the dock: a badge on the bottom border, which holds
        // no other text.
        let block = match self.dock.as_ref().filter(|_| !docked) {
            Some(dock) => match dock.badge(inner.width) {
                Some(badge) => block.title_bottom(badge.right_aligned()),
                None => block,
            },
            None => block,
        };
        block.render(area, buf);
        if inner.height == 0 {
            return;
        }
        let row = Rect { height: 1, ..inner };
        // Show stats and key hints side-by-side when wide enough; otherwise
        // place key hints on the second HUD row so they remain visible on
        // narrower terminals.
        let one_line = inner.width as usize >= stats.width() + keys_right.width();
        // Rows under the stats that hold key hints.
        let key_rows = if one_line {
            keys_right.render(row, buf);
            vec![]
        } else if keys_left.width() > usize::from(left_width) && inner.height > 3 {
            // Hints too wide for one row wrap onto a second when the HUD is
            // tall enough, so `quit` and friends never fall off the end.
            vec![first, second]
        } else {
            vec![keys_left]
        };
        stats.render(row, buf);
        let notice_row = 1 + (key_rows.len() as u16).max(dock_rows);
        for (i, keys) in (1..).zip(key_rows) {
            if i < inner.height {
                keys.render(
                    Rect {
                        y: inner.y + i,
                        width: left_width,
                        ..row
                    },
                    buf,
                );
            }
        }
        if let Some(dock) = self.dock.as_ref().filter(|_| docked) {
            dock.render(
                Rect::new(inner.x + left_width, inner.y + 1, dock_width, dock_rows),
                buf,
            );
        }
        if let Some(notice) = world.notice()
            && inner.height > notice_row
        {
            Line::from(Span::styled(
                format!(" {notice}"),
                Style::new().fg(Color::White).add_modifier(Modifier::ITALIC),
            ))
            .render(
                Rect {
                    y: inner.y + notice_row,
                    ..row
                },
                buf,
            );
        }
    }
}

fn draw_help(frame: &mut Frame) {
    let lines = vec![
        Line::from("Keys").bold().centered(),
        Line::default(),
        Line::from(vec![
            Span::raw("  q / Esc  ").bold(),
            Span::raw("quit (or close this)"),
        ]),
        Line::from(vec![
            Span::raw("  ?        ").bold(),
            Span::raw("toggle help"),
        ]),
        Line::from(vec![
            Span::raw("  clock    ").bold(),
            Span::raw("lights 08:00-20:00 (yellow), dusk"),
        ]),
        Line::from(vec![
            Span::raw("           ").bold(),
            Span::raw("(orange), night (blue); pin them in b"),
        ]),
        Line::from(vec![
            Span::raw("  f        ").bold(),
            Span::raw("drop the selected food"),
        ]),
        Line::from(vec![
            Span::raw("  1-4      ").bold(),
            Span::raw("choose food: flakes, cory wafers,"),
        ]),
        Line::from(vec![
            Span::raw("           ").bold(),
            Span::raw("bloodworms, veggie wafers"),
        ]),
        Line::from(vec![
            Span::raw("  F        ").bold(),
            Span::raw("feed selector (Tab to cycle)"),
        ]),
        Line::from(vec![
            Span::raw("  + / -    ").bold(),
            Span::raw("heater warmer / cooler"),
        ]),
        Line::from(vec![
            Span::raw("  w        ").bold(),
            Span::raw("partial water change"),
        ]),
        Line::from(vec![
            Span::raw("  m        ").bold(),
            Span::raw("give medicine to sick fish"),
        ]),
        Line::from(vec![
            Span::raw("  c        ").bold(),
            Span::raw("net out dead fish"),
        ]),
        Line::from(vec![
            Span::raw("  t        ").bold(),
            Span::raw("trim overgrown plants"),
        ]),
        Line::from(vec![
            Span::raw("  s        ").bold(),
            Span::raw("shop: spend Tank Points"),
        ]),
        Line::from(vec![
            Span::raw("  b        ").bold(),
            Span::raw("builder: aquascape, spawn, settings,"),
        ]),
        Line::from(vec![
            Span::raw("           ").bold(),
            Span::raw("content packs (←→ tabs, ↑↓, Enter)"),
        ]),
        Line::from(vec![
            Span::raw("  e        ").bold(),
            Span::raw("sculpt the substrate: ←→ move, ↑↓ raise/"),
        ]),
        Line::from(vec![
            Span::raw("           ").bold(),
            Span::raw("lower, s smooth, Tab tool, [ ] brush, mouse"),
        ]),
        Line::from(vec![
            Span::raw("   in b    ").bold(),
            Span::raw(", . move hardscape  x remove"),
        ]),
        Line::from(vec![
            Span::raw("           ").bold(),
            Span::raw("+ - adjust  r reload content"),
        ]),
        Line::from(vec![
            Span::raw("  r        ").bold(),
            Span::raw("radio tuner: internet radio by band"),
        ]),
        Line::from(vec![
            Span::raw("   in r    ").bold(),
            Span::raw("←→ band  ↑↓ tune  Enter play/stop"),
        ]),
        Line::from(vec![
            Span::raw("           ").bold(),
            Span::raw("+ - volume b bubbles m mute d dock"),
        ]),
        Line::from(vec![
            Span::raw("  n / N    ").bold(),
            Span::raw("next / prev station (docked or on)"),
        ]),
        Line::from(vec![
            Span::raw("  Tab      ").bold(),
            Span::raw("inspect next creature"),
        ]),
        Line::from(vec![
            Span::raw("  S-Tab    ").bold(),
            Span::raw("inspect previous creature"),
        ]),
        Line::from(vec![
            Span::raw("  click    ").bold(),
            Span::raw("inspect the creature under the mouse"),
        ]),
    ];
    let height = lines.len() as u16 + 2;
    let area = centered(frame.area(), 50, height);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(" Help "),
        ),
        area,
    );
}

/// What each food is for, as the feed selector describes it.
fn food_blurb(kind: FoodKind) -> &'static str {
    match kind {
        FoodKind::Flakes => "floats, then drifts down: tetras, angels",
        FoodKind::Wafers => "sinks fast to the gravel: corys, cleaners",
        FoodKind::Bloodworms => "protein treat: colour + breeding; fouls",
        FoodKind::Veggie => "sinks: snails, shrimp, greens for angels",
    }
}

/// The compact feed selector: pick a food and drop it.
fn draw_feed(frame: &mut Frame, world: &World, selected: FoodKind) {
    let mut lines = vec![Line::default()];
    for kind in FoodKind::ALL {
        let chosen = kind == selected;
        let marker = if chosen { "▶ " } else { "  " };
        let name_style = if chosen {
            Style::new()
                .fg(food_color(kind))
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            Style::new()
                .fg(food_color(kind))
                .add_modifier(Modifier::BOLD)
        };
        lines.push(Line::from(vec![
            Span::raw(format!(" {marker}")),
            Span::styled(kind.key().to_string(), Style::new().fg(Color::Cyan).bold()),
            Span::raw(" "),
            Span::styled(kind.name(), name_style),
        ]));
        lines.push(Line::from(
            Span::raw(format!("      {}", food_blurb(kind))).gray(),
        ));
    }
    lines.push(Line::default());
    let in_tank = world.food.len();
    lines.push(Line::from(
        Span::raw(format!(" {in_tank} pieces of food in the tank")).gray(),
    ));
    let height = lines.len() as u16 + 2;
    let area = centered(frame.area(), 50, height);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(" Feed ")
                .title_bottom(
                    Line::from(" Tab/↑↓ choose · Enter drop · 1-4 quick · Esc ").centered(),
                ),
        ),
        area,
    );
}

fn draw_shop(frame: &mut Frame, world: &World, selected: usize) {
    let items = world.shop_items();
    let area = frame.area();
    let width = 52.min(area.width);
    // Rows available for the catalog: two border rows, a title, a blank, the
    // points line, a blank and the hint line.
    let max_rows = usize::from(area.height.saturating_sub(7)).max(1);
    let selected = if items.is_empty() {
        0
    } else {
        selected.min(items.len() - 1)
    };
    let start = selected.saturating_sub(max_rows.saturating_sub(1));

    let mut lines = vec![
        Line::from(format!("Tank Points: {:.0}", world.tank_points.floor())).centered(),
        Line::default(),
    ];
    for (i, item) in items.iter().enumerate().skip(start).take(max_rows) {
        let tag = match item.category {
            ShopCategory::Fish => "fish",
            ShopCategory::Invertebrate => "cleaner",
            ShopCategory::Plant => "cutting",
            ShopCategory::Hardscape => "decor",
        };
        let text = format!(
            " {:>2}. {:<18} {:>4} TP  {:<7} {} in tank",
            i + 1,
            item.name,
            item.price,
            tag,
            item.count
        );
        let style = if i == selected {
            Style::new().fg(Color::Black).bg(Color::LightCyan).bold()
        } else {
            Style::new()
        };
        lines.push(Line::from(Span::styled(text, style)));
    }
    lines.push(Line::default());
    lines.push(
        Line::from("  \u{2191}/\u{2193} choose   Enter buy   s / Esc close")
            .italic()
            .centered(),
    );

    let height = (lines.len() as u16 + 2).min(area.height);
    let area = centered(area, width, height);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(" Shop "),
        ),
        area,
    );
}

/// One-word water status, on the same thresholds as the HUD's colours.
fn water_status(quality: f32) -> (&'static str, Color) {
    match quality {
        q if q >= 70.0 => ("clear", Color::Green),
        q if q >= 40.0 => ("cloudy", Color::Yellow),
        _ => ("foul", Color::Red),
    }
}

fn ph_color(ph: f32) -> Color {
    match ph {
        p if (6.4..=7.6).contains(&p) => Color::LightCyan,
        p if (6.0..=8.0).contains(&p) => Color::Yellow,
        _ => Color::LightRed,
    }
}

fn ammonia_color(ammonia: f32) -> Color {
    match ammonia {
        a if a < 0.25 => Color::Green,
        a if a < 1.0 => Color::Yellow,
        _ => Color::Red,
    }
}

fn nitrate_color(nitrate: f32) -> Color {
    match nitrate {
        n if n < 20.0 => Color::Green,
        n if n < 40.0 => Color::Yellow,
        _ => Color::Red,
    }
}

/// The "While you were away..." summary: time away, births, deaths (eaten
/// ones included), growth, fin nips, how the plants, algae and water
/// chemistry changed, and what needs doing now.
///
/// Every line is drawn in bright, high-contrast colours: never `DarkGray`
/// or `DIM`, which wash out against the dark tank.
fn draw_away(frame: &mut Frame, world: &World, report: &OfflineReport) {
    /// Most deaths or milestones listed before "+N more".
    const LIST_LIMIT: usize = 4;
    let label = |text: &str| {
        Span::styled(
            format!(" {text:<8} "),
            Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
        )
    };
    let indent = || Span::raw(" ".repeat(10));
    let none = || Span::raw("none").gray();
    let arrow = || Span::raw(" \u{2192} ").white();
    let bold = |text: String, color: Color| {
        Span::styled(text, Style::new().fg(color).add_modifier(Modifier::BOLD))
    };

    let mut lines = vec![
        Line::from(vec![
            Span::raw("Away for ").gray(),
            Span::raw(format_age(report.away.as_secs())).bold(),
        ])
        .centered(),
    ];
    if report.simulated.is_zero() && !report.away.is_zero() {
        lines.push(
            Line::from("(catch-up is off: offline_catchup_cap_hours = 0)")
                .gray()
                .centered(),
        );
    } else if report.capped() {
        lines.push(
            Line::from(format!(
                "(the tank caught up on the last {})",
                format_age(report.simulated.as_secs())
            ))
            .gray()
            .centered(),
        );
    }
    lines.push(Line::default());

    let births = report
        .births
        .iter()
        .map(|(species, n)| format!("{n} \u{d7} {}", species.to_lowercase()))
        .collect::<Vec<_>>()
        .join(", ");
    lines.push(Line::from(vec![
        label("Births"),
        if births.is_empty() {
            none()
        } else {
            Span::raw(births).light_green()
        },
    ]));

    for (title, items, style) in [
        ("Deaths", &report.deaths, Style::new().fg(Color::LightRed)),
        (
            "Growth",
            &report.milestones,
            Style::new().fg(Color::LightCyan),
        ),
    ] {
        if items.is_empty() {
            lines.push(Line::from(vec![label(title), none()]));
            continue;
        }
        for (i, item) in items.iter().take(LIST_LIMIT).enumerate() {
            let head = if i == 0 { label(title) } else { indent() };
            lines.push(Line::from(vec![head, Span::styled(item.clone(), style)]));
        }
        if items.len() > LIST_LIMIT {
            lines.push(Line::from(vec![
                indent(),
                Span::raw(format!("+{} more", items.len() - LIST_LIMIT)).gray(),
            ]));
        }
    }

    if report.fins_nipped > 0 {
        lines.push(Line::from(vec![
            label("Fins"),
            Span::raw(format!(
                "{} fin {} by tankmates",
                report.fins_nipped,
                if report.fins_nipped == 1 {
                    "nip"
                } else {
                    "nips"
                }
            ))
            .light_magenta(),
        ]));
    }

    let mut plants = vec![
        label("Plants"),
        Span::raw(report.plants_before.to_string()).white(),
        arrow(),
        Span::raw(report.plants_after.to_string()).white(),
    ];
    let growth = report.plant_growth_percent();
    if growth.abs() >= 0.5 {
        plants.push(Span::raw(format!(", {growth:+.0}% growth")).light_green());
    }
    if report.plants_overgrown > 0 {
        plants.push(Span::raw(format!(", {} overgrown", report.plants_overgrown)).yellow());
    }
    lines.push(Line::from(plants));
    lines.push(Line::from(vec![
        label("Algae"),
        Span::raw(format!(
            "{} \u{2192} {} patches",
            report.algae_before, report.algae_after
        ))
        .white(),
    ]));
    let (status, color) = water_status(world.water_quality);
    lines.push(Line::from(vec![
        label("Water"),
        Span::raw(format!("{:.0}%", report.water_before.floor())).white(),
        arrow(),
        bold(
            format!("{:.0}% {status}", world.water_quality.floor()),
            color,
        ),
        Span::raw(format!(", {:.1} \u{b0}C", world.temperature_c)).light_cyan(),
    ]));
    lines.push(Line::from(vec![
        label("Chem"),
        Span::raw("pH ").white(),
        Span::raw(format!("{:.1}", report.ph_before)).white(),
        arrow(),
        bold(format!("{:.1}", world.ph), ph_color(world.ph)),
        Span::raw("  NH3 ").white(),
        Span::raw(format!("{:.1}", report.ammonia_before)).white(),
        arrow(),
        bold(
            format!("{:.1}", world.ammonia),
            ammonia_color(world.ammonia),
        ),
        Span::raw("  NO3 ").white(),
        Span::raw(format!("{:.0}", report.nitrate_before.round())).white(),
        arrow(),
        bold(
            format!("{:.0}", world.nitrate.round()),
            nitrate_color(world.nitrate),
        ),
    ]));
    lines.push(Line::from(vec![
        label("Points"),
        Span::styled(
            format!("+{:.0} TP", report.tank_points_earned.floor()),
            Style::new().fg(Color::LightYellow),
        ),
    ]));

    // What the tank needs now, with the key that does it.
    let alive: Vec<_> = world.fish.iter().filter(|f| f.is_alive()).collect();
    let dead = world.fish.len() - alive.len();
    let mut todo = Vec::new();
    if dead > 0 {
        todo.push(format!("net {dead} dead (c)"));
    }
    if world.water_quality < 70.0 {
        todo.push("change water (w)".to_string());
    }
    if alive.iter().any(|f| f.is_sick()) {
        todo.push("medicate (m)".to_string());
    }
    if alive.iter().any(|f| f.hunger > 30.0) {
        todo.push("feed (f)".to_string());
    }
    if world.is_overgrown() {
        todo.push("trim (t)".to_string());
    }
    if !todo.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from(vec![
            label("To do"),
            Span::raw(todo.join(", ")).yellow(),
        ]));
    }

    lines.push(Line::default());
    lines.push(
        Line::from("Enter / Esc to continue")
            .white()
            .italic()
            .centered(),
    );

    let area = frame.area();
    let width = 78.min(area.width);
    let height = (lines.len() as u16 + 2).min(area.height);
    let area = centered(area, width, height);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(" While you were away... ")
                .title_alignment(Alignment::Center),
        ),
        area,
    );
}

/// Cells `(left, top, right, bottom)` the selected creature's sprite
/// covers, in water coordinates of a `width` x `water_rows` tank. Mirrors
/// the placement in `SpriteAtlas::draw_fish` and `draw_invertebrate`.
fn sprite_box(
    world: &World,
    info: &CreatureInfo,
    width: u16,
    water_rows: u16,
) -> (i32, i32, i32, i32) {
    if matches!(info.who, CreatureRef::Invertebrate(_)) && info.life_stage == LifeStage::Fry {
        // Drawn as a single glyph.
        let (x, y) = (info.x.round() as i32, info.y.round() as i32);
        return (x, y, x, y);
    }
    let species = world.registry.species.get(&info.species_id);
    let (w, h, anchor) = match species {
        Some(def)
            if info.contact.wall().is_some()
                && info.life_stage != LifeStage::Fry
                && def.sprite.has_climb_frames() =>
        {
            (
                def.sprite.climb_width() as u16,
                def.sprite.climb_height() as u16,
                def.sprite.climb_anchor(),
            )
        }
        _ => {
            let (w, h, ax, ay) = sprite_extent(species, info.life_stage);
            (w, h, Point { x: ax, y: ay })
        }
    };
    let (left, top) = sprite_origin(
        info.x,
        info.y,
        info.contact,
        (w, h),
        anchor,
        width,
        water_rows,
        &world.terrain_profile(),
    );
    (left, top, left + i32::from(w) - 1, top + i32::from(h) - 1)
}

/// A small `▼` (or `▲` when there's no room above) pointing at the selection.
fn draw_selection_marker(buf: &mut Buffer, tank: Rect, world: &World, info: &CreatureInfo) {
    let water = world.water_rows().min(tank.height);
    let width = tank.width.min(world.width);
    let (left, top, right, bottom) = sprite_box(world, info, width, water);
    let x = info.x.round() as i32;
    // A climber is drawn flush against the glass, wherever its anchor is.
    let x = if info.contact.wall().is_some() {
        x.clamp(left, right.max(left))
    } else {
        x
    };
    let (y, glyph) = if top > 0 {
        (top - 1, '▼')
    } else {
        (bottom + 1, '▲')
    };
    let water = i32::from(water);
    if (0..i32::from(tank.width)).contains(&x)
        && (0..water).contains(&y)
        && let Some(cell) = buf.cell_mut((tank.x + x as u16, tank.y + y as u16))
    {
        cell.set_char(glyph)
            .set_style(Style::new().fg(MARKER).add_modifier(Modifier::BOLD));
    }
}

/// A 0–100 value as a short bar, e.g. `██████░░░░`.
fn meter(value: f32, cells: usize) -> String {
    let filled = ((value.clamp(0.0, 100.0) / 100.0) * cells as f32).round() as usize;
    "█".repeat(filled) + &"░".repeat(cells - filled)
}

/// `90` → `1m 30s`, `7200` → `2h 0m`, `200000` → `2d 7h`.
fn format_age(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    match (d, h, m) {
        (0, 0, _) => format!("{m}m {}s", secs % 60),
        (0, _, _) => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h"),
    }
}

fn stage_label(stage: LifeStage) -> &'static str {
    match stage {
        LifeStage::Fry => "Fry",
        LifeStage::Juvenile => "Juvenile",
        LifeStage::Adult => "Adult",
        LifeStage::Elder => "Elder",
    }
}

fn variant_label(variant: ColorVariant) -> &'static str {
    match variant {
        ColorVariant::Standard => "Standard",
        ColorVariant::Gold => "Gold",
        ColorVariant::Albino => "Albino",
        ColorVariant::Pastel => "Pastel",
    }
}

fn status_color(status: Status) -> Color {
    match status {
        Status::Wandering | Status::Resting => Color::Gray,
        Status::Schooling | Status::Shoaling => Color::LightCyan,
        Status::Foraging | Status::Sifting => Color::LightYellow,
        Status::Sparring => Color::Cyan,
        Status::Playing => BUBBLE,
        Status::AirGulp => BUBBLE,
        Status::GlassSurfing | Status::Lethargic => Color::Rgb(255, 170, 60),
        Status::Courting => HEART,
        Status::GuardingNest => EGG,
        Status::Territorial | Status::FinNipping => Color::LightMagenta,
        Status::Grazing => WEED,
        Status::Climbing | Status::Perching => Color::LightCyan,
        Status::Hunting | Status::AmbushHunting => Color::LightRed,
        Status::Berried => BERRY,
        Status::Hiding => WEED,
        Status::Dashing => Color::Rgb(255, 210, 80),
        Status::Sick => Color::LightGreen,
        Status::Dead => Color::Gray,
    }
}

/// Width of the inspector card, in cells.
const INSPECTOR_WIDTH: u16 = 36;
/// Height of the inspector card, in cells. Fixed, so the card never grows
/// or shrinks as the creature's status changes.
const INSPECTOR_HEIGHT: u16 = 17;

/// Where the inspector card sits: pinned to the top-left of the tank.
pub fn inspector_rect(tank: Rect) -> Rect {
    Rect::new(
        tank.x,
        tank.y,
        INSPECTOR_WIDTH.min(tank.width),
        INSPECTOR_HEIGHT.min(tank.height),
    )
}

/// Greedy word wrap of `text` into rows of at most `width` characters.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    for word in text.split_whitespace() {
        let fits = row.chars().count() + 1 + word.chars().count() <= width;
        if !row.is_empty() && !fits {
            rows.push(std::mem::take(&mut row));
        }
        if !row.is_empty() {
            row.push(' ');
        }
        row.push_str(word);
    }
    if !row.is_empty() {
        rows.push(row);
    }
    rows
}

/// The inspector card, pinned to the top-left corner of the tank.
fn draw_inspector(frame: &mut Frame, tank: Rect, info: &CreatureInfo) {
    let label = |s: &'static str| Span::raw(format!(" {s:<7} ")).gray();
    let bar_color = |v: f32, good_high: bool| {
        let good = if good_high { v } else { 100.0 - v };
        match good {
            g if g >= 60.0 => Color::Green,
            g if g >= 30.0 => Color::Yellow,
            _ => Color::Red,
        }
    };
    let species = match info.generation {
        Some(g) => format!(" {} · gen {g}", info.species_name),
        None => format!(" {}", info.species_name),
    };
    let lines = vec![
        Line::from(species).italic(),
        Line::from(vec![
            label("Age"),
            Span::raw(format!(
                "{} ({})",
                format_age(info.age_secs),
                stage_label(info.life_stage)
            )),
        ]),
        Line::from(vec![
            label("Hunger"),
            Span::styled(
                meter(info.hunger, 8),
                Style::new().fg(bar_color(info.hunger, false)),
            ),
            Span::raw(format!(" {:>3.0}%", info.hunger)),
        ]),
        Line::from(vec![
            label("Health"),
            Span::styled(
                meter(info.health, 8),
                Style::new().fg(bar_color(info.health, true)),
            ),
            Span::raw(format!(" {:>3.0}%", info.health)),
        ]),
        Line::from(vec![
            label("Stress"),
            Span::styled(
                meter(info.stress, 8),
                Style::new().fg(bar_color(info.stress, false)),
            ),
            Span::raw(format!(" {:>3.0}%", info.stress)),
        ]),
    ];
    let mut lines = lines;
    if let Some(variety) = info.nutrition_variety {
        lines.push(Line::from(vec![
            label("Diet"),
            Span::styled(meter(variety, 8), Style::new().fg(bar_color(variety, true))),
            Span::raw(format!(" {variety:>3.0}%")),
        ]));
    }
    lines.extend([
        Line::from(vec![
            label("Color"),
            Span::raw(variant_label(info.color_variant)),
        ]),
        Line::from(vec![
            label("Status"),
            Span::styled(
                info.status.label(),
                Style::new().fg(status_color(info.status)).bold(),
            ),
        ]),
    ]);
    if let Some(note) = &info.note {
        lines.push(Line::from(vec![
            label("Note"),
            Span::styled(note.clone(), Style::new().fg(Color::LightYellow)),
        ]));
    }
    let area = inspector_rect(tank);
    if area.width < 4 || area.height < 3 {
        return;
    }
    // What the behaviour means for the tank, wrapped to whatever rows the
    // fixed-size card has left.
    let room = usize::from(area.height - 2).saturating_sub(lines.len());
    let tip_width = usize::from(area.width.saturating_sub(4)).max(8);
    let tip = wrap_words(info.status.tooltip(), tip_width);
    let cut = tip.len() > room;
    for (i, row) in tip.into_iter().take(room).enumerate() {
        let row = if cut && i + 1 == room {
            format!("{row}…")
        } else {
            row
        };
        lines.push(Line::from(Span::styled(
            format!(" {row}"),
            Style::new().fg(Color::Gray).italic(),
        )));
    }

    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Plain)
                .border_style(Style::new().fg(MARKER).add_modifier(Modifier::BOLD))
                .title(Line::from(format!(" {} ", info.name)).bold())
                .title_bottom(Line::from(" Tab next · Esc close ").white().right_aligned()),
        ),
        area,
    );
}

fn dim_color(color: Color, factor: f32) -> Color {
    let f = factor.clamp(0.0, 1.0);
    match color {
        Color::Rgb(r, g, b) => Color::Rgb(
            (f32::from(r) * f).round() as u8,
            (f32::from(g) * f).round() as u8,
            (f32::from(b) * f).round() as u8,
        ),
        other => other,
    }
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let [area] = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .areas(area);
    let [area] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);
    area
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn render(
        width: u16,
        height: u16,
        world: &World,
        modal: Option<Modal>,
    ) -> Terminal<TestBackend> {
        let ui = UiState {
            modal,
            ..Default::default()
        };
        render_ui(width, height, world, &ui)
    }

    fn render_ui(width: u16, height: u16, world: &World, ui: &UiState) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw(f, world, &mut ui.clone())).unwrap();
        terminal
    }

    fn away_ui(report: OfflineReport) -> UiState {
        UiState {
            modal: Some(Modal::Away),
            away: Some(report),
            ..Default::default()
        }
    }

    #[test]
    fn away_summary_lists_what_happened() {
        let size = tank_size(Size::new(100, 40));
        let mut world = World::with_seed(size.width, size.height, 5);
        let mut report = world.catch_up(std::time::Duration::from_secs(30 * 3600));
        report.births = vec![("Mystery Snail".into(), 5)];
        report.deaths = (1..=6)
            .map(|i| format!("Fish {i} the guppy (old age)"))
            .collect();
        report.fins_nipped = 3;
        report.plants_overgrown = 2;
        report.plant_growth_before = 10.0;
        report.plant_growth_after = 13.5;
        report.ph_before = 7.0;
        world.ph = 6.6;
        world.ammonia = 0.4;
        world.nitrate = 18.0;
        let terminal = render_ui(100, 40, &world, &away_ui(report));
        let text = screen_text(&terminal);
        for expected in [
            "While you were away",
            "Away for 1d 6h",
            "caught up on the last 1d 0h",
            "5 \u{d7} mystery snail",
            "Fish 1 the guppy (old age)",
            "+2 more",
            "Plants",
            "+35% growth",
            "2 overgrown",
            "Algae",
            "Water",
            "pH 7.0 \u{2192} 6.6",
            "NH3",
            "\u{2192} 0.4",
            "NO3",
            "\u{2192} 18",
            "3 fin nips",
            "TP",
            "Enter / Esc to continue",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
    }

    #[test]
    fn away_summary_survives_tiny_terminals() {
        for (w, h) in [(0, 0), (1, 1), (2, 2), (10, 5), (30, 8), (200, 3)] {
            let size = tank_size(Size::new(w, h));
            let mut world = World::with_seed(size.width, size.height, 12);
            let report = world.catch_up(std::time::Duration::from_secs(3600));
            render_ui(w, h, &world, &away_ui(report));
        }
    }

    #[test]
    fn renders_at_degenerate_sizes() {
        for (w, h) in [(0, 0), (1, 1), (2, 2), (3, 1), (1, 40), (200, 2), (10, 5)] {
            let size = tank_size(Size::new(w, h));
            let world = World::with_seed(size.width, size.height, 11);
            render(w, h, &world, Some(Modal::Help));
            render(w, h, &world, Some(Modal::Shop));
        }
    }

    #[test]
    fn shop_lists_species_and_tank_points() {
        let size = tank_size(Size::new(100, 40));
        let world = World::with_seed(size.width, size.height, 4);
        let terminal = render(100, 40, &world, Some(Modal::Shop));
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Tank Points"));
        assert!(text.contains("Mystery Snail") || text.contains("Cherry Shrimp"));
        assert!(text.contains("cutting"));
    }

    #[test]
    fn overgrown_tank_dims_water_and_shows_hud_indicator() {
        let size = tank_size(Size::new(100, 40));
        let mut world = World::with_seed(size.width, size.height, 9);
        world.plants.clear();
        let healthy = render(100, 40, &world, None);
        let healthy_bg = healthy.backend().buffer().cell((2, 2)).unwrap().bg;

        let tall = f32::from(world.water_rows().saturating_sub(1));
        for x in [10, 20, 30, 40] {
            world.plant_at("vallisneria", x, Some(tall));
        }
        assert!(world.is_overgrown());
        let overgrown = render(100, 40, &world, None);
        let overgrown_bg = overgrown.backend().buffer().cell((2, 2)).unwrap().bg;
        assert_ne!(healthy_bg, overgrown_bg, "overgrowth should dim tank water");
        assert!(screen_text(&overgrown).contains("Overgrown"));
    }

    fn screen_text(terminal: &Terminal<TestBackend>) -> String {
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    /// Screen cells styled `DarkGray` or `DIM`, which read poorly against the
    /// dark tank. Overlays clear their rectangle before drawing, so any cell
    /// an overlay *adds* to this set is text the overlay itself dimmed.
    fn problem_cells(terminal: &Terminal<TestBackend>) -> std::collections::HashSet<(u16, u16)> {
        let buf = terminal.backend().buffer();
        let mut cells = std::collections::HashSet::new();
        for y in buf.area.y..buf.area.y + buf.area.height {
            for x in buf.area.x..buf.area.x + buf.area.width {
                let cell = buf.cell((x, y)).unwrap();
                if cell.fg == Color::DarkGray || cell.modifier.contains(Modifier::DIM) {
                    cells.insert((x, y));
                }
            }
        }
        cells
    }

    #[test]
    fn inspector_card_shows_the_selected_creature() {
        let size = tank_size(Size::new(100, 40));
        let world = World::with_seed(size.width, size.height, 8);
        let mut terminal = Terminal::new(TestBackend::new(100, 40)).unwrap();
        for who in world.living_creatures() {
            let info = world.inspect(who).unwrap();
            let ui = UiState {
                selected: Some(who),
                ..Default::default()
            };
            terminal.draw(|f| draw(f, &world, &mut ui.clone())).unwrap();
            let text = screen_text(&terminal);
            assert!(text.contains(&info.name), "name {} missing", info.name);
            assert!(text.contains(&info.species_name));
            for field in ["Age", "Hunger", "Health", "Color", "Status"] {
                assert!(text.contains(field), "{field} missing");
            }
            assert!(text.contains(info.status.label()));
            // The pinned card may sit over a creature in the top-left corner;
            // anywhere else the marker must show.
            let tank = tank_rect(Size::new(100, 40));
            let card = inspector_rect(tank);
            let (cx, cy) = (
                tank.x + info.x.round() as u16,
                tank.y + info.y.round() as u16,
            );
            let under_card = cx <= card.right() + 1 && cy <= card.bottom() + 1;
            assert!(
                under_card || text.contains('▼') || text.contains('▲'),
                "no marker"
            );
        }
    }

    #[test]
    fn inspector_survives_tiny_terminals_and_vanished_creatures() {
        for (w, h) in [(0, 0), (1, 1), (5, 4), (12, 6), (30, 8)] {
            let size = tank_size(Size::new(w, h));
            let world = World::with_seed(size.width, size.height, 3);
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            for selected in [
                world.cycle_creature(None, true),
                Some(CreatureRef::Fish(9_999)),
            ] {
                let ui = UiState {
                    selected,
                    ..Default::default()
                };
                terminal.draw(|f| draw(f, &world, &mut ui.clone())).unwrap();
            }
        }
    }

    #[test]
    fn courting_hearts_render() {
        let size = tank_size(Size::new(80, 30));
        let mut world = World::with_seed(size.width, size.height, 2);
        world.hearts.push(crate::sim::breeding::Heart {
            x: 10.0,
            y: 5.0,
            age_secs: 0.0,
        });
        let terminal = render(80, 30, &world, None);
        assert!(screen_text(&terminal).contains("<3"));
    }

    #[test]
    fn format_age_picks_sensible_units() {
        assert_eq!(format_age(90), "1m 30s");
        assert_eq!(format_age(7_260), "2h 1m");
        assert_eq!(format_age(200_000), "2d 7h");
    }

    #[test]
    fn stale_world_size_does_not_panic() {
        // World still thinks the tank is large; terminal just shrank.
        let world = World::with_seed(300, 100, 2);
        render(20, 8, &world, None);
    }

    #[test]
    fn tank_takes_80_percent_and_hud_shows_stats() {
        let mut world = World::with_seed(1, 1, 4);
        let size = tank_size(Size::new(80, 30));
        assert_eq!(size, Size::new(78, 22)); // 24 rows minus borders
        world.resize(size.width, size.height);
        let terminal = render(80, 30, &world, None);
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Tick 0"));
        assert!(text.contains("25.0 °C"));
        assert!(text.contains("Water 100%"));
        assert!(text.contains("pH 7.0"));
        assert!(text.contains("NH3 0.0"));
        assert!(text.contains("NO3 5"));
        assert!(text.contains("Fish "));
        assert!(text.contains("TP 0"));
        assert!(text.contains('(') || text.contains(')'));
    }

    #[test]
    fn hud_uses_high_contrast_colors_without_dark_gray_or_dim() {
        let size = tank_size(Size::new(120, 30));
        let world = World::with_seed(size.width, size.height, 4);
        let terminal = render(120, 30, &world, None);
        let area = Rect::new(0, 0, 120, 30);
        let [_, hud_area] = layout(area);
        let buf = terminal.backend().buffer();

        for y in hud_area.y..hud_area.y + hud_area.height {
            for x in hud_area.x..hud_area.x + hud_area.width {
                let cell = buf.cell((x, y)).unwrap();
                assert_ne!(
                    cell.fg,
                    Color::DarkGray,
                    "HUD cell ({x},{y}) {:?} must not use Color::DarkGray",
                    cell.symbol()
                );
                assert!(
                    !cell.modifier.contains(Modifier::DIM),
                    "HUD cell ({x},{y}) {:?} must not use Modifier::DIM",
                    cell.symbol()
                );
            }
        }

        let text = screen_text(&terminal);
        for needle in [
            "Tick", "Temp", "Water", "pH", "NH3", "NO3", "Fish", "TP", "feed", "water", "meds",
            "net", "shop", "help", "quit",
        ] {
            assert!(text.contains(needle), "HUD missing {needle:?}");
        }
    }

    #[test]
    fn modal_overlays_avoid_dark_gray_and_dim() {
        use std::collections::HashSet;
        let size = tank_size(Size::new(120, 40));
        let mut world = World::with_seed(size.width, size.height, 7);
        let report = world.catch_up(std::time::Duration::from_secs(30 * 3600));

        let baseline = problem_cells(&render_ui(120, 40, &world, &UiState::default()));

        for (name, ui) in [
            (
                "help",
                UiState {
                    modal: Some(Modal::Help),
                    ..Default::default()
                },
            ),
            (
                "shop",
                UiState {
                    modal: Some(Modal::Shop),
                    ..Default::default()
                },
            ),
            (
                "feed",
                UiState {
                    modal: Some(Modal::Feed),
                    ..Default::default()
                },
            ),
            ("away", away_ui(report)),
            (
                "builder aquascape",
                UiState {
                    modal: Some(Modal::Builder),
                    ..Default::default()
                },
            ),
            (
                "builder parameters",
                UiState {
                    modal: Some(Modal::Builder),
                    builder: builder_on(builder::BuilderTab::Parameters),
                    ..Default::default()
                },
            ),
            (
                "builder content",
                UiState {
                    modal: Some(Modal::Builder),
                    builder: builder_on(builder::BuilderTab::Content),
                    ..Default::default()
                },
            ),
            ("radio stopped", radio_ui(AudioStatus::default())),
            ("radio live", radio_ui(live_status("somafm_groovesalad"))),
            (
                "radio no device",
                radio_ui(AudioStatus {
                    device: crate::audio::DeviceState::Unavailable("no audio output device".into()),
                    ..Default::default()
                }),
            ),
        ] {
            let after = problem_cells(&render_ui(120, 40, &world, &ui));
            let leaked: HashSet<_> = after.difference(&baseline).copied().collect();
            assert!(
                leaked.is_empty(),
                "{name} modal introduces DarkGray/DIM at {leaked:?}"
            );
        }

        // The inspector card is a popup overlay too.
        let who = world.living_creatures().into_iter().next().unwrap();
        let ui = UiState {
            selected: Some(who),
            ..Default::default()
        };
        let after = problem_cells(&render_ui(120, 40, &world, &ui));
        let leaked: HashSet<_> = after.difference(&baseline).copied().collect();
        assert!(
            leaked.is_empty(),
            "inspector popup introduces DarkGray/DIM at {leaked:?}"
        );
    }

    fn live_status(station_id: &str) -> AudioStatus {
        let catalog = crate::audio::RadioCatalog::builtin();
        let station = catalog.get(station_id).unwrap();
        AudioStatus {
            device: crate::audio::DeviceState::Ready,
            radio: crate::audio::RadioState::Live,
            station_id: Some(station.id.clone()),
            station_name: Some(station.name.clone()),
            level: 0.6,
        }
    }

    fn radio_ui(audio: AudioStatus) -> UiState {
        UiState {
            modal: Some(Modal::Radio),
            audio,
            ..Default::default()
        }
    }

    #[test]
    fn radio_tuner_shows_bands_dial_station_and_status() {
        let size = tank_size(Size::new(100, 40));
        let world = World::with_seed(size.width, size.height, 3);
        let text = screen_text(&render_ui(
            100,
            40,
            &world,
            &radio_ui(live_status("somafm_groovesalad")),
        ));
        for expected in [
            "termquarium radio",
            "[ LOFI ]",
            "AMBIENT",
            "CLASSICAL",
            "SYNTH",
            "▲",
            "88.1 FM",
            "SomaFM Groove Salad",
            "Lofi & Chill · 1 of 5",
            "LIVE",
            "VOL [",
            "BUBBLES ON",
            "Esc close (keeps playing)",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }

        // Tuned elsewhere while a station plays: the dial says what's on.
        let mut ui = radio_ui(live_status("somafm_groovesalad"));
        ui.radio.step(2);
        let text = screen_text(&render_ui(100, 40, &world, &ui));
        assert!(text.contains("SomaFM Fluid"), "{text}");
        assert!(text.contains("♪ SomaFM Groove Salad"), "{text}");

        let mut ui = radio_ui(AudioStatus {
            radio: crate::audio::RadioState::Error("Station replied HTTP 404".into()),
            station_id: Some("somafm_groovesalad".into()),
            station_name: Some("SomaFM Groove Salad".into()),
            ..Default::default()
        });
        ui.radio.index = 0;
        let text = screen_text(&render_ui(100, 40, &world, &ui));
        assert!(text.contains("Station replied HTTP 404"), "{text}");

        let text = screen_text(&render_ui(
            100,
            40,
            &world,
            &radio_ui(AudioStatus::default()),
        ));
        assert!(text.contains("STOPPED"));
    }

    #[test]
    fn radio_tuner_survives_tiny_terminals() {
        for (w, h) in [(0, 0), (1, 1), (5, 4), (20, 6), (40, 10), (200, 3)] {
            let size = tank_size(Size::new(w, h));
            let world = World::with_seed(size.width, size.height, 4);
            render_ui(w, h, &world, &radio_ui(live_status("nightride_fm")));
        }
    }

    #[test]
    fn hud_shows_the_playing_station() {
        let size = tank_size(Size::new(160, 30));
        let mut world = World::with_seed(size.width, size.height, 5);
        let ui = UiState {
            audio: live_status("somafm_dronezone"),
            ..Default::default()
        };
        assert!(screen_text(&render_ui(160, 30, &world, &ui)).contains("♪ SomaFM Drone Zone"));
        world.config.audio_enabled = false;
        assert!(screen_text(&render_ui(160, 30, &world, &ui)).contains("(muted)"));
        let quiet = screen_text(&render_ui(160, 30, &world, &UiState::default()));
        assert!(!quiet.contains('♪'));
    }

    fn docked_world(width: u16, height: u16) -> World {
        let size = tank_size(Size::new(width, height));
        let mut world = World::with_seed(size.width, size.height, 5);
        world.config.tuner_docked = true;
        world
    }

    fn rows(terminal: &Terminal<TestBackend>) -> Vec<String> {
        let buf = terminal.backend().buffer();
        (0..buf.area.height)
            .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    fn playing_ui(station: &str) -> UiState {
        UiState {
            audio: live_status(station),
            ..Default::default()
        }
    }

    #[test]
    fn docked_tuner_shows_on_the_right_and_only_when_docked() {
        let mut world = docked_world(120, 32);
        let ui = playing_ui("somafm_groovesalad");
        let lines = rows(&render_ui(120, 32, &world, &ui));
        let text = lines.join("\n");
        for expected in ["┃ [LOFI] 88.1 FM ● LIVE", "VOL ████░ 70%  n next", "quit"] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
        let line = lines.iter().find(|l| l.contains('┃')).unwrap();
        assert!(line.chars().position(|c| c == '┃').unwrap() > 60);

        world.config.audio_enabled = false;
        assert!(
            rows(&render_ui(120, 32, &world, &ui))
                .join("")
                .contains("MUTED")
        );
        let off = rows(&render_ui(120, 32, &world, &UiState::default())).join("");
        assert!(off.contains("■ OFF"), "{off}");
        world.config.tuner_docked = false;
        assert!(
            !rows(&render_ui(120, 32, &world, &ui))
                .join("")
                .contains('┃')
        );
    }

    #[test]
    fn docked_tuner_fits_every_station() {
        let mut world = docked_world(120, 32);
        let mut ui = UiState::default();
        for _ in 0..ui.radio.catalog.band(ui.radio.band).len() * 8 {
            let id = ui.radio.cycle_station(true).unwrap().id.clone();
            let freq = ui.radio.selected().unwrap().frequency_label.clone();
            for volume in [0.7, 1.0] {
                world.config.radio_volume = volume;
                // Stopped shows the dial; live shows the playing station.
                for (audio, state) in [
                    (AudioStatus::default(), "■ OFF"),
                    (live_status(&id), "● LIVE"),
                ] {
                    ui.audio = audio;
                    let text = rows(&render_ui(120, 32, &world, &ui)).join("\n");
                    assert!(text.contains(state), "{id}:\n{text}");
                    assert!(text.contains("n next"), "{id}:\n{text}");
                    if let Some(freq) = &freq {
                        assert!(text.contains(freq.as_str()), "{id}:\n{text}");
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_terminals_get_a_badge_on_the_border() {
        let world = docked_world(80, 24);
        let ui = playing_ui("somafm_groovesalad");
        let lines = rows(&render_ui(80, 24, &world, &ui));
        assert!(!lines.join("").contains('┃'));
        assert!(lines.last().unwrap().contains("♪ LOFI ● LIVE 70%"));
    }

    #[test]
    fn docking_never_hides_hud_text_at_any_size() {
        let mut ui = playing_ui("nightride_fm");
        for width in (0..=260).step_by(3) {
            for height in [0, 1, 5, 10, 12, 15, 20, 24, 28, 30, 40, 60] {
                let mut world = docked_world(width, height);
                world.notify("A fairly long notice that must stay readable beside the tuner");
                let docked = rows(&render_ui(width, height, &world, &ui));
                world.config.tuner_docked = false;
                let plain = rows(&render_ui(width, height, &world, &ui));
                let text = docked.join("\n");
                // Every hint and the notice survive if they showed before.
                for word in [
                    "feed",
                    "foods",
                    "heat",
                    "trim",
                    "meds",
                    "net",
                    "shop",
                    "build",
                    "radio",
                    "inspect",
                    "help",
                    "quit",
                    "beside the tuner",
                ] {
                    if plain.join("\n").contains(word) {
                        assert!(
                            text.contains(word),
                            "{width}x{height} lost {word:?}:\n{text}"
                        );
                    }
                }
            }
        }
        // And with the full tuner open over it.
        ui.modal = Some(Modal::Radio);
        render_ui(100, 30, &docked_world(100, 30), &ui);
    }

    fn builder_on(tab: builder::BuilderTab) -> BuilderState {
        let mut state = BuilderState::default();
        state.tab = tab;
        state
    }

    #[test]
    fn inspector_card_is_pinned_top_left_wherever_the_creature_swims() {
        let size = tank_size(Size::new(110, 40));
        let mut world = World::with_seed(size.width, size.height, 40);
        let tank = tank_rect(Size::new(110, 40));
        let card = inspector_rect(tank);
        assert_eq!((card.x, card.y), (tank.x, tank.y));
        let id = world.fish[0].id;
        for (x, y) in [(2.0, 2.0), (100.0, 2.0), (100.0, 20.0), (50.0, 12.0)] {
            world.fish[0].x = x;
            world.fish[0].y = y;
            world.fish[0].activity = crate::sim::entities::Activity::Idle;
            let ui = UiState {
                selected: Some(CreatureRef::Fish(id)),
                ..Default::default()
            };
            let terminal = render_ui(110, 40, &world, &ui);
            let buf = terminal.backend().buffer();
            let corner = |cx, cy| buf.cell((cx, cy)).unwrap().symbol().to_string();
            assert_eq!(
                corner(card.x, card.y),
                "┌",
                "card moved for fish at {x},{y}"
            );
            assert_eq!(corner(card.right() - 1, card.bottom() - 1), "┘");
        }
    }

    #[test]
    fn sculpted_ground_is_drawn_and_the_sculpt_bar_shows() {
        let size = tank_size(Size::new(120, 40));
        let mut world = World::with_seed(size.width, size.height, 43);
        let flat = screen_text(&render_ui(120, 40, &world, &UiState::default()));
        for _ in 0..6 {
            world.sculpt(60, crate::sim::terrain::Sculpt::Raise, 4);
        }
        let ui = UiState {
            modal: Some(Modal::Sculpt),
            sculpt: SculptState {
                x: 60,
                ..Default::default()
            },
            ..Default::default()
        };
        let terminal = render_ui(120, 40, &world, &ui);
        let text = screen_text(&terminal);
        assert!(text.contains("SCULPT") && text.contains("Smooth"));
        assert!(text.contains('▼'), "brush marker");
        assert_ne!(
            flat,
            screen_text(&render_ui(120, 40, &world, &UiState::default()))
        );

        // The mound shows gravel glyphs above the flat floor.
        let tank = tank_rect(Size::new(120, 40));
        let buf = terminal.backend().buffer();
        let above = tank.y + world.floor_row(60) + 1;
        let glyph = buf[(tank.x + 60, above)].symbol().to_string();
        assert!(
            glyph == world.substrate_glyph(60, 1).to_string()
                || glyph == world.substrate_glyph(60, 0).to_string(),
            "expected gravel at the mound's top, found {glyph:?}"
        );

        for (w, h) in [(0, 0), (1, 1), (10, 5), (30, 8), (200, 6)] {
            let size = tank_size(Size::new(w, h));
            let world = World::with_seed(size.width, size.height, 44);
            render_ui(w, h, &world, &ui);
        }
    }

    #[test]
    fn builder_tabs_render_their_contents() {
        let size = tank_size(Size::new(120, 40));
        let world = World::with_seed(size.width, size.height, 41);
        let mut ui = UiState {
            modal: Some(Modal::Builder),
            ..Default::default()
        };
        let text = screen_text(&render_ui(120, 40, &world, &ui));
        for needle in [
            "Builder",
            "Aquascape & Spawn",
            "Free build",
            "In the tank",
            "Sculpt substrate",
            "Place hardscape",
        ] {
            assert!(text.contains(needle), "aquascape tab missing {needle:?}");
        }
        // The long list of hardscape pushes the rest below the fold.
        let headings: String = builder::builder_rows(&world, builder::BuilderTab::Aquascape)
            .iter()
            .map(|r| r.line.to_string())
            .collect();
        for needle in ["Plant ──", "Spawn fish", "Spawn invertebrates"] {
            assert!(
                headings.contains(needle),
                "aquascape tab missing {needle:?}"
            );
        }
        ui.builder = builder_on(builder::BuilderTab::Parameters);
        let text = screen_text(&render_ui(120, 40, &world, &ui));
        for needle in [
            "Simulation speed",
            "Target temperature",
            "Lighting",
            "Auto",
            "Predation",
            "Offline catch-up",
        ] {
            assert!(text.contains(needle), "parameters tab missing {needle:?}");
        }
        ui.builder = builder_on(builder::BuilderTab::Content);
        let text = screen_text(&render_ui(120, 40, &world, &ui));
        for needle in ["Warnings (", "Species (", "built-in", "r reload"] {
            assert!(text.contains(needle), "content tab missing {needle:?}");
        }
        // Further sections are a scroll away.
        let headings: String = builder::builder_rows(&world, builder::BuilderTab::Content)
            .iter()
            .map(|r| r.line.to_string())
            .collect();
        for needle in ["Plants (", "Decor ("] {
            assert!(headings.contains(needle), "content tab missing {needle:?}");
        }
        for (w, h) in [(0, 0), (1, 1), (10, 5), (30, 8), (200, 6)] {
            let size = tank_size(Size::new(w, h));
            let world = World::with_seed(size.width, size.height, 42);
            for tab in builder::BuilderTab::ALL {
                ui.builder = builder_on(tab);
                render_ui(w, h, &world, &ui);
            }
        }
    }

    #[test]
    fn builder_marks_the_highlighted_hardscape() {
        let size = tank_size(Size::new(120, 40));
        let mut world = World::with_seed(size.width, size.height, 43);
        world.decorations.clear();
        let id = world.place_decoration("rock", 10).unwrap();
        let mut ui = UiState {
            modal: Some(Modal::Builder),
            ..Default::default()
        };
        let rows = builder::builder_rows(&world, builder::BuilderTab::Aquascape);
        ui.builder.select_action(&rows, &BuilderAction::Placed(id));
        let text = screen_text(&render_ui(120, 40, &world, &ui));
        assert!(text.contains('▼'), "no marker over the highlighted rock");
    }

    #[test]
    fn aerators_send_up_streams_of_growing_bubbles() {
        let size = tank_size(Size::new(100, 40));
        let mut world = World::with_seed(size.width, size.height, 44);
        world.decorations.clear();
        world.plants.clear();
        world.fish.clear();
        world.invertebrates.clear();
        world.place_decoration("air_stone", 20).unwrap();
        let tank = tank_rect(Size::new(100, 40));
        let mut seen = std::collections::HashSet::new();
        for tick in 0..6 {
            world.tick = tick;
            let terminal = render(100, 40, &world, None);
            let buf = terminal.backend().buffer();
            for y in 0..world.water_rows() {
                for x in 18..23 {
                    let cell = buf.cell((tank.x + x, tank.y + y)).unwrap();
                    if cell.fg == BUBBLE {
                        seen.insert((cell.symbol().to_string(), y < world.water_rows() / 3));
                    }
                }
            }
        }
        assert!(
            seen.contains(&("O".to_string(), true)),
            "big bubbles near the top: {seen:?}"
        );
        assert!(
            seen.contains(&(".".to_string(), false)),
            "specks near the stone: {seen:?}"
        );
        assert!(
            seen.iter().any(|(g, _)| g == "o"),
            "mid-size bubbles: {seen:?}"
        );
    }

    #[test]
    fn water_tint_follows_the_lights_and_the_override() {
        use crate::sim::config::LightingMode;
        let size = tank_size(Size::new(100, 40));
        let mut world = World::with_seed(size.width, size.height, 45);
        world.plants.clear();
        let bg = |world: &World| {
            render(100, 40, world, None)
                .backend()
                .buffer()
                .cell((3, 3))
                .unwrap()
                .bg
        };
        let mut tints = Vec::new();
        for mode in [LightingMode::Day, LightingMode::Dusk, LightingMode::Night] {
            world.config.lighting_mode = mode;
            tints.push(bg(&world));
        }
        assert_ne!(tints[0], tints[1]);
        assert_ne!(tints[1], tints[2]);
        let Color::Rgb(r, g, b) = tints[2] else {
            panic!()
        };
        let Color::Rgb(dr, dg, db) = tints[0] else {
            panic!()
        };
        assert!(
            u16::from(r) + u16::from(g) + u16::from(b)
                < u16::from(dr) + u16::from(dg) + u16::from(db)
        );

        // Auto follows the clock: midnight looks like the pinned night.
        world.config.lighting_mode = LightingMode::Auto;
        world.clock_secs = 0.0;
        assert_eq!(bg(&world), tints[2]);
        world.clock_secs = 12.0 * 3600.0;
        assert_eq!(bg(&world), tints[0]);

        world.config.lighting_mode = LightingMode::Night;
        let text = screen_text(&render(160, 30, &world, None));
        assert!(
            text.contains("Night"),
            "HUD should say the lights are pinned"
        );
        assert!(text.contains("build"), "HUD should list the builder key");
    }

    #[test]
    fn inspector_explains_the_behaviour_and_what_it_means() {
        let size = tank_size(Size::new(110, 40));
        let mut world = World::with_seed(size.width, size.height, 35);
        let cory = world
            .fish
            .iter()
            .position(|f| f.species_id == "corydoras_catfish")
            .unwrap();
        world.fish[cory].activity = crate::sim::entities::Activity::GlassSurfing {
            left: 10.0,
            right_wall: true,
        };
        let ui = UiState {
            selected: Some(CreatureRef::Fish(world.fish[cory].id)),
            ..Default::default()
        };
        let text = screen_text(&render_ui(110, 40, &world, &ui));
        assert!(text.contains("Glass Surfing"), "status label missing");
        assert!(
            text.contains("Frantically swimming"),
            "the card should explain the behaviour:\n{text}"
        );
    }

    #[test]
    fn tooltips_wrap_to_the_card() {
        let rows = wrap_words("one two three four five six seven", 10);
        assert_eq!(rows, ["one two", "three four", "five six", "seven"]);
        assert!(rows.iter().all(|r| r.chars().count() <= 10));
        assert!(wrap_words("", 10).is_empty());
        // A word longer than the width gets its own row rather than vanishing.
        assert_eq!(
            wrap_words("a extraordinarily b", 5),
            ["a", "extraordinarily", "b"]
        );
    }

    #[test]
    fn nest_eggs_render_on_their_leaf() {
        let size = tank_size(Size::new(100, 40));
        let mut world = World::with_seed(size.width, size.height, 36);
        let (a, b) = (world.fish[3].id, world.fish[4].id);
        world.nests.push(crate::sim::nesting::FishNest {
            species_id: "angelfish".into(),
            x: 30.0,
            y: 10.0,
            parents: [a, b],
            eggs: 3,
            incubate_secs: 0.0,
            guard_left: None,
            first_clutch: true,
            variants: [ColorVariant::Standard; 2],
            generation: 2,
        });
        let terminal = render_ui(100, 40, &world, &UiState::default());
        let buf = terminal.backend().buffer();
        let tank = tank_rect(Size::new(100, 40));
        let eggs = (29..32)
            .filter(|&x| buf.cell((tank.x + x, tank.y + 10)).unwrap().symbol() == "°")
            .count();
        assert!(eggs >= 2, "expected eggs drawn on the leaf, saw {eggs}");
    }

    #[test]
    fn status_colors_stay_readable() {
        use Status::*;
        for status in [
            Wandering,
            Schooling,
            Shoaling,
            Foraging,
            Sifting,
            Resting,
            AirGulp,
            GlassSurfing,
            Hiding,
            Sparring,
            Lethargic,
            Courting,
            GuardingNest,
            Territorial,
            Hunting,
            AmbushHunting,
            Berried,
            Sick,
            Dead,
        ] {
            assert_ne!(
                status_color(status),
                Color::DarkGray,
                "{status:?} is too dim for a dark tank"
            );
        }
    }

    #[test]
    fn shop_lists_hardscape_and_plant_varieties_and_tank_renders_decor() {
        let size = tank_size(Size::new(100, 40));
        let mut world = World::with_seed(size.width, size.height, 14);
        world.decorations.clear();
        world.place_decoration("driftwood", 30).unwrap();
        world.place_decoration("rock_cave", 60).unwrap();

        let tank_term = render(100, 40, &world, None);
        let tank_text = screen_text(&tank_term);
        assert!(tank_text.contains('Y'), "driftwood branch should render");
        assert!(tank_text.contains('|'), "rock cave should render");

        let shop_items = world.shop_items();
        assert!(
            shop_items
                .iter()
                .any(|i| i.category == ShopCategory::Hardscape)
        );
        for id in [
            "rock",
            "flat_slate",
            "driftwood",
            "rock_cave",
            "vallisneria",
            "amazon_sword",
            "java_moss",
            "hornwort",
        ] {
            assert!(
                shop_items.iter().any(|i| i.species_id == id),
                "shop missing {id}"
            );
        }
    }

    #[test]
    fn renders_swimming_starter_fish_over_time() {
        let size = tank_size(Size::new(80, 30));
        let mut world = World::with_seed(size.width, size.height, 21);
        for _ in 0..50 {
            world.step();
            let terminal = render(80, 30, &world, None);
            let text: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|c| c.symbol())
                .collect();
            assert!(text.contains('o') || text.contains('>') || text.contains('<'));
        }
    }

    #[test]
    fn feed_selector_lists_every_food_and_marks_the_choice() {
        let size = tank_size(Size::new(100, 40));
        let mut world = World::with_seed(size.width, size.height, 30);
        world.active_food = FoodKind::Bloodworms;
        let ui = UiState {
            modal: Some(Modal::Feed),
            ..Default::default()
        };
        let text = screen_text(&render_ui(100, 40, &world, &ui));
        for kind in FoodKind::ALL {
            assert!(
                text.contains(kind.name()),
                "selector missing {}",
                kind.name()
            );
        }
        assert!(text.contains("▶ 3"), "the chosen food should be marked");
        // Even a cramped terminal draws it without panicking.
        render_ui(20, 6, &world, &ui);
    }

    #[test]
    fn hud_shows_the_selected_food_and_where_the_heater_is_headed() {
        let size = tank_size(Size::new(160, 30));
        let mut world = World::with_seed(size.width, size.height, 31);
        world.active_food = FoodKind::Wafers;
        let ui = UiState::default();
        let text = screen_text(&render_ui(160, 30, &world, &ui));
        assert!(text.contains("feed Wafers"), "HUD should name the food");
        assert!(!text.contains("→"), "no heater arrow at the setpoint");

        world.adjust_heater(4);
        let text = screen_text(&render_ui(160, 30, &world, &ui));
        assert!(text.contains("→ 27.0"), "HUD should show the heater target");
    }

    #[test]
    fn inspector_shows_stress_diet_and_what_is_wrong() {
        let size = tank_size(Size::new(100, 40));
        let mut world = World::with_seed(size.width, size.height, 32);
        world.temperature_c = 21.0;
        let neon = world
            .fish
            .iter()
            .find(|f| f.species_id == "neon_tetra")
            .unwrap()
            .id;
        let ui = UiState {
            selected: Some(CreatureRef::Fish(neon)),
            ..Default::default()
        };
        let text = screen_text(&render_ui(100, 40, &world, &ui));
        assert!(text.contains("Stress"));
        assert!(text.contains("Diet"));
        assert!(
            text.contains("too cold"),
            "the card should say what's wrong"
        );
    }

    #[test]
    fn diet_and_condition_show_in_a_fish_colours() {
        use crate::content::{ColorSpec, NamedColor};
        use crate::ui::sprites::fish_color;
        let world = World::with_seed(80, 24, 33);
        let spec = ColorSpec::Named(NamedColor::LightCyan);
        let mut fish = world.fish[0].clone();
        let normal = fish_color(spec, &fish);
        assert_eq!(normal, Color::LightCyan, "a healthy fish keeps its palette");

        fish.nutrition_variety = 5.0;
        let Color::Rgb(r, g, b) = fish_color(spec, &fish) else {
            panic!("a faded fish should be tinted");
        };
        let spread = r.max(g).max(b) - r.min(g).min(b);
        assert!(
            spread < 30,
            "a starved fish should look washed out: {r},{g},{b}"
        );

        fish.nutrition_variety = 100.0;
        fish.diet.conditioning = 100.0;
        let Color::Rgb(r, g, b) = fish_color(spec, &fish) else {
            panic!("a conditioned fish should be tinted");
        };
        let vivid = r.max(g).max(b) - r.min(g).min(b);
        assert!(vivid > 130, "a conditioned fish should glow: {r},{g},{b}");
    }

    #[test]
    fn algae_tints_its_host_without_reshaping_it() {
        let mut world = World::with_seed(80, 24, 3);
        world.fish.clear();
        world.invertebrates.clear();
        world.plants.clear();
        world.decorations.clear();
        world.algae.clear();
        world.place_decoration("flat_slate", 30).unwrap();
        let clean = render_ui(100, 30, &world, &UiState::default());
        let structures = world.structures();
        for _ in 0..8 {
            world.add_structure_algae(&structures);
        }
        let filmed = |t: &Terminal<TestBackend>| {
            let cells = t.backend().buffer().content();
            cells.iter().filter(|c| c.fg == FILM).count()
        };
        let light = render_ui(100, 30, &world, &UiState::default());
        assert_eq!(filmed(&light), 8);
        assert_eq!(screen_text(&light), screen_text(&clean));

        world.algae.iter_mut().for_each(|a| a.growth = 1.0);
        let heavy = render_ui(100, 30, &world, &UiState::default());
        assert_ne!(screen_text(&heavy), screen_text(&clean));
    }

    /// How many blank water rows sit between the lowest glyph in `only` (a
    /// buffer holding just one creature) and the gravel under that glyph.
    /// `0` is flush; negative means the sprite sinks into the gravel.
    fn grounding_gap(world: &World, only: &Buffer) -> Option<i32> {
        let water = i32::from(world.water_rows());
        let mut gap: Option<i32> = None;
        for y in 0..world.water_rows() {
            for x in 0..world.width {
                if only[(x, y)].symbol() != " " {
                    let ground_top = water - i32::from(world.terrain_height(x));
                    let g = ground_top - 1 - i32::from(y);
                    gap = Some(gap.map_or(g, |m| m.min(g)));
                }
            }
        }
        gap
    }

    fn lone_fish_buffer(
        world: &World,
        atlas: &SpriteAtlas,
        fish: &crate::sim::entities::Fish,
    ) -> Buffer {
        let area = Rect::new(0, 0, world.width, world.height);
        let mut buf = Buffer::empty(area);
        let ground = world.terrain_profile();
        atlas.draw_fish(
            fish,
            world.tick,
            area,
            world.width,
            world.water_rows(),
            &ground,
            &mut buf,
        );
        buf
    }

    fn lone_invertebrate_buffer(
        world: &World,
        atlas: &SpriteAtlas,
        inv: &crate::sim::invertebrates::Invertebrate,
    ) -> Buffer {
        let area = Rect::new(0, 0, world.width, world.height);
        let mut buf = Buffer::empty(area);
        let ground = world.terrain_profile();
        atlas.draw_invertebrate(
            inv,
            world.tick,
            area,
            world.width,
            world.water_rows(),
            &ground,
            &mut buf,
        );
        buf
    }

    fn mounded_world(seed: u64) -> World {
        let mut world = World::with_seed(100, 30, seed);
        world.fish.clear();
        world.invertebrates.clear();
        world.plants.clear();
        world
    }

    fn raise_mounds(world: &mut World) {
        for x in [20u16, 21, 50, 80] {
            for _ in 0..4 {
                world.sculpt(x, crate::sim::terrain::Sculpt::Raise, 4);
            }
        }
    }

    #[test]
    fn grounded_creatures_render_flush_on_the_gravel() {
        use crate::sim::entities::valid_bounds;

        for sculpted in [false, true] {
            let mut world = mounded_world(21);
            let water = world.water_rows();
            // Bottom-dwellers on the flat floor, spread over where the mounds
            // are about to rise: on a peak, on a slope, in the open.
            let xs = [8.0, 19.0, 21.0, 24.0, 35.0, 50.0, 53.0, 80.0, 90.0];
            for (i, &x) in xs.iter().enumerate() {
                let species = if i % 2 == 0 {
                    "cherry_shrimp"
                } else {
                    "nerite_snail"
                };
                world.spawn_invertebrate_at(species, LifeStage::Adult, x, f32::from(water - 1));
                let id = world
                    .spawn_fish(
                        "corydoras_catfish",
                        LifeStage::Adult,
                        ColorVariant::Standard,
                    )
                    .unwrap();
                let def = world
                    .registry
                    .species
                    .get("corydoras_catfish")
                    .unwrap()
                    .clone();
                let (_, _, _, max_y) =
                    valid_bounds(world.width, water, Some(&def), LifeStage::Adult);
                let fish = world.fish.iter_mut().find(|f| f.id == id).unwrap();
                fish.x = x;
                fish.y = max_y;
                fish.vy = 0.0;
            }
            if sculpted {
                raise_mounds(&mut world);
                assert!(world.has_terrain());
            }

            let atlas = SpriteAtlas::from_registry(&world.registry);
            let area = Rect::new(0, 0, world.width, world.height);
            // The bare tank, so no other creature covers the gravel.
            let crowd = (
                std::mem::take(&mut world.fish),
                std::mem::take(&mut world.invertebrates),
            );
            let mut tank = Buffer::empty(area);
            Tank { world: &world }.render(area, &mut tank);
            (world.fish, world.invertebrates) = crowd;

            let check = |what: String, only: Buffer| {
                let gap = grounding_gap(&world, &only).expect("something was drawn");
                assert_eq!(
                    gap, 0,
                    "{what} (sculpted: {sculpted}) is {gap} rows off the gravel"
                );
                // Straight below the lowest glyph in the real render is gravel.
                for x in 0..world.width {
                    for y in (0..water).rev() {
                        if only[(x, y)].symbol() == " " {
                            continue;
                        }
                        if i32::from(water) - i32::from(world.terrain_height(x)) - 1 == i32::from(y)
                        {
                            let below = tank[(x, y + 1)].symbol().to_string();
                            let gravel = ['.', ',', '_', '\'', 'o', ':', '\u{b0}', '0'];
                            assert!(
                                gravel.contains(&below.chars().next().unwrap()),
                                "{what}: expected gravel under ({x},{y}), found {below:?}"
                            );
                        }
                        break;
                    }
                }
            };
            for inv in &world.invertebrates {
                check(
                    format!("{} at x={}", inv.species_id, inv.x),
                    lone_invertebrate_buffer(&world, &atlas, inv),
                );
            }
            for fish in &world.fish {
                check(
                    format!("corydoras at x={}", fish.x),
                    lone_fish_buffer(&world, &atlas, fish),
                );
            }
        }
    }

    #[test]
    fn crawlers_never_hover_or_sink_while_the_tank_runs() {
        let mut world = mounded_world(33);
        raise_mounds(&mut world);
        for _ in 0..3 {
            world.spawn_invertebrate("cherry_shrimp", LifeStage::Adult);
            world.spawn_invertebrate("nerite_snail", LifeStage::Adult);
            world.spawn_invertebrate("mystery_snail", LifeStage::Adult);
        }
        let atlas = SpriteAtlas::from_registry(&world.registry);
        let mut checked = 0;
        for tick in 0..1500 {
            world.step();
            // Sculpting mid-run re-seats everyone on the new ground.
            if tick == 700 {
                world.sculpt(35, crate::sim::terrain::Sculpt::Raise, 3);
                world.sculpt(80, crate::sim::terrain::Sculpt::Lower, 3);
            }
            if tick % 5 != 0 {
                continue;
            }
            for inv in &world.invertebrates {
                if inv.contact() != crate::sim::surface::Contact::Floor
                    || inv.life_stage == LifeStage::Fry
                {
                    continue;
                }
                let gap = grounding_gap(&world, &lone_invertebrate_buffer(&world, &atlas, inv));
                assert_eq!(
                    gap,
                    Some(0),
                    "tick {tick}: {} at ({:.1}, {:.1}) is off the gravel",
                    inv.species_id,
                    inv.x,
                    inv.y
                );
                checked += 1;
            }
        }
        assert!(checked > 200, "only {checked} floor samples");
    }
}
