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
    /// Optional climbing pose for species that cling to the side glass,
    /// drawn on the **left** glass heading **up**: the foot or belly hugs the
    /// left edge and the head points to the top. It is mirrored for the
    /// right glass. When omitted, a climber keeps its normal `frames` on the
    /// glass.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub climb_up_frames: Vec<Vec<String>>,
    /// Optional climbing pose heading **down** the left glass. When omitted,
    /// `climb_up_frames` are flipped top to bottom.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub climb_down_frames: Vec<Vec<String>>,
    /// Colour mask for the climbing frames, one line per climbing art line,
    /// using `palette` keys like `mask`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub climb_mask: Vec<String>,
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

    /// Whether it has a dedicated pose for clinging to the glass.
    pub fn has_climb_frames(&self) -> bool {
        !self.climb_up_frames.is_empty()
    }

    /// Lines in each climbing frame, or `0` without climbing art.
    pub fn climb_height(&self) -> usize {
        self.climb_up_frames.first().map_or(0, Vec::len)
    }

    /// The climbing-art cell that sits on the creature's position: the
    /// glass-side column, halfway down.
    pub fn climb_anchor(&self) -> Point {
        Point {
            x: 0,
            y: (self.climb_height().saturating_sub(1) / 2) as u16,
        }
    }

    /// Widest line across the climbing frames, in characters.
    pub fn climb_width(&self) -> usize {
        self.climb_up_frames
            .iter()
            .chain(&self.climb_down_frames)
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
///
/// Everything a species does in the tank comes from the trait tables below
/// (`movement`, `social`, `diet_profile`, `predation`, `breeding`); the
/// simulation never looks at a species' `id` to decide how it behaves.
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
    /// How it moves, where it swims, when it is active, and its everyday
    /// habits.
    #[serde(default)]
    pub movement: MovementDef,
    /// Schooling, pairing, territory and aggression.
    #[serde(default)]
    pub social: SocialDef,
    /// Which foods it eats and how well each suits it.
    #[serde(default)]
    pub diet_profile: DietProfile,
    /// Its size, and what (if anything) it hunts.
    #[serde(default)]
    pub predation: PredationDef,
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

// ── Movement ────────────────────────────────────────────────────────────────

/// `[species.movement]`: locomotion, depth preferences, daily rhythm and
/// everyday habits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MovementDef {
    /// How it gets about.
    pub locomotion_style: LocomotionStyle,
    /// Cruising speed in cells per second.
    pub speed: f32,
    /// `0.0`–`1.0`: how much individuals of the species differ in swim speed
    /// and agility (each fish is up to this share faster or slower than the
    /// species norm). `0` makes every fish identical.
    pub speed_variance: f32,
    /// Multiplier on its speed while dashing after a fright or when fleeing.
    /// `1` never dashes.
    pub dash_speed_multiplier: f32,
    /// How long a dash lasts, in seconds.
    pub dash_secs: f32,
    /// Seconds after a dash ends before it can dash again.
    pub dash_cooldown_secs: f32,
    /// Where in the tank it likes to be. Empty means anywhere.
    pub preferred_zones: Vec<SwimZone>,
    /// When it is awake. Inactive hours are spent resting.
    pub activity_cycle: ActivityCycle,
    /// Patrols the substrate nose-down, sifting it for sunken food.
    pub bottom_sifter: bool,
    /// Rests on rocks, driftwood, slate or broad leaves, often beside others
    /// of its kind.
    pub perch_on_hardscape: bool,
    /// Darts to the surface now and then for a gulp of air (labyrinth fish,
    /// corydoras and other facultative air-breathers).
    pub surface_air_gulper: bool,
    /// Mean simulation ticks between air gulps in clean, well-oxygenated
    /// water. Gulps come up to 11x as often as oxygen runs out.
    pub air_gulp_interval_ticks: u32,
    /// `0.0`–`1.0`: how readily it bolts for caves and plants when startled,
    /// stressed or near much larger fish. `0` never hides.
    pub shyness: f32,
    /// Stress (`0`–`100`) above which it swims frantically up and down the
    /// glass. Any glass surfer also reacts to sudden water changes and
    /// temperature swings. `0` never glass-surfs.
    pub stress_glass_surf_threshold: f32,
    /// Now and then rides and weaves through nearby bubble streams when
    /// content.
    pub plays_with_bubbles: bool,
    /// `0.0`–`1.0`: how keen a bubble player is. With bubbles in reach it
    /// is the chance of joining in during each ten seconds off cooldown.
    pub bubble_play_chance: f32,
    /// Invertebrates only: climbs plants and hardscape. Omitted: scuttlers
    /// (`bottom_hop`, `dart_and_hover`) do, crawlers don't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub climbs_structures: Option<bool>,
}

