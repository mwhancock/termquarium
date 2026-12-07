//! The tabbed builder overlay (`b`): aquascape & spawn, live parameters, and
//! loaded content packs.
//!
//! [`builder_rows`] turns the world into list rows for one tab; the renderer
//! and the key handler in `main.rs` both work from the same rows, so what is
//! highlighted is always what `Enter` acts on.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap,
};

use crate::content::{Source, data_dir};
use crate::sim::World;
use crate::sim::builder::Param;
use crate::sim::invertebrates::ShopCategory;

/// Widest the builder panel gets.
const PANEL_WIDTH: u16 = 56;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuilderTab {
    #[default]
    Aquascape,
    Parameters,
    Content,
}

impl BuilderTab {
    pub const ALL: [Self; 3] = [Self::Aquascape, Self::Parameters, Self::Content];

    pub fn title(self) -> &'static str {
        match self {
            Self::Aquascape => "Aquascape & Spawn",
            Self::Parameters => "Parameters",
            Self::Content => "Content Packs",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|&t| t == self).unwrap_or(0)
    }

    /// The next (or previous) tab, wrapping around.
    pub fn cycle(self, forward: bool) -> Self {
        let n = Self::ALL.len() as i32;
        let i = self.index() as i32 + if forward { 1 } else { -1 };
        Self::ALL[i.rem_euclid(n) as usize]
    }
}

/// Which tab is open and where each tab's highlight sits.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BuilderState {
    pub tab: BuilderTab,
    lists: [ListState; 3],
}

impl BuilderState {
    pub fn list(&self) -> &ListState {
        &self.lists[self.tab.index()]
    }

    pub fn list_mut(&mut self) -> &mut ListState {
        &mut self.lists[self.tab.index()]
    }

    /// The highlighted row's action, if it has one.
    pub fn selected_action(&self, rows: &[BuilderRow]) -> Option<BuilderAction> {
        rows.get(self.list().selected()?)?.action.clone()
    }

    /// Move the highlight `delta` selectable rows, wrapping around.
    pub fn move_selection(&mut self, rows: &[BuilderRow], delta: i32) {
        let selectable: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.action.is_some())
            .map(|(i, _)| i)
            .collect();
        if selectable.is_empty() {
            self.list_mut().select(None);
            return;
        }
        let current = self.list().selected();
        let pos = current
            .and_then(|c| selectable.iter().position(|&i| i >= c))
            .unwrap_or(0) as i32;
        // A highlight that slid onto a header sits just above its next row.
        let landed = current.is_some_and(|c| selectable.get(pos as usize) == Some(&c));
        let step = if !landed && delta > 0 {
            delta - 1
        } else {
            delta
        };
        let n = selectable.len() as i32;
        let next = selectable[(pos + step).rem_euclid(n) as usize];
        self.list_mut().select(Some(next));
    }

    /// Keep the highlight on a selectable row after the rows changed.
    pub fn normalize(&mut self, rows: &[BuilderRow]) {
        let ok = self
            .list()
            .selected()
            .is_some_and(|i| rows.get(i).is_some_and(|r| r.action.is_some()));
        if !ok {
            if let Some(i) = self.list().selected() {
                // Stay near where it was: the closest selectable row above.
                let i = i.min(rows.len().saturating_sub(1));
                if let Some(above) = (0..=i).rev().find(|&j| rows[j].action.is_some()) {
                    self.list_mut().select(Some(above));
                    return;
                }
            }
            self.list_mut().select(None);
            self.move_selection(rows, 1);
        }
    }

    /// Highlight the row whose action is `action`, if there is one.
    pub fn select_action(&mut self, rows: &[BuilderRow], action: &BuilderAction) {
        if let Some(i) = rows.iter().position(|r| r.action.as_ref() == Some(action)) {
            self.list_mut().select(Some(i));
        }
    }
}

/// What `Enter` does on a row.
#[derive(Debug, Clone, PartialEq)]
pub enum BuilderAction {
    ToggleFreeBuild,
    /// Open the substrate sculpting mode.
    Sculpt,
    /// A placed decoration, by its placed id: move or remove it.
    Placed(u64),
    /// Place or spawn a catalog entry, by content id.
    Add(String),
    Param(Param),
    /// A row to read, with nothing to do.
    Info,
}

/// One row of a builder tab. Rows without an action are headings and are
/// skipped by the highlight.
#[derive(Debug, Clone)]
pub struct BuilderRow {
    pub line: Line<'static>,
    pub action: Option<BuilderAction>,
    /// Shown under the list while this row is highlighted.
    pub detail: String,
}

impl BuilderRow {
    fn heading(text: impl Into<String>) -> Self {
        Self {
            line: Line::from(Span::styled(
                text.into(),
                Style::new()
                    .fg(Color::LightYellow)
                    .add_modifier(Modifier::BOLD),
            )),
            action: None,
            detail: String::new(),
        }
    }

