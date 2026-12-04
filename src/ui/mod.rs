//! `ratatui` renderer. Reads the [`World`] and draws it; never mutates it.

pub mod sprites;

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Position, Rect, Size};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Widget};

use crate::content::Layer;
use crate::sim::World;
use crate::sim::entities::{ColorVariant, CreatureRef, LifeStage, sprite_extent};
use crate::sim::inspect::{CreatureInfo, Status};
use crate::sim::invertebrates::ShopCategory;
use crate::sim::storage::OfflineReport;
use crate::ui::sprites::SpriteAtlas;

/// Modal overlays. While one is open, it owns `q`/`Esc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modal {
    Help,
    Shop,
    /// The "While you were away..." summary shown on start-up.
    Away,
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
}

const WATER: Color = Color::Rgb(8, 24, 48);
const SAND: Color = Color::Rgb(194, 160, 104);
const PEBBLE: Color = Color::Rgb(140, 120, 96);
const WEED: Color = Color::Rgb(64, 180, 96);
const FOOD: Color = Color::Rgb(232, 176, 96);
const ROTTING_FOOD: Color = Color::Rgb(120, 110, 60);
const WASTE: Color = Color::Rgb(110, 84, 60);
const BUBBLE: Color = Color::Rgb(170, 220, 255);
const ALGAE: Color = Color::Rgb(46, 112, 62);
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
pub fn tank_size(terminal: Size) -> Size {
    let [tank, _] = layout(Rect::from((Position::ORIGIN, terminal)));
    tank_block().inner(tank).as_size()
}

