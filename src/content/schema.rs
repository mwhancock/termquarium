//! Schema for data-driven content: fish and invertebrate species, plants and
//! decorations.
//!
//! Every definition is plain data that round-trips through TOML. Only `id`,
//! `name` and the art are required; everything else has a sensible default so
//! custom content can stay short. Unknown keys are rejected so a typo such as
//! `lifspan_hours` is reported instead of silently ignored.
//!
//! Units: time in in-game hours, speeds in cells per second, stats on a
//! 0–100 scale unless a field says otherwise.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

// ── Shared building blocks ──────────────────────────────────────────────────

/// A colour: one of the 16 terminal colours by name, `default` for the
/// terminal's own foreground, or `#rrggbb`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ColorSpec {
    Named(NamedColor),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedColor {
    Default,
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    Gray,
    DarkGray,
    LightRed,
    LightGreen,
    LightYellow,
    LightBlue,
    LightMagenta,
    LightCyan,
    White,
}

impl NamedColor {
    const ALL: [(NamedColor, &'static str); 17] = [
        (NamedColor::Default, "default"),
        (NamedColor::Black, "black"),
        (NamedColor::Red, "red"),
        (NamedColor::Green, "green"),
        (NamedColor::Yellow, "yellow"),
        (NamedColor::Blue, "blue"),
        (NamedColor::Magenta, "magenta"),
        (NamedColor::Cyan, "cyan"),
        (NamedColor::Gray, "gray"),
        (NamedColor::DarkGray, "dark_gray"),
        (NamedColor::LightRed, "light_red"),
        (NamedColor::LightGreen, "light_green"),
        (NamedColor::LightYellow, "light_yellow"),
        (NamedColor::LightBlue, "light_blue"),
        (NamedColor::LightMagenta, "light_magenta"),
        (NamedColor::LightCyan, "light_cyan"),
        (NamedColor::White, "white"),
    ];

    pub fn as_str(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(c, _)| *c == self)
            .map(|(_, s)| *s)
            .unwrap_or("default")
    }
}

impl Default for ColorSpec {
    fn default() -> Self {
        ColorSpec::Named(NamedColor::White)
    }
}

impl TryFrom<String> for ColorSpec {
    type Error = String;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl std::str::FromStr for ColorSpec {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        if let Some(hex) = s.strip_prefix('#') {
            let channel = |i: usize| {
                hex.get(i..i + 2)
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            };
            return match (hex.len(), channel(0), channel(2), channel(4)) {
                (6, Some(r), Some(g), Some(b)) => Ok(ColorSpec::Rgb(r, g, b)),
                _ => Err(format!("invalid colour `{s}`: expected `#rrggbb`")),
            };
        }
        let key = s.to_ascii_lowercase().replace([' ', '-'], "_");
        let key = match key.as_str() {
            "grey" => "gray",
            "dark_grey" => "dark_gray",
            other => other,
        };
        NamedColor::ALL
            .iter()
            .find(|(_, name)| *name == key)
            .map(|(c, _)| ColorSpec::Named(*c))
            .ok_or_else(|| {
                let names: Vec<_> = NamedColor::ALL.iter().map(|(_, n)| *n).collect();
                format!(
                    "unknown colour `{s}`: expected `#rrggbb` or one of {}",
                    names.join(", ")
                )
            })
    }
}

impl fmt::Display for ColorSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ColorSpec::Named(c) => f.write_str(c.as_str()),
            ColorSpec::Rgb(r, g, b) => write!(f, "#{r:02x}{g:02x}{b:02x}"),
        }
    }
}

impl From<ColorSpec> for String {
    fn from(c: ColorSpec) -> String {
        c.to_string()
    }
}

/// An inclusive `min..=max` range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounds<T> {
    pub min: T,
    pub max: T,
}

impl<T> Bounds<T> {
    pub const fn new(min: T, max: T) -> Self {
        Self { min, max }
    }
}

/// A cell offset within a sprite, measured from its top-left corner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: u16,
    pub y: u16,
}

/// A named point on a sprite, such as where bubbles rise from or where a
/// plant can root on a piece of driftwood.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnchorPoint {
    pub name: String,
    pub x: u16,
    pub y: u16,
}

/// Multi-line ASCII art with optional animation and per-cell colouring.
///
/// Art is drawn facing right. A space is transparent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sprite {
    /// Animation frames; each frame is a list of lines, top to bottom. All
    /// frames must have the same number of lines.
    pub frames: Vec<Vec<String>>,
    /// Simulation ticks each frame is shown for.
    #[serde(default = "default_frame_ticks")]
    pub frame_ticks: u32,
    /// The cell that sits on the entity's position (e.g. the bottom-centre of
    /// a castle, so it stands on the substrate).
    #[serde(default)]
    pub anchor: Point,
    /// Colour for any cell the mask does not override.
    #[serde(default)]
    pub color: ColorSpec,
    /// Single-character keys used by `mask`, mapped to colours.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub palette: BTreeMap<String, ColorSpec>,
    /// Colour mask laid over every frame, one line per art line. Each
    /// character is a `palette` key; a space keeps `color`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mask: Vec<String>,
    /// Whether the art may be mirrored when facing left. Turn this off for
    /// art that only makes sense one way round (e.g. text).
    #[serde(default = "default_true")]
    pub mirror: bool,
}

