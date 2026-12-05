//! The radio tuner (`r`): a compact retro desk radio drawn in ASCII.
//!
//! ```text
//! ╭──────────────── ♪ termquarium radio ─────────────────╮
//! │ BAND [ LOFI ]  AMBIENT  CLASSICAL  SYNTH             │
//! │     88     92     96     100     104     108         │
//! │ |------·-------▲-------·-------·-------·------|      │
//! │                88.1 FM                               │
//! │ SomaFM Groove Salad                                  │
//! │ Lofi & Chill · 2 of 5                                │
//! │ ● LIVE   ▂▄▆▄▂▁▂▄▆▅▃▂                                │
//! │ VOL [██████░░░░] 60%   BUBBLES ON   SFX ON           │
//! ╰──────────────────────────────────────────────────────╯
//! ```
//!
//! Docked (`d`), a [`MiniTuner`] also sits at the right of the bottom panel.
//!
//! Everything is drawn in bright colours on a cleared backing: never
//! `DarkGray` or `DIM`, which vanish against the dark tank.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Widget};

use crate::audio::{
    AudioStatus, DeviceState, RadioCatalog, RadioCategory, RadioState, RadioStation,
};
use crate::sim::config::SimulationConfig;

/// Widest the tuner gets.
const WIDTH: u16 = 66;
/// Cells in the volume gauge.
const GAUGE_CELLS: usize = 10;
/// Bars in the VU visualizer.
const VU_BARS: usize = 14;

/// Columns the docked tuner takes when it has two rows, divider included.
const DOCK_WIDTH: u16 = 32;
/// Columns it takes when squeezed onto a single row.
const DOCK_WIDTH_ONE_ROW: u16 = 53;
/// Longest frequency or station name the docked tuner shows.
const DOCK_NAME: usize = 10;
/// Bars and volume cells in the docked tuner.
const DOCK_VU_BARS: usize = 6;
const DOCK_GAUGE_CELLS: usize = 5;

/// Warm "wood and brass" trim for the cabinet.
const CABINET: Color = Color::Rgb(226, 170, 96);
const NEEDLE: Color = Color::Rgb(255, 96, 80);

/// Where the dial is: which band, and which station on it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RadioTuner {
    pub catalog: RadioCatalog,
    pub band: RadioCategory,
    /// Index into the band's stations.
    pub index: usize,
}

impl RadioTuner {
    /// A tuner over `catalog`, with the dial on `station_id` if it exists.
    pub fn new(catalog: RadioCatalog, station_id: Option<&str>) -> Self {
        let mut tuner = Self {
            catalog,
            ..Default::default()
        };
        if let Some(id) = station_id {
            tuner.select_id(id);
        }
        tuner
    }

    /// The stations on the current band.
    pub fn stations(&self) -> Vec<&RadioStation> {
        self.catalog.band(self.band)
    }

    /// The station under the needle.
    pub fn selected(&self) -> Option<&RadioStation> {
        let stations = self.stations();
        let i = self.index.min(stations.len().saturating_sub(1));
        stations.get(i).copied()
    }

    /// Move to the next (or previous) station across every band, in band
    /// then dial order, wrapping at the ends. Returns the new station.
    pub fn cycle_station(&mut self, forward: bool) -> Option<&RadioStation> {
        let ids: Vec<&str> = RadioCategory::ALL
            .into_iter()
            .flat_map(|band| self.catalog.band(band))
            .map(|s| s.id.as_str())
            .collect();
        let n = ids.len();
        if n == 0 {
            return None;
        }
        let current = self
            .selected()
            .and_then(|s| ids.iter().position(|&id| id == s.id));
        let next = match current {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None if forward => 0,
            None => n - 1,
        };
        let id = ids[next].to_string();
        self.select_id(&id);
        self.selected()
    }

    /// Put the dial on `id`, switching band if need be.
    pub fn select_id(&mut self, id: &str) -> bool {
        let Some(station) = self.catalog.get(id) else {
            return false;
        };
        self.band = station.category;
        self.index = self.stations().iter().position(|s| s.id == id).unwrap_or(0);
        true
    }