/// Default [`MovementDef::bubble_play_chance`].
pub const DEFAULT_BUBBLE_PLAY_CHANCE: f32 = 0.15;

fn default_speed() -> f32 {
    2.0
}

/// Default [`MovementDef::speed_variance`].
pub const DEFAULT_SPEED_VARIANCE: f32 = 0.12;
/// Default [`MovementDef::dash_speed_multiplier`].
pub const DEFAULT_DASH_SPEED_MULTIPLIER: f32 = 2.2;
/// Largest accepted [`MovementDef::dash_speed_multiplier`], which keeps a
/// dash from skipping across the tank in a single step.
pub const MAX_DASH_SPEED_MULTIPLIER: f32 = 4.0;
/// Default [`MovementDef::dash_secs`].
pub const DEFAULT_DASH_SECS: f32 = 1.6;
/// Default [`MovementDef::dash_cooldown_secs`].
pub const DEFAULT_DASH_COOLDOWN_SECS: f32 = 8.0;

/// About 50 minutes at 10 ticks per second.
pub const DEFAULT_AIR_GULP_INTERVAL_TICKS: u32 = 30_000;

impl Default for MovementDef {
    fn default() -> Self {
        Self {
            locomotion_style: LocomotionStyle::default(),
            speed: default_speed(),
            speed_variance: DEFAULT_SPEED_VARIANCE,
            dash_speed_multiplier: DEFAULT_DASH_SPEED_MULTIPLIER,
            dash_secs: DEFAULT_DASH_SECS,
            dash_cooldown_secs: DEFAULT_DASH_COOLDOWN_SECS,
            preferred_zones: Vec::new(),
            activity_cycle: ActivityCycle::default(),
            bottom_sifter: false,
            perch_on_hardscape: false,
            surface_air_gulper: false,
            air_gulp_interval_ticks: DEFAULT_AIR_GULP_INTERVAL_TICKS,
            shyness: 0.0,
            stress_glass_surf_threshold: 0.0,
            plays_with_bubbles: false,
            bubble_play_chance: DEFAULT_BUBBLE_PLAY_CHANCE,
            climbs_structures: None,
        }
    }
}

impl MovementDef {
    /// Whether it spends its life on or near the substrate (and so feels
    /// waste fouling the gravel).
    pub fn is_bottom_dweller(&self) -> bool {
        self.bottom_sifter || self.preferred_zones.contains(&SwimZone::Bottom)
    }

    /// Whether it climbs the tank glass.
    pub fn climbs_glass(&self) -> bool {
        self.preferred_zones.contains(&SwimZone::GlassWall)
    }

    /// Whether it glass-surfs at all.
    pub fn glass_surfs(&self) -> bool {
        self.stress_glass_surf_threshold > 0.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocomotionStyle {
    /// Steady cruising with gentle turns.
    #[default]
    Cruise,
    /// Slow, stately movement with long straight runs.
    Glide,
    /// Bursts of speed followed by brief hovering pauses.
    DartAndHover,
    /// A slow, sinuous wriggle (loaches, eels).
    Undulate,
    /// Hops along the substrate in short bursts (shrimp, gobies).
    BottomHop,
    /// Creeps over the glass, rocks and leaves (snails, suckermouths).
    WallAndSurfaceCling,
}

/// A part of the tank a species likes to be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwimZone {
    /// The top row of water.
    Surface,
    Upper,
    Middle,
    Lower,
    /// Just above or on the substrate.
    Bottom,
    /// On and around rocks, driftwood and other hardscape.
    HardscapeSurface,
    /// Along the side glass.
    GlassWall,
}

/// When a species is awake.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityCycle {
    /// Active while the tank lights are on; rests at night.
    #[default]
    Diurnal,
    /// Rests in caves or cover under bright light; active at dusk and night.
    Nocturnal,
    /// Busiest at dawn and dusk; rests more in full light and full dark.
    Crepuscular,
    /// Active around the clock.
    Cathemeral,
}

// ── Social ──────────────────────────────────────────────────────────────────