fn default_frame_ticks() -> u32 {
    5
}

fn default_true() -> bool {
    true
}

impl Sprite {
    /// Number of lines in each frame.
    pub fn height(&self) -> usize {
        self.frames.first().map_or(0, Vec::len)
    }

    /// Widest line across all frames, in characters.
    pub fn width(&self) -> usize {
        self.frames
            .iter()
            .flatten()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0)
    }
}

/// Vertical band of the tank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Zone {
    /// The top row of water.
    Surface,
    Upper,
    Middle,
    Lower,
    /// Just above or on the substrate.
    Bottom,
}

// ── Species ─────────────────────────────────────────────────────────────────

/// A fish or invertebrate species.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FishSpeciesDef {
    /// Unique, stable identifier (`[a-z0-9_-]`). A custom definition with the
    /// same id as a built-in one replaces it.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub class: SpeciesClass,
    pub sprite: Sprite,
    #[serde(default)]
    pub movement: MovementDef,
    #[serde(default)]
    pub behavior: BehaviorFlags,
    /// What it eats.
    #[serde(default = "default_diet")]
    pub diet: Vec<Food>,
    /// How much tank cleaning it does. All zero for most fish.
    #[serde(default)]
    pub cleaning: CleaningDef,
    #[serde(default)]
    pub stats: SpeciesStats,
    #[serde(default)]
    pub breeding: BreedingDef,
    /// Relative chance of this species being offered or spawned.
    #[serde(default = "default_spawn_weight")]
    pub spawn_weight: f32,
    /// Most of this species allowed in one tank; `0` means no limit.
    #[serde(default)]
    pub max_population: u16,
}

fn default_diet() -> Vec<Food> {
    vec![Food::Flakes]
}