    /// Flip the band switch, landing on the band's first station.
    pub fn switch_band(&mut self, forward: bool) {
        self.band = self.band.cycle(forward);
        self.index = 0;
    }

    /// Turn the dial `delta` stations, wrapping around the band. Returns
    /// whether the needle moved.
    pub fn step(&mut self, delta: i32) -> bool {
        let n = self.stations().len();
        if n < 2 {
            return false;
        }
        let i = self.index.min(n - 1) as i32;
        self.index = (i + delta).rem_euclid(n as i32) as usize;
        true
    }
}

/// Column of station `i` of `n` on a dial `width` cells wide (the end
/// stops excluded), spreading the stations evenly.
fn dial_pos(i: usize, n: usize, width: usize) -> usize {
    if n == 0 || width == 0 {
        return 0;
    }
    ((i as f32 + 0.5) / n as f32 * width as f32).floor() as usize
}

/// `|---·---▲---·---|`: a mark per station, the needle on the selected
/// one, and `♪` on the one playing if it's elsewhere on this band.
fn dial_line(width: usize, n: usize, selected: usize, playing: Option<usize>) -> Line<'static> {
    let inner = width.saturating_sub(2);
    let mut cells = vec!['-'; inner];
    for i in 0..n {
        if let Some(c) = cells.get_mut(dial_pos(i, n, inner)) {
            *c = '·';
        }
    }
    if let Some(p) = playing.filter(|&p| p != selected && p < n)
        && let Some(c) = cells.get_mut(dial_pos(p, n, inner))
    {
        *c = '♪';
    }
    let needle = (n > 0).then(|| dial_pos(selected.min(n - 1), n, inner));
    let scale = Style::new().fg(Color::White);
    let mut spans = vec![Span::styled("|", scale.add_modifier(Modifier::BOLD))];
    let mut run = String::new();
    for (x, c) in cells.into_iter().enumerate() {
        if Some(x) == needle {
            spans.push(Span::styled(std::mem::take(&mut run), scale));
            spans.push(Span::styled(
                "▲",
                Style::new().fg(NEEDLE).add_modifier(Modifier::BOLD),
            ));
        } else if c == '♪' {
            spans.push(Span::styled(std::mem::take(&mut run), scale));
            spans.push(Span::styled(
                "♪",
                Style::new()
                    .fg(Color::LightGreen)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            run.push(c);
        }
    }
    spans.push(Span::styled(run, scale));
    spans.push(Span::styled("|", scale.add_modifier(Modifier::BOLD)));
    Line::from(spans)
}

/// Frequency numbers printed above the dial, for looks.
fn scale_line(width: usize) -> Line<'static> {
    const MARKS: [&str; 6] = ["88", "92", "96", "100", "104", "108"];
    let mut row = vec![' '; width];
    let inner = width.saturating_sub(2);
    for (k, mark) in MARKS.iter().enumerate() {
        let centre = 1 + k * inner.saturating_sub(1) / (MARKS.len() - 1);
        let start = centre.saturating_sub(mark.len() / 2);
        for (j, ch) in mark.chars().enumerate() {
            if let Some(c) = row.get_mut(start + j) {
                *c = ch;
            }
        }
    }
    Line::from(Span::styled(
        row.into_iter().collect::<String>(),
        Style::new().fg(CABINET),
    ))
}