pub fn draw(frame: &mut Frame, world: &World, ui: &UiState) {
    let [tank_area, hud_area] = layout(frame.area());

    let block = tank_block();
    let inner = block.inner(tank_area);
    frame.render_widget(block, tank_area);
    frame.render_widget(Tank { world }, inner);
    frame.render_widget(Hud { world }, hud_area);

    if let Some(info) = ui.selected.and_then(|who| world.inspect(who)) {
        draw_selection_marker(frame.buffer_mut(), inner, world, &info);
        draw_inspector(frame, inner, world, &info);
    }

    match ui.modal {
        Some(Modal::Help) => draw_help(frame),
        Some(Modal::Shop) => draw_shop(frame, world, ui.shop_selected),
        Some(Modal::Away) => {
            if let Some(report) = &ui.away {
                draw_away(frame, world, report);
            }
        }
        None => {}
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
        let water_bg = dim_color(WATER, world.tank_light());
        buf.set_style(area, Style::new().bg(water_bg));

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
            let color = if row == 0 { SAND } else { PEBBLE };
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

        // A subtle film of algae on the glass and the gravel.
        let algae_style = Style::new().fg(ALGAE);
        for patch in &world.algae {
            put(buf, patch.x, patch.y, patch.glyph(), algae_style);
        }

        // Background hardscape (river rocks, slate, driftwood, caves, castle).
        let visible_water = water_rows.min(height);
        let atlas = SpriteAtlas::from_registry(&world.registry);
        for placed in world.visible_decorations() {
            if let Some(def) = world.registry.decor.get(&placed.decor_id)
                && def.placement.layer == Layer::Background
            {
                atlas.draw_decoration(placed, def, world.tick, area, width, visible_water, buf);
            }
        }

        // Living aquatic plants grow up from the substrate (or float at the surface).
        for plant in world.visible_plants() {
            if let Some(def) = world.registry.plants.get(&plant.species_id) {
                atlas.draw_plant(plant, def, world.tick, area, width, visible_water, buf);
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
        for flake in &world.food {
            let (x, y) = cell(flake.x, flake.y);
            let color = if flake.is_rotting() {
                ROTTING_FOOD
            } else {
                FOOD
            };
            put(buf, x, y, flake.glyph, Style::new().fg(color));
        }

        // Draw fish sprites above the substrate, clipped safely to the visible water region.
        // Corpses first so living fish swim in front of them.
        for fish in world
            .fish
            .iter()
            .filter(|f| !f.is_alive())
            .chain(world.fish.iter().filter(|f| f.is_alive()))
        {
            atlas.draw_fish(fish, world.tick, area, width, visible_water, buf);
        }

        // Foreground decorations (treasure chest, air stone) sit in front of fish.
        for placed in world.visible_decorations() {
            if let Some(def) = world.registry.decor.get(&placed.decor_id)
                && def.placement.layer == Layer::Foreground
            {
                atlas.draw_decoration(placed, def, world.tick, area, width, visible_water, buf);
            }
        }

        // Cleaners sit on the glass and gravel, in front of the fish.
        for inv in &world.invertebrates {
            atlas.draw_invertebrate(inv, world.tick, area, width, visible_water, buf);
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

        let heart = Style::new().fg(HEART).add_modifier(Modifier::BOLD);
        for h in &world.hearts {
            let (x, y) = cell(h.x, h.y);
            put(buf, x, y, '<', heart);
            put(buf, x.saturating_add(1), y, '3', heart);
        }

        for bubble in &world.bubbles {
            let (x, y) = cell(bubble.x, bubble.y);
            put(buf, x, y, bubble.glyph, Style::new().fg(BUBBLE));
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

struct Hud<'a> {
    world: &'a World,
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
        let ph_color = match world.ph {
            p if (6.4..=7.6).contains(&p) => Color::LightCyan,
            p if (6.0..=8.0).contains(&p) => Color::Yellow,
            _ => Color::LightRed,
        };
        let nh3_color = match world.ammonia {
            a if a < 0.25 => Color::Green,
            a if a < 1.0 => Color::Yellow,
            _ => Color::Red,
        };
        let no3_color = match world.nitrate {
            n if n < 20.0 => Color::Green,
            n if n < 40.0 => Color::Yellow,
            _ => Color::Red,
        };
        let alive = world.fish.iter().filter(|f| f.is_alive()).count();
        let sick = world.fish.iter().filter(|f| f.is_sick()).count();
        let dead = world.fish.len() - alive;

        let label_style = Style::new().fg(Color::Gray);
        let value_style = Style::new().fg(Color::White).add_modifier(Modifier::BOLD);
        let sep = Span::styled(" │ ", label_style);
        let mut spans = vec![
            Span::styled(" Tick ", label_style),
            Span::styled(world.tick.to_string(), value_style),
            sep.clone(),
            Span::styled("Temp ", label_style),
            Span::styled(
                format!("{:.1} °C", world.temperature),
                Style::new().fg(Color::LightCyan).add_modifier(Modifier::BOLD),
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
                Style::new().fg(Color::LightYellow).add_modifier(Modifier::BOLD),
            ),
        ];
        if sick > 0 {
            spans.extend([
                sep.clone(),
                Span::styled(
                    format!("{sick} sick"),
                    Style::new().fg(Color::LightGreen).add_modifier(Modifier::BOLD),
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
        let stats = Line::from(spans);

        let key_style = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        let meta_key_style = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
        let desc_style = Style::new().fg(Color::Gray);
        let key_spans = vec![
            Span::styled(" f", key_style),
            Span::styled(" feed  ", desc_style),
            Span::styled("w", key_style),
            Span::styled(" water  ", desc_style),
            Span::styled("t", key_style),
            Span::styled(" trim  ", desc_style),
            Span::styled("m", key_style),
            Span::styled(" meds  ", desc_style),
            Span::styled("c", key_style),
            Span::styled(" net  ", desc_style),
            Span::styled("s", key_style),
            Span::styled(" shop  ", desc_style),
            Span::styled("Tab", key_style),
            Span::styled(" inspect  ", desc_style),
            Span::styled("?", meta_key_style),
            Span::styled(" help  ", desc_style),
            Span::styled("q", meta_key_style),
            Span::styled(" quit ", desc_style),
        ];
        let keys_right = Line::from(key_spans.clone()).right_aligned();
        let keys_left = Line::from(key_spans);

        let block = Block::bordered().border_type(BorderType::Rounded);
        let inner = block.inner(area);
        block.render(area, buf);
        if inner.height == 0 {
            return;
        }
        let row = Rect { height: 1, ..inner };
        // Show stats and key hints side-by-side when wide enough; otherwise
        // place key hints on the second HUD row so they remain visible on
        // narrower terminals.
        let one_line = inner.width as usize >= stats.width() + keys_right.width();
        if one_line {
            keys_right.render(row, buf);
            stats.render(row, buf);
            if let Some(notice) = world.notice()
                && inner.height > 1
            {
                Line::from(Span::styled(
                    format!(" {notice}"),
                    Style::new().fg(Color::White).add_modifier(Modifier::ITALIC),
                ))
                .render(
                    Rect {
                        y: inner.y + 1,
                        ..row
                    },
                    buf,
                );
            }
        } else {
            stats.render(row, buf);
            if inner.height > 1 {
                keys_left.render(
                    Rect {
                        y: inner.y + 1,
                        ..row
                    },
                    buf,
                );
            }
            if let Some(notice) = world.notice()
                && inner.height > 2
            {
                Line::from(Span::styled(
                    format!(" {notice}"),
                    Style::new().fg(Color::White).add_modifier(Modifier::ITALIC),
                ))
                .render(
                    Rect {
                        y: inner.y + 2,
                        ..row
                    },
                    buf,
                );
            }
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
            Span::raw("  f        ").bold(),
            Span::raw("drop food flakes"),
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
            Span::raw("  Tab      ").bold(),
            Span::raw("inspect next creature"),
        ]),
        Line::from(vec![
            Span::raw("  S-Tab    ").bold(),
            Span::raw("inspect previous creature"),
        ]),
    ];
    let height = lines.len() as u16 + 2;
    let area = centered(frame.area(), 44, height);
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

/// The "While you were away..." summary: time away, births, deaths, growth,
/// how the plants, algae and water changed, and what needs doing now.
fn draw_away(frame: &mut Frame, world: &World, report: &OfflineReport) {
    /// Most deaths or milestones listed before "+N more".
    const LIST_LIMIT: usize = 4;
    let label = |text: &str| Span::raw(format!(" {text:<8} ")).dark_gray();
    let indent = || Span::raw(" ".repeat(10));
    let none = || Span::raw("none").dark_gray();

    let mut lines = vec![
        Line::from(vec![
            Span::raw("Away for ").dark_gray(),
            Span::raw(format_age(report.away.as_secs())).bold(),
        ])
        .centered(),
    ];
    if report.simulated.is_zero() && !report.away.is_zero() {
        lines.push(
            Line::from("(catch-up is off: offline_catchup_cap_hours = 0)")
                .dark_gray()
                .centered(),
        );
    } else if report.capped() {
        lines.push(
            Line::from(format!(
                "(the tank caught up on the last {})",
                format_age(report.simulated.as_secs())
            ))
            .dark_gray()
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
                Span::raw(format!("+{} more", items.len() - LIST_LIMIT)).dark_gray(),
            ]));
        }
    }

    lines.push(Line::from(vec![
        label("Plants"),
        Span::raw(format!(
            "{} \u{2192} {}",
            report.plants_before, report.plants_after
        )),
    ]));
    lines.push(Line::from(vec![
        label("Algae"),
        Span::raw(format!(
            "{} \u{2192} {} patches",
            report.algae_before, report.algae_after
        )),
    ]));
    let (status, color) = water_status(world.water_quality);
    lines.push(Line::from(vec![
        label("Water"),
        Span::raw(format!("{:.0}% \u{2192} ", report.water_before.floor())),
        Span::styled(
            format!("{:.0}% {status}", world.water_quality.floor()),
            Style::new().fg(color).bold(),
        ),
        Span::raw(format!(", {:.1} \u{b0}C", world.temperature)).dark_gray(),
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
    lines.push(Line::from("Enter / Esc to continue").italic().centered());

    let area = frame.area();
    let width = 62.min(area.width);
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

/// Rows of `(top, bottom)` the selected creature's sprite covers, in water rows.
fn sprite_rows(world: &World, info: &CreatureInfo) -> (i32, i32) {
    let y = info.y.round() as i32;
    let species = world.registry.species.get(&info.species_id);
    match info.who {
        CreatureRef::Fish(_) => {
            let (_, h, _, ay) = sprite_extent(species, info.life_stage);
            let top = y - i32::from(ay);
            (top, top + i32::from(h) - 1)
        }
        CreatureRef::Invertebrate(_) => {
            // Mirrors `SpriteAtlas::draw_invertebrate`, which nudges the
            // sprite fully inside the tank.
            if info.life_stage == LifeStage::Fry {
                return (y, y);
            }
            let (_, h, _, ay) = sprite_extent(species, info.life_stage);
            let max_top = (i32::from(world.water_rows()) - i32::from(h)).max(0);
            let top = (y - i32::from(ay)).clamp(0, max_top);
            (top, top + i32::from(h) - 1)
        }
    }
}

/// A small `▼` (or `▲` when there's no room above) pointing at the selection.
fn draw_selection_marker(buf: &mut Buffer, tank: Rect, world: &World, info: &CreatureInfo) {
    let water = i32::from(world.water_rows().min(tank.height));
    let x = info.x.round() as i32;
    let (top, bottom) = sprite_rows(world, info);
    let (y, glyph) = if top > 0 {
        (top - 1, '▼')
    } else {
        (bottom + 1, '▲')
    };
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
        Status::Wandering => Color::Gray,
        Status::Foraging => Color::LightYellow,
        Status::Courting => HEART,
        Status::Hunting => Color::LightRed,
        Status::Berried => BERRY,
        Status::Hidden => WEED,
        Status::Sick => Color::LightGreen,
        Status::Dead => Color::DarkGray,
    }
}

/// The inspector card, tucked into the tank corner away from the creature.
fn draw_inspector(frame: &mut Frame, tank: Rect, world: &World, info: &CreatureInfo) {
    let label = |s: &'static str| Span::raw(format!(" {s:<7} ")).dark_gray();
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
    ];

    let width = 30.min(tank.width);
    let height = (lines.len() as u16 + 2).min(tank.height);
    if width < 4 || height < 3 {
        return;
    }
    // Sit in the top corner on the opposite side from the creature.
    let on_right = info.x < f32::from(world.width) * 0.5;
    let x = if on_right {
        tank.x + tank.width - width
    } else {
        tank.x
    };
    let area = Rect::new(x, tank.y, width, height);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(MARKER))
                .title(Line::from(format!(" {} ", info.name)).bold())
                .title_bottom(
                    Line::from(" Tab next · Esc close ")
                        .dark_gray()
                        .right_aligned(),
                ),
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
        terminal.draw(|f| draw(f, world, ui)).unwrap();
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
            "Algae",
            "Water",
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
            terminal.draw(|f| draw(f, &world, &ui)).unwrap();
            let text = screen_text(&terminal);
            assert!(text.contains(&info.name), "name {} missing", info.name);
            assert!(text.contains(&info.species_name));
            for field in ["Age", "Hunger", "Health", "Color", "Status"] {
                assert!(text.contains(field), "{field} missing");
            }
            assert!(text.contains(info.status.label()));
            assert!(text.contains('▼') || text.contains('▲'), "no marker");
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
                terminal.draw(|f| draw(f, &world, &ui)).unwrap();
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
        assert!(shop_items.iter().any(|i| i.category == ShopCategory::Hardscape));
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
}
