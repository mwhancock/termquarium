//! `ratatui` renderer. Reads the [`World`] and draws it; never mutates it.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Position, Rect, Size};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Widget};

use crate::sim::World;

/// Modal overlays. While one is open, it owns `q`/`Esc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modal {
    Help,
}

const WATER: Color = Color::Rgb(8, 24, 48);
const SAND: Color = Color::Rgb(194, 160, 104);
const PEBBLE: Color = Color::Rgb(140, 120, 96);
const WEED: Color = Color::Rgb(64, 180, 96);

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

pub fn draw(frame: &mut Frame, world: &World, modal: Option<Modal>) {
    let [tank_area, hud_area] = layout(frame.area());

    let block = tank_block();
    let inner = block.inner(tank_area);
    frame.render_widget(block, tank_area);
    frame.render_widget(Tank { world }, inner);
    frame.render_widget(Hud { world }, hud_area);

    if let Some(Modal::Help) = modal {
        draw_help(frame);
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
        buf.set_style(area, Style::new().bg(WATER));

        let mut put = |x: u16, y: u16, ch: char, style: Style| {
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
                put(x, y, world.substrate_glyph(x, row), Style::new().fg(color));
            }
        }

        // Seaweed grows up from just above the substrate.
        let Some(base_y) = water_rows.checked_sub(1) else {
            return;
        };
        let weed_style = Style::new().fg(WEED).add_modifier(Modifier::BOLD);
        for weed in world.visible_seaweed() {
            for seg in 0..weed.height {
                let Some(y) = base_y.checked_sub(seg) else { break };
                put(weed.x, y, weed.segment_glyph(seg, world.tick), weed_style);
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
        let sep = Span::raw("  │  ").dark_gray();
        let stats = Line::from(vec![
            Span::raw(" Tick ").dark_gray(),
            Span::raw(world.tick.to_string()).bold(),
            sep.clone(),
            Span::raw("Temp ").dark_gray(),
            Span::raw(format!("{:.1} °C", world.temperature)).bold(),
            sep,
            Span::raw("Water ").dark_gray(),
            Span::styled(format!("{:.0}%", quality.floor()), Style::new().fg(quality_color).bold()),
        ]);
        let keys = Line::from(vec![
            Span::raw("?").bold(),
            Span::raw(" help  ").dark_gray(),
            Span::raw("q").bold(),
            Span::raw(" quit ").dark_gray(),
        ])
        .right_aligned();

        let block = Block::bordered().border_type(BorderType::Rounded);
        let inner = block.inner(area);
        block.render(area, buf);
        if inner.height == 0 {
            return;
        }
        let row = Rect { height: 1, ..inner };
        // Stats take priority; the key hints only show when there is room.
        if inner.width as usize >= stats.width() + keys.width() {
            keys.render(row, buf);
        }
        stats.render(row, buf);
    }
}

fn draw_help(frame: &mut Frame) {
    let lines = vec![
        Line::from("Keys").bold().centered(),
        Line::default(),
        Line::from(vec![Span::raw("  q / Esc  ").bold(), Span::raw("quit (or close this)")]),
        Line::from(vec![Span::raw("  ?        ").bold(), Span::raw("toggle help")]),
    ];
    let height = lines.len() as u16 + 2;
    let area = centered(frame.area(), 40, height);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().border_type(BorderType::Rounded).title(" Help ")),
        area,
    );
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let [area] = Layout::horizontal([Constraint::Length(width)]).flex(Flex::Center).areas(area);
    let [area] = Layout::vertical([Constraint::Length(height)]).flex(Flex::Center).areas(area);
    area
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn render(width: u16, height: u16, world: &World, modal: Option<Modal>) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| draw(f, world, modal)).unwrap();
        terminal
    }

    #[test]
    fn renders_at_degenerate_sizes() {
        for (w, h) in [(0, 0), (1, 1), (2, 2), (3, 1), (1, 40), (200, 2), (10, 5)] {
            let size = tank_size(Size::new(w, h));
            let world = World::with_seed(size.width, size.height, 11);
            render(w, h, &world, Some(Modal::Help));
        }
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
        let text: String = terminal.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("Tick 0"));
        assert!(text.contains("25.0 °C"));
        assert!(text.contains("Water 100%"));
        assert!(text.contains('(') || text.contains(')'));
    }
}