/// `text` cut to `width` characters, with `…` if it was cut.
fn fit(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(width.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// `[██████░░░░]` for a `0.0..=1.0` volume.
fn gauge(volume: f32) -> String {
    format!("[{}]", meter_cells(volume, GAUGE_CELLS))
}

/// `cells` blocks, filled in proportion to `volume`.
fn meter_cells(volume: f32, cells: usize) -> String {
    let filled = (volume.clamp(0.0, 1.0) * cells as f32).round() as usize;
    format!("{}{}", "█".repeat(filled), "░".repeat(cells - filled))
}

/// Gently dancing equalizer bars, scaled by the stream's loudness.
fn vu_bars(level: f32, tick: u64) -> String {
    const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let level = level.clamp(0.0, 1.0).max(0.15);
    let t = tick as f32 * 0.55;
    (0..VU_BARS)
        .map(|i| {
            let x = i as f32;
            // A fixed hump across the bars, rippled by two slow waves.
            let hump = 1.0 - ((x - VU_BARS as f32 / 2.0) / VU_BARS as f32).abs();
            let wave = 0.5 + 0.3 * (t + x * 1.3).sin() + 0.2 * (t * 1.7 - x * 0.7).sin();
            let h = (level * hump * wave * 1.6).clamp(0.0, 1.0);
            GLYPHS[((h * (GLYPHS.len() - 1) as f32).round() as usize).min(GLYPHS.len() - 1)]
        })
        .collect()
}

/// The status word and its colour for the active stream.
fn status_badge(status: &AudioStatus) -> (String, Color) {
    if let DeviceState::Unavailable(why) = &status.device {
        return (format!("✖ NO SOUND: {why}"), Color::LightRed);
    }
    match &status.radio {
        RadioState::Live => ("● LIVE".into(), Color::LightGreen),
        RadioState::Connecting | RadioState::Buffering => ("◌ BUFFERING".into(), Color::Yellow),
        RadioState::Stopped => ("■ STOPPED".into(), Color::White),
        RadioState::Error(err) => (format!("✖ {err}"), Color::LightRed),
    }
}

/// Everything the docked tuner and its badge show.
pub struct MiniTuner<'a> {
    pub tuner: &'a RadioTuner,
    pub status: &'a AudioStatus,
    pub config: &'a SimulationConfig,
    pub tick: u64,
}

impl MiniTuner<'_> {
    /// The playing station if the radio is on, else the one on the dial.
    fn station(&self) -> Option<&RadioStation> {
        self.status
            .station_id
            .as_deref()
            .filter(|_| self.status.radio_on())
            .and_then(|id| self.tuner.catalog.get(id))
            .or_else(|| self.tuner.selected())
    }

    fn band(&self) -> &'static str {
        self.station()
            .map_or(self.tuner.band, |s| s.category)
            .band()
    }

    fn state(&self) -> (&'static str, Color) {
        if matches!(self.status.device, DeviceState::Unavailable(_)) {
            return ("■ OFF", Color::LightRed);
        }
        match self.status.radio {
            RadioState::Live => ("● LIVE", Color::LightGreen),
            RadioState::Connecting | RadioState::Buffering => ("◌ BUF", Color::Yellow),
            RadioState::Stopped => ("■ OFF", Color::White),
            RadioState::Error(_) => ("■ OFF", Color::LightRed),
        }
    }

    /// Band tag, frequency (or station name) and status.
    fn tuning(&self) -> Vec<Span<'static>> {
        let label = self
            .station()
            .map_or("--", |s| s.frequency_label.as_deref().unwrap_or(&s.name));
        let (state, color) = self.state();
        vec![
            Span::styled(
                format!("[{}]", self.band()),
                Style::new().fg(Color::Black).bg(CABINET).bold(),
            ),
            Span::styled(
                format!(" {} ", fit(label, DOCK_NAME)),
                Style::new().fg(NEEDLE).bold(),
            ),
            Span::styled(state, Style::new().fg(color).bold()),
        ]
    }

    /// VU bars (blank unless audibly playing) and volume.
    fn levels(&self) -> Vec<Span<'static>> {
        let playing = self.config.audio_enabled && self.state().0 == "● LIVE";
        let bars: String = if playing {
            // Every other bar of the full-size visualizer.
            vu_bars(self.status.level, self.tick)
                .chars()
                .step_by(2)
                .take(DOCK_VU_BARS)
                .collect()
        } else {
            "▁".repeat(DOCK_VU_BARS)
        };
        let volume = self.config.radio_volume;
        let mut spans = vec![
            Span::styled(bars, Style::new().fg(Color::LightGreen)),
            Span::styled(" VOL ", Style::new().fg(CABINET).bold()),
        ];
        if self.config.audio_enabled {
            spans.push(Span::styled(
                meter_cells(volume, DOCK_GAUGE_CELLS),
                Style::new().fg(Color::LightGreen),
            ));
            spans.push(Span::styled(
                format!(" {:.0}%", volume * 100.0),
                Style::new().fg(Color::White).bold(),
            ));
        } else {
            spans.push(Span::styled(
                "MUTED",
                Style::new().fg(Color::Black).bg(Color::LightRed).bold(),
            ));
        }
        spans
    }

    /// Columns the docked tuner needs when given `rows` rows.
    pub fn width(rows: u16) -> u16 {
        if rows >= 2 {
            DOCK_WIDTH
        } else {
            DOCK_WIDTH_ONE_ROW
        }
    }

    /// Draw the docked tuner into `area`: a divider, then one or two rows.
    pub fn render(&self, area: Rect, buf: &mut Buffer) {
        let rows = if area.height >= 2 {
            // The second row has room to spare for the station key.
            let mut levels = self.levels();
            levels.extend([
                Span::styled("  n", Style::new().fg(Color::Cyan).bold()),
                Span::styled(" next", Style::new().fg(Color::Gray)),
            ]);
            vec![self.tuning(), levels]
        } else {
            vec![[self.tuning(), vec![Span::raw(" ")], self.levels()].concat()]
        };
        let lines: Vec<Line> = rows
            .into_iter()
            .map(|mut spans| {
                spans.insert(0, Span::styled("┃ ", Style::new().fg(CABINET).bold()));
                Line::from(spans)
            })
            .collect();
        Paragraph::new(lines).render(area, buf);
    }

    /// The widest one-line badge that fits in `width` columns, if any.
    pub fn badge(&self, width: u16) -> Option<Line<'static>> {
        let (state, color) = self.state();
        let volume = if self.config.audio_enabled {
            format!("{:.0}%", self.config.radio_volume * 100.0)
        } else {
            "MUTED".to_string()
        };
        [
            format!(" ♪ {} {state} {volume} ", self.band()),
            format!(" ♪ {state} "),
        ]
        .into_iter()
        .map(|text| Line::styled(text, Style::new().fg(color).bold()))
        .find(|line| line.width() <= usize::from(width))
    }
}