fn default_spawn_weight() -> f32 {
    1.0
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeciesClass {
    #[default]
    Fish,
    /// Snails, shrimp, crabs and the like. Not counted as fish for schooling
    /// or predation, and unaffected by fish-only diseases.
    Invertebrate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementDef {
    #[serde(default)]
    pub style: MovementStyle,
    /// Cruising speed in cells per second.
    #[serde(default = "default_speed")]
    pub speed: f32,
    /// Bands it prefers to stay in. Empty means anywhere.
    #[serde(default)]
    pub zones: Vec<Zone>,
}

fn default_speed() -> f32 {
    2.0
}

impl Default for MovementDef {
    fn default() -> Self {
        Self {
            style: MovementStyle::default(),
            speed: default_speed(),
            zones: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementStyle {
    /// Steady cruising with gentle turns.
    #[default]
    Swim,
    /// Bursts of speed followed by pauses.
    Dart,
    /// Slow, stately movement with long straight runs.
    Glide,
    /// Holds position, drifting slightly.
    Hover,
    /// Moves along a surface: the substrate, decorations, or the glass if
    /// `climbs_glass` is set. Snails and crabs.
    Crawl,
}

/// Behaviour switches. All off by default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BehaviorFlags {
    /// Swims with others of its species.
    pub schooling: bool,
    /// Active at night, rests by day.
    pub nocturnal: bool,
    /// Hunts smaller fish when the simulation allows predation.
    pub predator: bool,
    /// Can crawl up the tank glass (snails).
    pub climbs_glass: bool,
    /// Moves along the substrate in short bursts, with the occasional small
    /// upward hop (shrimp).
    pub scuttles: bool,
    /// Digs into the substrate (some loaches, crabs).
    pub burrows: bool,
    /// Seeks out decoration shelter when stressed.
    pub hides: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Food {
    Flakes,
    Pellets,
    Algae,
    /// Leftover food and other detritus.
    Waste,
    Plants,
    /// Other, smaller fish. Only meaningful for predators.
    Fish,
}

/// Cleaner behaviour: how much algae and waste one adult removes per hour,
/// in water-quality points.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CleaningDef {
    pub algae_per_hour: f32,
    pub waste_per_hour: f32,
}

impl CleaningDef {
    pub fn is_cleaner(&self) -> bool {
        self.algae_per_hour > 0.0 || self.waste_per_hour > 0.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpeciesStats {
    pub lifespan_hours: f32,
    /// Age at which it can breed and reaches full size.
    pub maturity_hours: f32,
    /// Hunger gained per hour, 0–100 scale (100 = starving).
    pub hunger_per_hour: f32,
    /// Waste produced per hour, in water-quality points.
    pub waste_per_hour: f32,
    /// Comfortable temperature range in °C.
    pub temperature: Bounds<f32>,
    /// Below this water quality it becomes stressed.
    pub min_water_quality: f32,
    /// 0 (catches everything) to 1 (never sick).
    pub sickness_resistance: f32,
}

impl Default for SpeciesStats {
    fn default() -> Self {
        Self {
            lifespan_hours: 720.0,
            maturity_hours: 72.0,
            hunger_per_hour: 4.0,
            waste_per_hour: 0.5,
            temperature: Bounds::new(22.0, 28.0),
            min_water_quality: 40.0,
            sickness_resistance: 0.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BreedingDef {
    pub enabled: bool,
    /// Chance per hour that a mature, healthy pair breeds.
    pub chance_per_hour: f32,
    /// Hours before the same adult can breed again.
    pub cooldown_hours: f32,
    /// Offspring per successful breeding.
    pub brood_size: Bounds<u16>,
    /// Whether this species requires a flat stone or broad-leaf plant surface
    /// to lay eggs on (e.g. Angelfish).
    pub needs_egg_surface: bool,
}

impl Default for BreedingDef {
    fn default() -> Self {
        Self {
            enabled: true,
            chance_per_hour: 0.02,
            cooldown_hours: 48.0,
            brood_size: Bounds::new(1, 3),
            needs_egg_surface: false,
        }
    }
}

// ── Plants ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlantSpeciesDef {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub art: PlantArt,
    #[serde(default)]
    pub placement: PlantPlacement,
    #[serde(default)]
    pub growth: PlantGrowth,
    #[serde(default)]
    pub effects: PlantEffects,
    #[serde(default = "default_spawn_weight")]
    pub spawn_weight: f32,
}

/// How a plant is drawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "style", rename_all = "snake_case")]
pub enum PlantArt {
    /// A column of swaying segments that grows upward one segment at a time.
    Segmented(SegmentedArt),
    /// A fixed sprite per growth stage, from seedling to fully grown.
    Staged(StagedArt),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentedArt {
    /// Glyphs a segment cycles through as it sways, e.g. `["(", ")"]`.
    pub sway: Vec<char>,
    /// Glyph for the top segment, if different.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip: Option<char>,
    #[serde(default)]
    pub color: ColorSpec,
    /// Height in segments: planted at `min`, grows to at most `max`.
    pub height: Bounds<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedArt {
    pub stages: Vec<Sprite>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlantPlacement {
    /// Rooted in the substrate.
    #[default]
    Rooted,
    /// Floats on the surface.
    Floating,
    /// Grows on a decoration's `plant` anchor point.
    Attached,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlantGrowth {
    /// Segments (or stages) gained per hour under good conditions.
    pub growth_per_hour: f32,
    /// Chance per hour that a fully grown plant spreads a new one nearby.
    pub spread_chance_per_hour: f32,
    /// Hours before it dies back; `None` lives indefinitely.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lifespan_hours: Option<f32>,
    pub temperature: Bounds<f32>,
}

impl Default for PlantGrowth {
    fn default() -> Self {
        Self {
            growth_per_hour: 0.25,
            spread_chance_per_hour: 0.0,
            lifespan_hours: None,
            temperature: Bounds::new(20.0, 30.0),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlantEffects {
    /// Waste absorbed per hour when fully grown, in water-quality points.
    pub waste_absorption_per_hour: f32,
    /// Fraction (0–1) by which a fully grown plant slows algae growth.
    pub algae_suppression: f32,
    /// Whether fish with `plants` in their diet will graze on it.
    pub edible: bool,
    /// Whether broad blades serve as egg-laying surfaces (e.g. Amazon Sword).
    pub egg_surface: bool,
    /// Whether this low carpet plant shelters fry and baby shrimp on its own
    /// (e.g. Java Moss).
    pub shelters_fry: bool,
}

// ── Decorations ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecorationDef {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub sprite: Sprite,
    #[serde(default)]
    pub placement: DecorPlacement,
    /// Named points on the sprite. Recognised names: `bubbles` (where bubbles
    /// rise from), `plant` (where an attached plant can root) and `shelter`
    /// (where hiding fish rest).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<AnchorPoint>,
    #[serde(default)]
    pub stats: DecorStats,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DecorPlacement {
    pub zone: Zone,
    pub layer: Layer,
    /// Most of this decoration allowed in one tank; `0` means no limit.
    pub max_count: u16,
}

impl Default for DecorPlacement {
    fn default() -> Self {
        Self {
            zone: Zone::Bottom,
            layer: Layer::Background,
            max_count: 0,
        }
    }
}

/// Whether fish swim in front of or behind the decoration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    #[default]
    Background,
    Foreground,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DecorStats {
    /// Fish that can shelter in it at once.
    pub shelter_capacity: u16,
    /// Bubbles released per minute from the `bubbles` point.
    pub bubbles_per_minute: f32,
    /// Algae that builds up on it per hour, 0–100 scale, until cleaned.
    pub algae_buildup_per_hour: f32,
    /// Water-quality points added (or, if negative, removed) per hour.
    pub water_quality_per_hour: f32,
    /// pH shift per hour (e.g. negative for tannin-leaching driftwood).
    pub ph_per_hour: f32,
    /// Fraction (0–1) of stress reduced for shy fish sheltering nearby.
    pub stress_reduction: f32,
}