/// `[species.social]`: company, territory and aggression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SocialDef {
    pub social_mode: SocialMode,
    /// How far, in cells, it counts its own kind as company.
    pub school_radius: f32,
    /// Horizontal distance, in cells, within which a schooling or shoaling
    /// fish eases away from its own kind. The vertical distance scales with
    /// it in proportion to the sprite. Unset sizes both from the sprite;
    /// `0` turns separation off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separation_radius: Option<f32>,
    /// Below this many of its kind in the tank (itself included) it grows
    /// stressed. `0` or `1` means it is happy alone.
    pub min_comfort_group_size: u8,
    /// `0.0`–`1.0`. Territorial fish chase intruders off a claimed patch;
    /// group fish spar harmlessly with their own kind. Nesting parents
    /// defend a wider territory the higher it is.
    pub territorial_aggression: f32,
    /// Nips slow, long-finned tankmates when bored, crowded or underfed.
    pub fin_nipper: bool,
    /// Has long, trailing fins that fin-nippers go for.
    pub long_finned: bool,
}

impl Default for SocialDef {
    fn default() -> Self {
        Self {
            social_mode: SocialMode::default(),
            school_radius: 10.0,
            separation_radius: None,
            min_comfort_group_size: 0,
            territorial_aggression: 0.0,
            fin_nipper: false,
            long_finned: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocialMode {
    /// Keeps to itself.
    #[default]
    Solitary,
    /// Cruises and rests in a loose company of its own kind.
    LooseGroup,
    /// Swims in a tight school that matches heading.
    TightSchool,
    /// Pairs up for life and stays close to its mate.
    PairBonding,
    /// Lives alone on a claimed patch and chases intruders off it.
    TerritorialSolitary,
}

impl SocialMode {
    /// Whether it steers with others of its kind.
    pub fn flocks(self) -> bool {
        matches!(self, Self::LooseGroup | Self::TightSchool)
    }
}

// ── Diet ────────────────────────────────────────────────────────────────────

/// A food a species can eat, as written in `[species.diet_profile]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DietFood {
    /// Tropical flakes (feed key `1`).
    Flakes,
    /// Micro-pellets. Dropped with the flakes (feed key `1`).
    MicroPellets,
    /// Sinking wafers (feed key `2`).
    SinkingWafers,
    /// Frozen bloodworms (feed key `3`).
    Bloodworms,
    /// Algae and veggie wafers (feed key `4`).
    AlgaeWafers,
    /// Algae and biofilm grazed off the glass, rocks and gravel. Only eaten
    /// by species with `grazes_tank_algae`.
    BiofilmAlgae,
}

impl DietFood {
    pub const ALL: [DietFood; 6] = [
        DietFood::Flakes,
        DietFood::MicroPellets,
        DietFood::SinkingWafers,
        DietFood::Bloodworms,
        DietFood::AlgaeWafers,
        DietFood::BiofilmAlgae,
    ];

    /// The food the player drops that this is, or `None` for algae grazed
    /// in the tank.
    pub fn dropped(self) -> Option<FoodKind> {
        match self {
            Self::Flakes | Self::MicroPellets => Some(FoodKind::Flakes),
            Self::SinkingWafers => Some(FoodKind::Wafers),
            Self::Bloodworms => Some(FoodKind::Bloodworms),
            Self::AlgaeWafers => Some(FoodKind::Veggie),
            Self::BiofilmAlgae => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flakes => "flakes",
            Self::MicroPellets => "micro_pellets",
            Self::SinkingWafers => "sinking_wafers",
            Self::Bloodworms => "bloodworms",
            Self::AlgaeWafers => "algae_wafers",
            Self::BiofilmAlgae => "biofilm_algae",
        }
    }
}

/// A food the player can drop into the tank.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoodKind {
    /// Tropical flakes and micro-pellets: float briefly, then drift down
    /// slowly through midwater. The everyday staple for most fish.
    #[default]
    Flakes,
    /// Sinking wafers: drop straight to the substrate and dissolve slowly.
    /// The staple for bottom-feeders, snails and shrimp.
    Wafers,
    /// Frozen bloodworms and brine shrimp: a high-protein treat that drifts
    /// down through midwater. Conditions fish for breeding and brightens
    /// their colours, but rots quickly.
    Bloodworms,
    /// Blanched vegetables and algae wafers: sink to the bottom. Greens for
    /// grazers and a supplement for omnivores.
    Veggie,
}

impl FoodKind {
    /// Every food, in feed-selector order (keys `1` to `4`).
    pub const ALL: [FoodKind; 4] = [
        FoodKind::Flakes,
        FoodKind::Wafers,
        FoodKind::Bloodworms,
        FoodKind::Veggie,
    ];