    fn note(text: impl Into<String>) -> Self {
        Self {
            line: Line::from(Span::styled(text.into(), Style::new().fg(Color::Gray))),
            action: None,
            detail: String::new(),
        }
    }
}

/// `"name"` padded or cut to `width` characters.
fn fit(name: &str, width: usize) -> String {
    let mut s: String = name.chars().take(width).collect();
    let len = s.chars().count();
    s.extend(std::iter::repeat_n(' ', width - len));
    s
}

/// The rows of `tab` for the current tank.
pub fn builder_rows(world: &World, tab: BuilderTab) -> Vec<BuilderRow> {
    match tab {
        BuilderTab::Aquascape => aquascape_rows(world),
        BuilderTab::Parameters => parameter_rows(world),
        BuilderTab::Content => content_rows(world),
    }
}

fn aquascape_rows(world: &World) -> Vec<BuilderRow> {
    let free = world.config.free_build;
    let mut rows = vec![BuilderRow {
        line: Line::from(vec![
            Span::styled("Free build (sandbox)  ", Style::new().fg(Color::White)),
            if free {
                Span::styled("ON", Style::new().fg(Color::LightGreen).bold())
            } else {
                Span::styled("OFF", Style::new().fg(Color::LightRed).bold())
            },
        ]),
        action: Some(BuilderAction::ToggleFreeBuild),
        detail: "Place and spawn without spending Tank Points.".into(),
    }];

    let relief = if world.has_terrain() {
        format!(
            "up to {} rows high",
            world.terrain_profile().into_iter().max().unwrap_or(0)
        )
    } else {
        "flat".to_string()
    };
    rows.push(BuilderRow {
        line: Line::from(vec![
            Span::styled("Sculpt substrate…      ", Style::new().fg(Color::White)),
            Span::styled(relief, Style::new().fg(Color::LightCyan)),
        ]),
        action: Some(BuilderAction::Sculpt),
        detail: "Enter (or e) to shape mounds, dips and slopes in the floor. \
                 Plants, rocks and creatures follow the ground."
            .into(),
    });

    rows.push(BuilderRow::heading("── In the tank ──"));
    if world.decorations.is_empty() {
        rows.push(BuilderRow::note("  no hardscape placed yet"));
    }
    for placed in &world.decorations {
        let def = world.registry.decor.get(&placed.decor_id);
        let name = def.map_or(placed.decor_id.as_str(), |d| d.name.as_str());
        let visible = placed.is_visible(world.width, world.water_rows());
        let mut spans = vec![
            Span::styled(
                format!("  {}", fit(name, 22)),
                Style::new().fg(Color::White),
            ),
            Span::styled(
                format!("col {:>3}", placed.x),
                Style::new().fg(Color::LightCyan),
            ),
        ];
        if !visible {
            spans.push(Span::styled("  off-screen", Style::new().fg(Color::Yellow)));
        } else if def.is_none() {
            spans.push(Span::styled(
                "  missing def",
                Style::new().fg(Color::LightRed),
            ));
        }
        rows.push(BuilderRow {
            line: Line::from(spans),
            action: Some(BuilderAction::Placed(placed.id)),
            detail: format!(
                ", / . move  < / > move 5  Enter / x remove. {}",
                def.map_or("", |d| d.description.as_str())
            ),
        });
    }

    let items = world.shop_items();
    for (category, title) in [
        (ShopCategory::Hardscape, "── Place hardscape ──"),
        (ShopCategory::Plant, "── Plant ──"),
        (ShopCategory::Fish, "── Spawn fish ──"),
        (ShopCategory::Invertebrate, "── Spawn invertebrates ──"),
    ] {
        rows.push(BuilderRow::heading(title));
        for item in items.iter().filter(|i| i.category == category) {
            let price = if free {
                Span::styled(" free ", Style::new().fg(Color::LightGreen))
            } else {
                let affordable = world.tank_points + f64::EPSILON >= f64::from(item.price);
                Span::styled(
                    format!("{:>3} TP", item.price),
                    Style::new().fg(if affordable {
                        Color::LightYellow
                    } else {
                        Color::LightRed
                    }),
                )
            };
            let description = match category {
                ShopCategory::Hardscape => world
                    .registry
                    .decor
                    .get(&item.species_id)
                    .map(|d| d.description.clone()),
                ShopCategory::Plant => world
                    .registry
                    .plants
                    .get(&item.species_id)
                    .map(|d| d.description.clone()),
                _ => world
                    .registry
                    .species
                    .get(&item.species_id)
                    .map(|d| d.description.clone()),
            };
            rows.push(BuilderRow {
                line: Line::from(vec![
                    Span::styled(
                        format!("  + {}", fit(&item.name, 20)),
                        Style::new().fg(Color::White),
                    ),
                    price,
                    Span::styled(
                        format!("  {} in tank", item.count),
                        Style::new().fg(Color::Gray),
                    ),
                ]),
                action: Some(BuilderAction::Add(item.species_id.clone())),
                detail: format!("Enter to add. {}", description.unwrap_or_default()),
            });
        }
    }
    rows
}