fn on_off(label: &str, on: bool) -> Vec<Span<'static>> {
    vec![
        Span::styled(format!("{label} "), Style::new().fg(Color::White)),
        if on {
            Span::styled("ON", Style::new().fg(Color::LightGreen).bold())
        } else {
            Span::styled("OFF", Style::new().fg(Color::LightRed).bold())
        },
        Span::raw("   "),
    ]
}

/// Draw the tuner centred over `area`.
pub fn draw_radio(
    frame: &mut Frame,
    area: Rect,
    tuner: &RadioTuner,
    status: &AudioStatus,
    config: &SimulationConfig,
    tick: u64,
) {
    let width = WIDTH.min(area.width);
    let inner_w = usize::from(width.saturating_sub(2));
    let text_w = inner_w.saturating_sub(2);
    let pad = || Span::raw(" ");
    let white = Style::new().fg(Color::White);
    let key = Style::new()
        .fg(Color::LightCyan)
        .add_modifier(Modifier::BOLD);

    // The band switch.
    let mut bands = vec![
        pad(),
        Span::styled("BAND ", Style::new().fg(CABINET).bold()),
    ];
    for category in RadioCategory::ALL {
        if category == tuner.band {
            bands.push(Span::styled(
                format!("[ {} ]", category.band()),
                Style::new().fg(Color::Black).bg(CABINET).bold(),
            ));
        } else {
            bands.push(Span::styled(format!("  {}  ", category.band()), white));
        }
    }

    // The dial.
    let stations = tuner.stations();
    let selected = tuner.index.min(stations.len().saturating_sub(1));
    let playing_here = status
        .radio_on()
        .then(|| {
            stations
                .iter()
                .position(|s| Some(&s.id) == status.station_id.as_ref())
        })
        .flatten();
    let dial_w = inner_w.saturating_sub(2);
    let mut lines = vec![
        Line::from(bands),
        Line::default(),
        Line::from(vec![pad(), scale_line(dial_w).spans[0].clone()]),
    ];
    let mut dial = dial_line(dial_w, stations.len(), selected, playing_here);
    dial.spans.insert(0, pad());
    lines.push(dial);

    // The frequency under the needle.
    let station = tuner.selected();
    let freq = station
        .and_then(|s| s.frequency_label.clone())
        .unwrap_or_else(|| format!("CH {}", selected + 1));
    let needle_x = 1 + 1 + dial_pos(selected, stations.len().max(1), dial_w.saturating_sub(2));
    let freq_x = needle_x
        .saturating_sub(freq.chars().count() / 2)
        .min(inner_w.saturating_sub(freq.chars().count()));
    lines.push(Line::from(vec![
        Span::raw(" ".repeat(freq_x)),
        Span::styled(freq, Style::new().fg(NEEDLE).bold()),
    ]));
    lines.push(Line::default());

    // The readout.
    match station {
        Some(station) => {
            lines.push(Line::from(vec![
                pad(),
                Span::styled(
                    fit(&station.name, text_w),
                    Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
                ),
            ]));
            lines.push(Line::from(vec![
                pad(),
                Span::styled(
                    format!(
                        "{} · {} of {}",
                        station.category.label(),
                        selected + 1,
                        stations.len()
                    ),
                    Style::new().fg(Color::LightCyan),
                ),
            ]));
        }
        None => {
            lines.push(Line::from(vec![
                pad(),
                Span::styled("No stations on this band", white.bold()),
            ]));
            lines.push(Line::from(vec![
                pad(),
                Span::styled("Add some in radio.toml", Style::new().fg(Color::LightCyan)),
            ]));
        }
    }

    // Status of the active stream, for the station under the needle or
    // whichever one is actually playing.
    let on_dial = station.is_some_and(|s| Some(&s.id) == status.station_id.as_ref());
    let device_down = matches!(status.device, DeviceState::Unavailable(_));
    let status_line = if on_dial || device_down || status.station_id.is_none() {
        let (badge, color) = status_badge(status);
        let mut spans = vec![
            pad(),
            Span::styled(
                fit(&badge, text_w),
                Style::new().fg(color).add_modifier(Modifier::BOLD),
            ),
        ];
        if status.radio == RadioState::Live && !device_down {
            spans.push(Span::raw("   "));
            spans.push(Span::styled(
                vu_bars(status.level, tick),
                Style::new().fg(Color::LightGreen),
            ));
        }
        Line::from(spans)
    } else {
        let name = status.station_name.as_deref().unwrap_or("?");
        let (badge, color) = status_badge(status);
        Line::from(vec![
            pad(),
            Span::styled("♪ ", Style::new().fg(Color::LightGreen).bold()),
            Span::styled(fit(name, text_w.saturating_sub(16)), white),
            Span::raw("  "),
            Span::styled(
                badge.split(':').next().unwrap_or_default().to_string(),
                Style::new().fg(color).bold(),
            ),
        ])
    };
    lines.push(status_line);
    lines.push(Line::default());

    // Volume and switches.
    let mut controls = vec![
        pad(),
        Span::styled("VOL ", Style::new().fg(CABINET).bold()),
        Span::styled(
            gauge(config.radio_volume),
            Style::new().fg(Color::LightGreen),
        ),
        Span::styled(
            format!(" {:>3.0}%   ", config.radio_volume * 100.0),
            white.bold(),
        ),
    ];
    controls.extend(on_off("BUBBLES", config.bubbler_sfx_enabled));
    if config.audio_enabled {
        controls.extend(on_off("SFX", config.sfx_enabled));
    } else {
        controls.push(Span::styled(
            "MUTED",
            Style::new().fg(Color::Black).bg(Color::LightRed).bold(),
        ));
    }
    lines.push(Line::from(controls));
    lines.push(Line::default());

    let hint =
        |k: &'static str, what: &'static str| [Span::styled(k, key), Span::styled(what, white)];
    lines.push(Line::from(
        [
            vec![pad()],
            hint("←→", " band  ").to_vec(),
            hint("↑↓", " tune  ").to_vec(),
            hint("Enter", " play/stop  ").to_vec(),
            hint("+/-", " volume").to_vec(),
        ]
        .concat(),
    ));
    lines.push(Line::from(
        [
            vec![pad()],
            hint("b", " bubbles  ").to_vec(),
            hint("m", " mute all  ").to_vec(),
            hint(
                "d",
                if config.tuner_docked {
                    " undock  "
                } else {
                    " dock  "
                },
            )
            .to_vec(),
            hint("Esc", " close (keeps playing)").to_vec(),
        ]
        .concat(),
    ));

    let height = (lines.len() as u16 + 2).min(area.height);
    let rect = super::centered(area, width, height);
    if rect.width < 4 || rect.height < 3 {
        return;
    }
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Double)
                .border_style(Style::new().fg(CABINET).add_modifier(Modifier::BOLD))
                .title(Line::from(Span::styled(
                    " ♪ termquarium radio ",
                    Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
                )))
                .title_alignment(Alignment::Center),
        ),
        rect,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dial_marks_every_station_and_the_needle() {
        let line = dial_line(30, 4, 2, Some(0));
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(text.chars().count(), 30);
        assert!(text.starts_with('|') && text.ends_with('|'));
        assert_eq!(text.matches('▲').count(), 1);
        assert_eq!(text.matches('♪').count(), 1);
        assert_eq!(text.matches('·').count(), 2);
        // Moving the needle moves the ▲.
        let other: String = dial_line(30, 4, 3, None)
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert_ne!(text.find('▲'), other.find('▲'));
        // Degenerate dials don't panic.
        dial_line(0, 0, 0, None);
        dial_line(2, 5, 9, Some(9));
    }

    #[test]
    fn tuner_steps_wrap_and_bands_reset() {
        let mut tuner = RadioTuner::default();
        let n = tuner.stations().len();
        assert!(n >= 2);
        assert!(tuner.step(-1));
        assert_eq!(tuner.index, n - 1);
        assert!(tuner.step(1));
        assert_eq!(tuner.index, 0);
        tuner.step(1);
        tuner.switch_band(true);
        assert_eq!(tuner.band, RadioCategory::Ambient);
        assert_eq!(tuner.index, 0);
        assert!(tuner.select_id("nightride_fm"));
        assert_eq!(tuner.band, RadioCategory::SynthRetro);
        assert_eq!(tuner.selected().unwrap().id, "nightride_fm");
        assert!(!tuner.select_id("no_such_station"));
    }

    #[test]
    fn cycling_visits_every_station_across_bands() {
        let mut tuner = RadioTuner::default();
        let total: usize = RadioCategory::ALL
            .into_iter()
            .map(|band| tuner.catalog.band(band).len())
            .sum();
        let first = tuner.selected().unwrap().id.clone();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..total {
            seen.insert(tuner.cycle_station(true).unwrap().id.clone());
        }
        assert_eq!(seen.len(), total);
        assert_eq!(tuner.selected().unwrap().id, first);
        // Backwards from the first station wraps to the last band.
        let last = tuner.cycle_station(false).unwrap().id.clone();
        assert_eq!(tuner.band, RadioCategory::SynthRetro);
        assert_ne!(last, first);
        assert_eq!(tuner.cycle_station(true).unwrap().id, first);

        tuner.catalog = RadioCatalog::builtin();
        tuner.index = usize::MAX;
        assert!(tuner.cycle_station(true).is_some());
    }

    #[test]
    fn gauge_and_bars_have_fixed_widths() {
        assert_eq!(gauge(0.6), "[██████░░░░]");
        assert_eq!(gauge(2.0), "[██████████]");
        for tick in 0..50 {
            assert_eq!(vu_bars(0.7, tick).chars().count(), VU_BARS);
        }
        assert_ne!(vu_bars(0.8, 1), vu_bars(0.8, 9), "bars should move");
    }
}