    /// Full name, as shown in the feed selector.
    pub fn name(self) -> &'static str {
        match self {
            Self::Flakes => "Tropical Flakes",
            Self::Wafers => "Sinking Cory Wafers",
            Self::Bloodworms => "Frozen Bloodworms",
            Self::Veggie => "Veggie Wafers",
        }
    }

    /// A one-word name for the HUD.
    pub fn short_name(self) -> &'static str {
        match self {
            Self::Flakes => "Flakes",
            Self::Wafers => "Wafers",
            Self::Bloodworms => "Bloodworms",
            Self::Veggie => "Veggie",
        }
    }

    /// The number key (`1`–`4`) that selects this food.
    pub fn key(self) -> char {
        match self {
            Self::Flakes => '1',
            Self::Wafers => '2',
            Self::Bloodworms => '3',
            Self::Veggie => '4',
        }
    }

    /// The food selected by number key `key`, if any.
    pub fn from_key(key: char) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// The next (or previous) food in selector order, wrapping around.
    pub fn cycle(self, forward: bool) -> Self {
        let n = Self::ALL.len();
        let i = Self::ALL.iter().position(|&k| k == self).unwrap_or(0);
        let next = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        Self::ALL[next]
    }

    /// Whether this food counts as a high-protein treat.
    pub fn is_protein(self) -> bool {
        self == Self::Bloodworms
    }
}

/// How well a food suits a species.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoodFit {
    /// An everyday food it thrives on.
    Staple,
    /// A healthy occasional extra: protein or greens.
    Supplement,
    /// Eaten when hungry, but with less benefit than its proper food.
    Tolerated,
}

/// `[species.diet_profile]`: which foods a species eats. A food in none of
/// the lists is ignored.
///
/// With no table at all a species gets [`DietProfile::default`]: a
/// flake-eating community fish. Inside a table, `staple_foods` defaults to
/// `["flakes"]` and the other lists to empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DietProfile {
    /// Everyday foods it thrives on.
    #[serde(default = "default_staples")]
    pub staple_foods: Vec<DietFood>,
    /// Occasional extras that round out its diet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supplemental_foods: Vec<DietFood>,
    /// Foods it eats only when properly hungry, for less benefit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tolerated_foods: Vec<DietFood>,
    /// Grazes algae off the glass, rocks and gravel (snails, otocinclus,
    /// plecos), cleaning the tank as it feeds.
    #[serde(default)]
    pub grazes_tank_algae: bool,
    /// Picks through settled waste and detritus for scraps (shrimp).
    #[serde(default)]
    pub scavenges_detritus: bool,
}

fn default_staples() -> Vec<DietFood> {
    vec![DietFood::Flakes]
}

impl Default for DietProfile {
    fn default() -> Self {
        Self {
            staple_foods: vec![DietFood::Flakes, DietFood::MicroPellets],
            supplemental_foods: vec![DietFood::Bloodworms, DietFood::AlgaeWafers],
            tolerated_foods: vec![DietFood::SinkingWafers],
            grazes_tank_algae: false,
            scavenges_detritus: false,
        }
    }
}

impl DietProfile {
    /// How well `food` suits this diet, or `None` if it isn't eaten at all.
    /// A food listed twice counts as its best fit.
    pub fn fit_of(&self, food: DietFood) -> Option<FoodFit> {
        if self.staple_foods.contains(&food) {
            Some(FoodFit::Staple)
        } else if self.supplemental_foods.contains(&food) {
            Some(FoodFit::Supplement)
        } else if self.tolerated_foods.contains(&food) {
            Some(FoodFit::Tolerated)
        } else {
            None
        }
    }

    /// How well a dropped food suits this diet, or `None` if it won't eat
    /// it. Flakes and micro-pellets drop together, so the better of the two
    /// counts.
    pub fn food_fit(&self, kind: FoodKind) -> Option<FoodFit> {
        DietFood::ALL
            .into_iter()
            .filter(|f| f.dropped() == Some(kind))
            .filter_map(|f| self.fit_of(f))
            .min_by_key(|fit| match fit {
                FoodFit::Staple => 0,
                FoodFit::Supplement => 1,
                FoodFit::Tolerated => 2,
            })
    }