fn parameter_rows(world: &World) -> Vec<BuilderRow> {
    let mut rows = Vec::new();
    for &param in &Param::ALL {
        if param == Param::Sound {
            rows.push(BuilderRow::heading("── Sound ──"));
        }
        rows.push(BuilderRow {
            line: Line::from(vec![
                Span::styled(
                    format!("{} ", fit(param.label(), 24)),
                    Style::new().fg(Color::White),
                ),
                Span::styled(
                    param.value_text(&world.config),
                    Style::new().fg(Color::LightCyan).bold(),
                ),
            ]),
            action: Some(BuilderAction::Param(param)),
            detail: param.help().into(),
        });
    }
    rows
}

/// `built-in` or the custom file's name, coloured to tell them apart.
fn source_span(source: Option<&Source>) -> Span<'static> {
    match source {
        Some(Source::Builtin(_)) => Span::styled("built-in", Style::new().fg(Color::Gray)),
        Some(Source::File(path)) => Span::styled(
            format!(
                "custom: {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            Style::new().fg(Color::LightMagenta).bold(),
        ),
        None => Span::raw(""),
    }
}

fn content_rows(world: &World) -> Vec<BuilderRow> {
    let reg = &world.registry;
    let dir = data_dir().map_or_else(
        || "(no data directory: $HOME is unset)".to_string(),
        |d| d.join("content").display().to_string(),
    );
    let mut rows = vec![BuilderRow::note(format!("Custom packs: {dir}"))];

    let issues = reg.issues();
    rows.push(BuilderRow::heading(format!(
        "── Warnings ({}) ──",
        issues.len()
    )));
    if issues.is_empty() {
        rows.push(BuilderRow::note("  no problems found"));
    }
    for issue in issues {
        let first = issue.message.lines().next().unwrap_or_default();
        let place = match &issue.source {
            Source::Builtin(name) => (*name).to_string(),
            Source::File(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        };
        let entry = issue
            .entry
            .as_deref()
            .map_or(String::new(), |e| format!(" [{e}]"));
        rows.push(BuilderRow {
            line: Line::from(vec![
                Span::styled("  ⚠ ", Style::new().fg(Color::Yellow).bold()),
                Span::styled(
                    format!("{place}{entry}: {first}"),
                    Style::new().fg(Color::LightRed),
                ),
            ]),
            action: Some(BuilderAction::Info),
            detail: issue
                .to_string()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        });
    }

    let section = |rows: &mut Vec<BuilderRow>,
                   title: &str,
                   entries: Vec<(String, String, Option<&Source>)>| {
        rows.push(BuilderRow::heading(format!(
            "── {title} ({}) ──",
            entries.len()
        )));
        for (id, name, source) in entries {
            rows.push(BuilderRow {
                line: Line::from(vec![
                    Span::styled(
                        format!("  {}", fit(&name, 24)),
                        Style::new().fg(Color::White),
                    ),
                    source_span(source),
                ]),
                action: Some(BuilderAction::Info),
                detail: format!(
                    "id `{id}` from {}",
                    source.map_or("?".into(), ToString::to_string)
                ),
            });
        }
    };
    section(
        &mut rows,
        "Species",
        reg.species
            .iter()
            .map(|d| (d.id.clone(), d.name.clone(), reg.species.source(&d.id)))
            .collect(),
    );
    section(
        &mut rows,
        "Plants",
        reg.plants
            .iter()
            .map(|d| (d.id.clone(), d.name.clone(), reg.plants.source(&d.id)))
            .collect(),
    );
    section(
        &mut rows,
        "Decor",
        reg.decor
            .iter()
            .map(|d| (d.id.clone(), d.name.clone(), reg.decor.source(&d.id)))
            .collect(),
    );

    rows
}

/// Where the builder panel sits: docked to the right of the tank, full
/// height, so the left of the tank stays in view while you build.
pub fn panel_rect(tank: Rect) -> Rect {
    let width = PANEL_WIDTH.min(tank.width);
    Rect::new(tank.x + tank.width - width, tank.y, width, tank.height)
}

/// Draw the builder over the right of the tank.
pub fn draw_builder(frame: &mut Frame, tank: Rect, world: &World, state: &mut BuilderState) {
    let area = panel_rect(tank);
    if area.width < 8 || area.height < 5 {
        return;
    }
    let rows = builder_rows(world, state.tab);
    state.normalize(&rows);

    let mut title = vec![Span::styled(
        " Builder ",
        Style::new().fg(Color::White).bold(),
    )];
    if world.config.free_build {
        title.push(Span::styled(
            " FREE BUILD ",
            Style::new().fg(Color::Black).bg(Color::LightGreen).bold(),
        ));
    } else {
        title.push(Span::styled(
            format!(" {:.0} TP ", world.tank_points.floor()),
            Style::new().fg(Color::LightYellow).bold(),
        ));
    }
    let hint = match state.tab {
        BuilderTab::Aquascape => " ←→ tab · ↑↓ pick · Enter add/remove · Esc ",
        BuilderTab::Parameters => " ←→ tab · ↑↓ pick · Enter/+/- adjust · Esc ",
        BuilderTab::Content => " ←→ tab · ↑↓ browse · r reload · Esc ",
    };
    let block = Block::bordered()
        .border_type(BorderType::Plain)
        .border_style(Style::new().fg(Color::LightCyan))
        .title(Line::from(title))
        .title_bottom(Line::from(Span::styled(hint, Style::new().fg(Color::White))).centered());
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);

    let detail_rows = if inner.height >= 10 { 3 } else { 0 };
    let [tabs_area, list_area, detail_area] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Fill(1),
        Constraint::Length(detail_rows),
    ])
    .areas(inner);

    let tabs = Tabs::new(BuilderTab::ALL.iter().map(|t| t.title()))
        .select(state.tab.index())
        .style(Style::new().fg(Color::Gray))
        .highlight_style(Style::new().fg(Color::Black).bg(Color::LightCyan).bold())
        .divider(Span::styled("│", Style::new().fg(Color::Gray)));
    frame.render_widget(
        tabs,
        Rect {
            height: 1,
            ..tabs_area
        },
    );

    let detail = state
        .list()
        .selected()
        .and_then(|i| rows.get(i))
        .map(|r| r.detail.clone())
        .unwrap_or_default();
    let items: Vec<ListItem> = rows.into_iter().map(|r| ListItem::new(r.line)).collect();
    let list = List::new(items)
        .highlight_style(
            Style::new()
                .fg(Color::Black)
                .bg(Color::LightCyan)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");
    frame.render_stateful_widget(list, list_area, state.list_mut());

    if detail_rows > 0 {
        let sep = Line::from(Span::styled(
            "─".repeat(usize::from(detail_area.width)),
            Style::new().fg(Color::Gray),
        ));
        frame.render_widget(
            Paragraph::new(vec![
                sep,
                Line::from(Span::styled(detail, Style::new().fg(Color::White))),
            ])
            .wrap(Wrap { trim: true }),
            detail_area,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_skips_headings_and_wraps() {
        let world = World::with_seed(100, 30, 1);
        let rows = builder_rows(&world, BuilderTab::Aquascape);
        let mut state = BuilderState::default();
        state.normalize(&rows);
        assert_eq!(state.list().selected(), Some(0), "starts on free build");
        state.move_selection(&rows, 1);
        let i = state.list().selected().unwrap();
        assert!(matches!(rows[i].action, Some(BuilderAction::Sculpt)));
        state.move_selection(&rows, 1);
        let i = state.list().selected().unwrap();
        assert!(rows[i].action.is_some(), "landed on a heading");
        assert!(matches!(rows[i].action, Some(BuilderAction::Placed(_))));
        state.move_selection(&rows, -3);
        let last = rows.iter().rposition(|r| r.action.is_some()).unwrap();
        assert_eq!(state.list().selected(), Some(last), "wraps to the bottom");
    }

    #[test]
    fn every_tab_has_rows_to_act_on() {
        let world = World::with_seed(100, 30, 2);
        for tab in BuilderTab::ALL {
            let rows = builder_rows(&world, tab);
            assert!(rows.iter().any(|r| r.action.is_some()), "{tab:?} is empty");
        }
        let params = builder_rows(&world, BuilderTab::Parameters);
        let actionable = params.iter().filter(|r| r.action.is_some()).count();
        assert_eq!(actionable, Param::ALL.len());
        assert_eq!(BuilderTab::Content.cycle(true), BuilderTab::Aquascape);
        assert_eq!(BuilderTab::Aquascape.cycle(false), BuilderTab::Content);
    }

    #[test]
    fn removing_the_last_row_keeps_a_valid_highlight() {
        let mut world = World::with_seed(100, 30, 3);
        let mut state = BuilderState::default();
        let rows = builder_rows(&world, BuilderTab::Aquascape);
        let id = world.decorations.last().unwrap().id;
        state.select_action(&rows, &BuilderAction::Placed(id));
        world.remove_decoration(id);
        let rows = builder_rows(&world, BuilderTab::Aquascape);
        state.normalize(&rows);
        let i = state.list().selected().unwrap();
        assert!(rows[i].action.is_some());
    }
}