    /// How well grazed tank algae suits it, or `None` if it doesn't graze.
    /// A grazer that doesn't list `biofilm_algae` treats it as a supplement.
    pub fn grazing_fit(&self) -> Option<FoodFit> {
        self.grazes_tank_algae.then(|| {
            self.fit_of(DietFood::BiofilmAlgae)
                .unwrap_or(FoodFit::Supplement)
        })
    }

    /// Every food named in any list, with the list it is in.
    pub fn listed(&self) -> impl Iterator<Item = (&'static str, DietFood)> + '_ {
        [
            ("staple_foods", &self.staple_foods),
            ("supplemental_foods", &self.supplemental_foods),
            ("tolerated_foods", &self.tolerated_foods),
        ]
        .into_iter()
        .flat_map(|(name, list)| list.iter().map(move |&f| (name, f)))
    }
}

impl FishSpeciesDef {
    /// How well a dropped food suits this species, or `None` if it won't eat
    /// it.
    pub fn food_fit(&self, kind: FoodKind) -> Option<FoodFit> {
        self.diet_profile.food_fit(kind)
    }
}

// ── Predation ───────────────────────────────────────────────────────────────

/// `[species.predation]`: body size and hunting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PredationDef {
    /// How big an adult is. Decides what it can swallow, and which fish
    /// count as big and scary to shy tankmates.
    pub size_class: SizeClass,
    pub predation_style: PredationStyle,
    /// Hunger (`0`–`100`) above which it goes after prey.
    pub predation_hunger_threshold: f32,
    /// How far, in cells, it spots prey.
    pub predation_radius: f32,
}

impl Default for PredationDef {
    fn default() -> Self {
        Self {
            size_class: SizeClass::default(),
            predation_style: PredationStyle::default(),
            predation_hunger_threshold: 70.0,
            predation_radius: 8.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeClass {
    /// Neon tetras, cherry shrimp: under ~3 cm.
    Tiny,
    /// Guppies, corydoras, nerites: ~3–6 cm.
    #[default]
    Small,
    /// Angelfish, gouramis, mystery snails: ~6–15 cm.
    Medium,
    /// Plecos, oscars: over ~15 cm.
    Large,
}

impl SizeClass {
    /// `1` (tiny) to `4` (large).
    pub fn rank(self) -> u8 {
        match self {
            Self::Tiny => 1,
            Self::Small => 2,
            Self::Medium => 3,
            Self::Large => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredationStyle {
    /// Never hunts.
    None,
    /// Chases exposed fry and hatchlings when hungry.
    #[default]
    OpportunisticFry,
    /// Stalks slowly and strikes from close range. Takes fry and hatchlings,
    /// and when properly hungry, adult fish two size classes smaller.
    AmbushPiscivore,
    /// Hunts snails (shells and all) and shrimplets, even when only
    /// moderately hungry.
    SnailHunter,
}

// ── Cleaning & stats ────────────────────────────────────────────────────────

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
    /// Preferred temperature range in °C. Outside it the creature grows
    /// stressed, more so the further out it is.
    pub temperature: Bounds<f32>,
    /// Preferred pH range, on the 0–14 scale.
    pub ph: Bounds<f32>,
    /// How badly ammonia (and, for bottom-dwellers, waste fouling the
    /// substrate) stresses it: `1.0` is typical, `2.0` twice as sensitive,
    /// `0.0` unaffected.
    pub ammonia_sensitivity: f32,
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
            ph: Bounds::new(6.0, 8.0),
            ammonia_sensitivity: 1.0,
            min_water_quality: 40.0,
            sickness_resistance: 0.5,
        }
    }
}

// ── Breeding ────────────────────────────────────────────────────────────────

/// `[species.breeding]`: how it reproduces and looks after its young.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BreedingDef {
    pub reproduction_mode: ReproductionMode,
    /// Forms a lasting pair bond with its first mate and courts no other
    /// while that mate lives.
    pub requires_pair_bond: bool,
    pub parental_care: ParentalCare,
    /// `0.0`–`1.0`: chance that stressed first-time parents eat their first
    /// clutch before it hatches.
    pub inexperienced_clutch_eat_chance: f32,
    /// `[min, max]` fry, hatchlings or shrimplets per spawning.
    #[serde(deserialize_with = "brood_size::deserialize")]
    pub brood_size: [u8; 2],
    /// Chance per hour that a mature, healthy pair (or, for invertebrates,
    /// a single adult) breeds.
    pub chance_per_hour: f32,
    /// Hours before the same adult can breed again.
    pub cooldown_hours: f32,
}

impl Default for BreedingDef {
    fn default() -> Self {
        Self {
            reproduction_mode: ReproductionMode::default(),
            requires_pair_bond: false,
            parental_care: ParentalCare::default(),
            inexperienced_clutch_eat_chance: 0.0,
            brood_size: [1, 3],
            chance_per_hour: 0.02,
            cooldown_hours: 48.0,
        }
    }
}

impl BreedingDef {
    pub fn breeds(&self) -> bool {
        self.reproduction_mode != ReproductionMode::None
    }

    pub fn brood_min(&self) -> u16 {
        u16::from(self.brood_size[0])
    }

    pub fn brood_max(&self) -> u16 {
        u16::from(self.brood_size[1].max(self.brood_size[0]))
    }
}

/// `brood_size` is written `[min, max]`; the older `{ min = .., max = .. }`
/// form is still accepted.
mod brood_size {
    use serde::{Deserialize, Deserializer};

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Pair([u8; 2]),
        Table { min: u8, max: u8 },
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 2], D::Error> {
        match Either::deserialize(d) {
            Ok(Either::Pair(p)) => Ok(p),
            Ok(Either::Table { min, max }) => Ok([min, max]),
            Err(_) => Err(serde::de::Error::custom(
                "`brood_size` must be `[min, max]` with whole numbers from 0 to 255",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReproductionMode {
    /// Doesn't breed in the tank.
    None,
    /// Scatters eggs among plants; they hatch on their own.
    #[default]
    EggScatterer,
    /// Lays eggs on a broad leaf (e.g. Amazon Sword) or a flat slate. Won't
    /// spawn without a free one.
    BroadLeafOrSlateSpawner,
    /// Lays eggs inside a cave or hollow decoration. Won't spawn without a
    /// free one.
    CaveSpawner,
    /// Blows a bubble nest at the surface and lays its eggs in it.
    BubbleNester,
    /// Gives birth to free-swimming fry.
    Livebearer,
    /// Invertebrates: lays an egg clutch on the glass just above the
    /// waterline (mystery snails).
    InvertebrateClutch,
    /// Invertebrates: carries eggs under its tail until they hatch
    /// (berried shrimp).
    BerriedCarrier,
}

impl ReproductionMode {
    /// Whether this mode only makes sense for invertebrates.
    pub fn invertebrate_only(self) -> bool {
        matches!(self, Self::InvertebrateClutch | Self::BerriedCarrier)
    }

    /// Whether this mode lays fish eggs somewhere in the tank.
    pub fn lays_fish_eggs(self) -> bool {
        matches!(
            self,
            Self::EggScatterer
                | Self::BroadLeafOrSlateSpawner
                | Self::CaveSpawner
                | Self::BubbleNester
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::EggScatterer => "egg_scatterer",
            Self::BroadLeafOrSlateSpawner => "broad_leaf_or_slate_spawner",
            Self::CaveSpawner => "cave_spawner",
            Self::BubbleNester => "bubble_nester",
            Self::Livebearer => "livebearer",
            Self::InvertebrateClutch => "invertebrate_clutch",
            Self::BerriedCarrier => "berried_carrier",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParentalCare {
    /// Leaves the eggs to fend for themselves.
    #[default]
    None,
    /// Hovers over the clutch fanning it, and chases intruders off, until it
    /// hatches.
    FanAndGuardEggs,
    /// Guards the clutch, then herds and defends the fry for a while.
    GuardEggsAndFry,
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

/// How a mature plant makes new ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpreadMode {
    /// Never spreads; the plant only grows in place.
    None,
    /// Sends shoots up through open substrate a short way off.
    Runners,
    /// Creeps outward, each new patch next to its parent's edge.
    HorizontalMat,
    /// Buds off pieces that drift to open water nearby.
    SurfaceDrift,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlantGrowth {
    /// Segments (or stages) gained per hour under good conditions.
    pub growth_per_hour: f32,
    /// Chance per hour that a fully grown plant spreads a new one nearby.
    pub spread_chance_per_hour: f32,
    /// How new plants are placed. Omitted: `surface_drift` for floating
    /// plants, `runners` for the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spread_mode: Option<SpreadMode>,
    /// Furthest a runner or drifting offshoot lands from its parent, in
    /// columns. Omitted: the mode's own reach. Mats ignore it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spread_distance: Option<u16>,
    /// Spreading stops once the tank holds this many of the species. Omitted:
    /// only the tank's width limits it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_count: Option<u16>,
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
            spread_mode: None,
            spread_distance: None,
            max_count: None,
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
