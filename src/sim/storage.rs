//! Saving the tank to disk, and catching up on the time it spent closed.
//!
//! # The save file
//!
//! The whole [`World`] is written as JSON: fish (activities, pair bonds,
//! stress, fin damage, diet and colour variants), invertebrates, snail egg
//! clutches and fish nests, food and waste particles, algae, plants, placed
//! hardscape, water chemistry (temperature, heater setting, quality, pH,
//! ammonia, nitrate), the lights' clock, the active food, whether the tank is
//! a Free-Build sandbox, Tank Points and the tick count. It is written to [`save_path`], normally
//! `~/.local/share/termquarium/save.json`, together with the UTC Unix time it
//! was written. The app saves every [`AUTOSAVE_INTERVAL`] and on a clean exit.
//! Each save is written to a temporary file and renamed over the old one, so
//! a crash mid-write can't leave a half-written save behind.
//!
//! Not saved: the random number generator (reseeded on load), the content
//! registry and settings (reloaded on start-up; the save's Free-Build flag
//! then overrides the settings' one, so a sandbox tank stays a sandbox), and
//! short-lived visual effects (bubbles, hearts, the surface ripple, a pending
//! startle and the HUD notice).
//!
//! Every field added after the first save format is `#[serde(default)]`, so
//! older saves keep loading.
//!
//! A save that can't be read is moved aside rather than overwritten, so the
//! next autosave can't destroy a tank that a later fix might recover.
//!
//! # Catching up
//!
//! On start-up [`restore`] loads the save and calls [`World::catch_up`] for
//! the time since it was written, capped at
//! [`SimulationConfig::offline_catchup_cap_hours`]. Catch-up runs in coarse
//! steps of [`OFFLINE_STEP_SECS`] simulated seconds instead of live ticks, and
//! skips what only matters on screen: swimming, chasing, hearts and bubbles.
//!
//! Replaying an absence at live rates would be a massacre: an untended tank
//! loses about a fifth of its water quality an hour, and most are dead within
//! six. So while the player is away:
//!
//! - ageing, plant growth, spread and overgrowth, egg incubation, nests,
//!   breeding (pair bonds included) and invertebrate broods run at their live
//!   rates, so the tank visibly moves on;
//! - the heater, driftwood tannins (pH) and decorations' effects on the water
//!   run at their live rates; the nitrogen cycle runs on the debris actually
//!   in the tank, with ammonia released at [`AWAY_CHEMISTRY`] of its live
//!   rate, and plants still draw ammonia and nitrate down;
//! - fin nipping and predation run at [`AWAY_BEHAVIOR`] and
//!   [`AWAY_PREDATION`] of their live rates. Hunters only take fry and young
//!   invertebrates (nothing is stalked while nobody watches), and cover in
//!   the tank hides most of those;
//! - metabolism (hunger and waste), stress damage, algae and the whole course
//!   of an illness run slower (the `AWAY_*` constants), and creatures pick at
//!   algae and biofilm, so hunger tops out at [`AWAY_PACE`]'s cap: they come
//!   back hungry, not starving;
//! - water quality still falls, but more slowly, and the fall eases off as it
//!   nears [`AWAY_WATER_FLOOR`], a neglected-but-stable level it never drops
//!   below on its own. Plants and cleaners can still lift it.
//!
//! Leftover flakes go to the hungriest fish before they rot.
//!
//! Every multiplier in [`SimulationConfig`] applies on top of the away rates.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rand::RngExt;
use rand::rngs::SmallRng;
use serde::{Deserialize, Serialize};

use crate::content::{self, ContentRegistry, FishSpeciesDef, FoodKind};
use crate::sim::breeding::{bonds_for_life, compatible_mates, pair_fertility, ready_to_breed};
use crate::sim::care::{self, FORAGE_HUNGER, FoodParticle, MAX_WASTE, WASTE_DECOMPOSE_SECS, Waste};
use crate::sim::chemistry::{
    HEATER_DEFAULT_C, HEATER_MAX_C, HEATER_MIN_C, HEATER_RATE_C_PER_HOUR, comfort_stress,
    is_bottom_dweller,
};
use crate::sim::config::SimulationConfig;
use crate::sim::entities::{
    CreatureRef, DeathCause, Fish, LifeStage, Obstacle, Pace, StepContext, valid_bounds,
};
use crate::sim::flora::Plant;
use crate::sim::hardscape::{PH_MAX, PH_MIN, PH_NEUTRAL, PlacedDecoration};
use crate::sim::inspect::creature_name;
use crate::sim::invertebrates::{
    self, ALGAE_NUTRITION, ALGAE_SPAWN_CHANCE_PER_SEC, AlgaePatch, EggClutch, InvEvent,
    Invertebrate, MAX_ALGAE, MAX_TANK_POINTS, SNAIL_EGG_INCUBATION_HOURS, Surface, WASTE_NUTRITION,
    clutch_column, rand_f32,
};
use crate::sim::nesting::FishNest;
use crate::sim::nutrition::{appetite, meal_value};
use crate::sim::terrain;
use crate::sim::{QUALITY_DECAY_PER_TICK, TEMP_MAX, TEMP_MIN, World};

/// File name of the save inside the data directory.
pub const SAVE_FILE_NAME: &str = "save.json";
/// Format of the save file. Bump it for a change that older saves can't load.
pub const SAVE_VERSION: u32 = 1;
/// How often the running app saves.
pub const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(60);
/// Shorter absences catch up silently, without the "While you were away" summary.
pub const MIN_REPORT_AWAY: Duration = Duration::from_secs(60);

/// Simulated seconds covered by one coarse catch-up step.
pub const OFFLINE_STEP_SECS: f64 = 60.0;
/// Most steps one catch-up takes. A longer (or sped-up) absence takes longer
/// steps instead, so start-up stays quick.
pub const MAX_OFFLINE_STEPS: u64 = 10_000;

// While the player is away these run at a fraction of their live rate.

/// Creatures' bodies while away: hunger and stress damage at half the live
/// rate, and hunger gain stopping at 80 (hungry enough to hunt on your
/// return, well short of starving). Waste output follows `metabolism`.
pub const AWAY_PACE: Pace = Pace {
    metabolism: 0.5,
    stress: 0.5,
    hunger_cap: 80.0,
};
/// The whole course of an illness: onset, worsening, recovery and health
/// drain. Slow enough that a sick tank comes back as an emergency rather
/// than a graveyard.
const AWAY_SICKNESS: f32 = 0.1;
/// How fast water quality falls, before it eases off toward [`AWAY_WATER_FLOOR`].
const AWAY_WATER_DECLINE: f32 = 0.35;
/// Water quality an untended tank settles toward. The decline slows as it
/// nears this level and stops there.
pub const AWAY_WATER_FLOOR: f32 = 30.0;
/// New algae patches and the growth of existing ones.
const AWAY_ALGAE: f32 = 0.5;
/// Tank Points earned.
const AWAY_TANK_POINTS: f64 = 0.5;
/// Ammonia released by rotting debris (the biofilter still runs at its
/// live rate).
pub const AWAY_CHEMISTRY: f32 = 0.5;
/// Fin nipping and other tankmate squabbles.
pub const AWAY_BEHAVIOR: f32 = 0.5;
/// Hunting fry and young invertebrates.
pub const AWAY_PREDATION: f32 = 0.5;

/// How often a grazer finds and clears any one algae patch: times per hour,
/// per point of its `algae_per_hour` cleaning rating. Stands in for the live
/// sim's crawl-to-patch grazing, so the more algae there is the more gets
/// eaten; one mystery snail holds the tank at roughly the 10-20 patches it
/// keeps in live play.
const GRAZE_VISITS_PER_RATING: f32 = 4.0;
/// Settled particles a scavenger eats per hour, per point of its
/// `waste_per_hour` cleaning rating.
const SCAVENGE_PER_RATING: f32 = 20.0;

// ── Save file ───────────────────────────────────────────────────────────────

fn default_ph() -> f32 {
    PH_NEUTRAL
}

fn default_nitrate() -> f32 {
    5.0
}

fn default_heater() -> f32 {
    HEATER_DEFAULT_C
}

fn default_next_id() -> u64 {
    1
}

/// The on-disk save. Borrows the world's collections when saving and owns
/// them when loading.
#[derive(Serialize, Deserialize)]
struct SaveFile<'a> {
    version: u32,
    /// UTC Unix timestamp, in seconds, of when the save was written.
    saved_at: u64,
    tick: u64,
    tick_rate: u32,
    width: u16,
    height: u16,
    temperature: f32,
    #[serde(default = "default_heater")]
    heater_setpoint: f32,
    water_quality: f32,
    #[serde(default = "default_ph")]
    ph: f32,
    #[serde(default)]
    ammonia: f32,
    #[serde(default = "default_nitrate")]
    nitrate: f32,
    tank_points: f64,
    medicine_cooldown_ticks: u64,
    next_fish_id: u64,
    next_invertebrate_id: u64,
    next_plant_id: u64,
    #[serde(default = "default_next_id")]
    next_decor_id: u64,
    flora_seeded_to: u16,
    substrate_seed: u64,
    fish: Cow<'a, [Fish]>,
    invertebrates: Cow<'a, [Invertebrate]>,
    egg_clutches: Cow<'a, [EggClutch]>,
    food: Cow<'a, [FoodParticle]>,
    waste: Cow<'a, [Waste]>,
    algae: Cow<'a, [AlgaePatch]>,
    plants: Cow<'a, [Plant]>,
    decorations: Cow<'a, [Obstacle]>,
    #[serde(default)]
    placed_decorations: Cow<'a, [PlacedDecoration]>,
    #[serde(default)]
    nests: Cow<'a, [FishNest]>,
    /// Extra rows of substrate per column. Older saves have a flat floor.
    #[serde(default)]
    terrain: Cow<'a, [u8]>,
    /// Seconds into the tank lights' day. Older saves start mid-morning.
    #[serde(default = "default_clock")]
    clock_secs: f32,
    /// Recent average temperature, for spotting swings. Older saves use the
    /// current temperature.
    #[serde(default)]
    temp_baseline: Option<f32>,
    /// The food `f` drops. Older saves start on flakes.
    #[serde(default)]
    active_food: FoodKind,
    /// Whether the tank is a Free-Build sandbox. Older saves keep whatever
    /// the settings say.
    #[serde(default)]
    free_build: Option<bool>,
}

fn default_clock() -> f32 {
    crate::sim::daylight::START_CLOCK_SECS
}

/// Just enough of a save to check its version before parsing the rest.
#[derive(Deserialize)]
struct SaveHeader {
    version: u32,
}

impl<'a> SaveFile<'a> {
    fn of(world: &'a World, saved_at: u64) -> Self {
        Self {
            version: SAVE_VERSION,
            saved_at,
            tick: world.tick,
            tick_rate: world.tick_rate,
            width: world.width,
            height: world.height,
            temperature: world.temperature_c,
            heater_setpoint: world.heater_setpoint_c,
            water_quality: world.water_quality,
            ph: world.ph,
            ammonia: world.ammonia,
            nitrate: world.nitrate,
            tank_points: world.tank_points,
            medicine_cooldown_ticks: world.medicine_cooldown_ticks,
            next_fish_id: world.next_fish_id,
            next_invertebrate_id: world.next_invertebrate_id,
            next_plant_id: world.next_plant_id,
            next_decor_id: world.next_decor_id,
            flora_seeded_to: world.flora_seeded_to,
            substrate_seed: world.substrate_seed,
            fish: Cow::Borrowed(&world.fish),
            invertebrates: Cow::Borrowed(&world.invertebrates),
            egg_clutches: Cow::Borrowed(&world.egg_clutches),
            food: Cow::Borrowed(&world.food),
            waste: Cow::Borrowed(&world.waste),
            algae: Cow::Borrowed(&world.algae),
            plants: Cow::Borrowed(&world.plants),
            decorations: Cow::Borrowed(&world.obstacles),
            placed_decorations: Cow::Borrowed(&world.decorations),
            nests: Cow::Borrowed(&world.nests),
            terrain: Cow::Borrowed(&world.terrain),
            clock_secs: world.clock_secs,
            temp_baseline: Some(world.temp_baseline_c),
            active_food: world.active_food,
            free_build: Some(world.config.free_build),
        }
    }

    /// Rebuild the world, at the size it was saved at.
    fn into_world(self, config: SimulationConfig, registry: ContentRegistry) -> World {
        let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        let mut world = World::empty(rand::random(), config, registry);
        world.tick = self.tick;
        world.tick_rate = self.tick_rate.max(1);
        world.temperature_c =
            finite_or(self.temperature, HEATER_DEFAULT_C).clamp(TEMP_MIN, TEMP_MAX);
        world.heater_setpoint_c =
            finite_or(self.heater_setpoint, HEATER_DEFAULT_C).clamp(HEATER_MIN_C, HEATER_MAX_C);
        world.water_quality = finite_or(self.water_quality, 100.0).clamp(0.0, 100.0);
        world.ph = finite_or(self.ph, PH_NEUTRAL).clamp(PH_MIN, PH_MAX);
        world.ammonia = finite_or(self.ammonia, 0.0).clamp(0.0, 8.0);
        world.nitrate = finite_or(self.nitrate, 5.0).clamp(0.0, 80.0);
        world.tank_points = if self.tank_points.is_finite() {
            self.tank_points.clamp(0.0, MAX_TANK_POINTS)
        } else {
            0.0
        };
        world.medicine_cooldown_ticks = self.medicine_cooldown_ticks;
        world.next_fish_id = self.next_fish_id;
        world.next_invertebrate_id = self.next_invertebrate_id;
        world.next_plant_id = self.next_plant_id;
        world.next_decor_id = self.next_decor_id;
        world.flora_seeded_to = self.flora_seeded_to;
        world.substrate_seed = self.substrate_seed;
        world.fish = self.fish.into_owned();
        world.invertebrates = self.invertebrates.into_owned();
        world.egg_clutches = self.egg_clutches.into_owned();
        world.nests = self.nests.into_owned();
        world.terrain = self
            .terrain
            .iter()
            .take(usize::from(u16::MAX))
            .map(|&h| h.min(terrain::MAX_TERRAIN_HEIGHT as u8))
            .collect();
        world.temp_baseline_c = self
            .temp_baseline
            .filter(|t| t.is_finite())
            .map_or(world.temperature_c, |t| t.clamp(TEMP_MIN, TEMP_MAX));
        world.active_food = self.active_food;
        if let Some(free_build) = self.free_build {
            world.config.free_build = free_build;
        }
        world.clock_secs =
            finite_or(self.clock_secs, default_clock()).rem_euclid(crate::sim::daylight::DAY_SECS);
        world.food = self.food.into_owned();
        world.waste = self.waste.into_owned();
        world.algae = self.algae.into_owned();
        world.plants = self.plants.into_owned();
        world.obstacles = self.decorations.into_owned();
        world.decorations = self.placed_decorations.into_owned();
        // Clamps anything a hand-edited save put out of bounds.
        world.resize(self.width, self.height);
        world
    }
}

/// Why a save couldn't be loaded.
#[derive(Debug)]
pub enum LoadError {
    Io(io::Error),
    Parse(serde_json::Error),
    /// Written by a newer termquarium, in this save format version.
    TooNew(u32),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "{err}"),
            Self::Parse(err) => write!(f, "not a valid save: {err}"),
            Self::TooNew(version) => write!(
                f,
                "made by a newer termquarium (save format {version}, this build reads up to {SAVE_VERSION})"
            ),
        }
    }
}

/// Where the save lives: `$XDG_DATA_HOME/termquarium/save.json`, falling back
/// to `~/.local/share/termquarium/save.json`. `None` if neither variable is set.
pub fn save_path() -> Option<PathBuf> {
    content::data_dir().map(|dir| dir.join(SAVE_FILE_NAME))
}

/// Seconds since the Unix epoch (UTC). A clock set before 1970 reads as `0`.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Write `world` to `path`, stamped with `saved_at` (UTC Unix seconds).
///
/// The save is written beside `path` and renamed over it, so the old save
/// survives intact if anything goes wrong.
pub fn save(world: &World, path: &Path, saved_at: u64) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let written = (|| {
        let mut out = BufWriter::new(File::create(&tmp)?);
        serde_json::to_writer(&mut out, &SaveFile::of(world, saved_at))?;
        out.into_inner()
            .map_err(|err| err.into_error())?
            .sync_all()?;
        fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// Read the save at `path`. `Ok(None)` when there isn't one yet.
fn read_save(path: &Path) -> Result<Option<SaveFile<'static>>, LoadError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(LoadError::Io(err)),
    };
    let header: SaveHeader = serde_json::from_str(&text).map_err(LoadError::Parse)?;
    if header.version > SAVE_VERSION {
        return Err(LoadError::TooNew(header.version));
    }
    serde_json::from_str(&text)
        .map(Some)
        .map_err(LoadError::Parse)
}

/// The world to start the app with, and what to tell the player about it.
pub struct Restored {
    pub world: World,
    /// What happened while the app was closed, when a save was loaded and
    /// at least [`MIN_REPORT_AWAY`] had passed.
    pub report: Option<OfflineReport>,
    /// A problem the player should hear about.
    pub warning: Option<String>,
    /// Whether this session may write to the save path.
    pub can_save: bool,
}

/// Start-up: load the save at `path` and catch up to `now` (UTC Unix
/// seconds), or start a fresh tank if there is no save. Either way the world
/// ends up sized `width` x `height`.
///
/// A save that can't be loaded is renamed out of the way first, so the
/// session's autosaves can't overwrite it.
pub fn restore(
    path: Option<&Path>,
    width: u16,
    height: u16,
    config: SimulationConfig,
    registry: ContentRegistry,
    now: u64,
) -> Restored {
    let fresh = |config, registry, warning: Option<String>, can_save| Restored {
        world: World::with_config_and_registry(width, height, rand::random(), config, registry),
        report: None,
        warning,
        can_save,
    };
    let Some(path) = path else {
        let warning = "Neither $XDG_DATA_HOME nor $HOME is set, so this tank won't be saved";
        return fresh(config, registry, Some(warning.into()), false);
    };
    match read_save(path) {
        Ok(None) => fresh(config, registry, None, true),
        Ok(Some(save)) => {
            let away = Duration::from_secs(now.saturating_sub(save.saved_at));
            let mut world = save.into_world(config, registry);
            let report = world.catch_up(away);
            world.resize(width, height);
            Restored {
                world,
                report: (away >= MIN_REPORT_AWAY).then_some(report),
                warning: None,
                can_save: true,
            }
        }
        Err(err) => {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let backup = path.with_file_name(format!("{stem}.unreadable-{now}.json"));
            match fs::rename(path, &backup) {
                Ok(()) => {
                    let warning = format!(
                        "Couldn't load your tank ({err}). Started a new one; the old save is at {}",
                        backup.display()
                    );
                    fresh(config, registry, Some(warning), true)
                }
                Err(_) => {
                    let warning = format!(
                        "Couldn't load your tank ({err}). Started a new one that won't be saved, so {} stays as it is",
                        path.display()
                    );
                    fresh(config, registry, Some(warning), false)
                }
            }
        }
    }
}

// ── Catching up ─────────────────────────────────────────────────────────────

/// What happened while the app was closed, for the "While you were away"
/// summary.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OfflineReport {
    /// Wall-clock time since the save was written.
    pub away: Duration,
    /// How much of that was simulated: `away`, capped by
    /// [`SimulationConfig::offline_catchup_cap_hours`].
    pub simulated: Duration,
    /// Newborns as `(species name, count)`, in order of first birth.
    pub births: Vec<(String, usize)>,
    /// One line per creature that died, in order, e.g.
    /// "Pippins the neon tetra (illness)" or "a guppy fry (eaten by Bubbles
    /// the angelfish)".
    pub deaths: Vec<String>,
    /// How many of those deaths were creatures eaten by tankmates.
    pub eaten: usize,
    /// Fin nips landed by fin-nipping tankmates.
    pub fins_nipped: usize,
    /// Life stages reached, e.g. "Bubbles the angelfish became an elder".
    pub milestones: Vec<String>,
    pub water_before: f32,
    pub water_after: f32,
    pub ph_before: f32,
    pub ph_after: f32,
    pub ammonia_before: f32,
    pub ammonia_after: f32,
    pub nitrate_before: f32,
    pub nitrate_after: f32,
    pub plants_before: usize,
    pub plants_after: usize,
    /// Summed growth of every plant, before and after.
    pub plant_growth_before: f32,
    pub plant_growth_after: f32,
    /// Plants grown past the height that wants trimming, on return.
    pub plants_overgrown: usize,
    pub algae_before: usize,
    pub algae_after: usize,
    pub tank_points_earned: f64,
}

impl OfflineReport {
    /// Whether the cap cut the catch-up short of the full absence.
    pub fn capped(&self) -> bool {
        self.simulated < self.away
    }

    /// How much the plants grew overall, in percent (0 for an empty tank).
    pub fn plant_growth_percent(&self) -> f32 {
        if self.plant_growth_before > 0.0 {
            let pct = (self.plant_growth_after / self.plant_growth_before - 1.0) * 100.0;
            if pct.is_finite() { pct } else { 0.0 }
        } else {
            0.0
        }
    }
}

/// Summed growth of every plant in the tank.
fn total_plant_growth(world: &World) -> f32 {
    world
        .plants
        .iter()
        .map(|p| p.growth)
        .filter(|g| g.is_finite())
        .sum()
}

/// Running record of a catch-up, turned into an [`OfflineReport`] at the end.
struct AwayLog {
    /// Fish and invertebrate ids at or above these were born since the last tally.
    fish_mark: u64,
    invertebrate_mark: u64,
    /// Species id and count, in order of first birth.
    births: Vec<(String, usize)>,
    deaths: Vec<String>,
    eaten: usize,
    fins_nipped: usize,
    /// Life stage of every creature alive when catch-up began.
    stages: HashMap<CreatureRef, LifeStage>,
    water: f32,
    ph: f32,
    ammonia: f32,
    nitrate: f32,
    plants: usize,
    plant_growth: f32,
    algae: usize,
    tank_points: f64,
}

impl AwayLog {
    fn new(world: &World) -> Self {
        let fish = world
            .fish
            .iter()
            .filter(|f| f.is_alive())
            .map(|f| (CreatureRef::Fish(f.id), f.life_stage));
        let invertebrates = world
            .invertebrates
            .iter()
            .filter(|i| i.is_alive())
            .map(|i| (CreatureRef::Invertebrate(i.id), i.life_stage));
        Self {
            fish_mark: world.next_fish_id,
            invertebrate_mark: world.next_invertebrate_id,
            births: Vec::new(),
            deaths: Vec::new(),
            eaten: 0,
            fins_nipped: 0,
            stages: fish.chain(invertebrates).collect(),
            water: world.water_quality,
            ph: world.ph,
            ammonia: world.ammonia,
            nitrate: world.nitrate,
            plants: world.plants.len(),
            plant_growth: total_plant_growth(world),
            algae: world.algae.len(),
            tank_points: world.tank_points,
        }
    }

    /// Count the creatures born since the last tally.
    fn tally_births(&mut self, world: &World) {
        let fish = world
            .fish
            .iter()
            .filter(|f| f.id >= self.fish_mark)
            .map(|f| &f.species_id);
        let invertebrates = world
            .invertebrates
            .iter()
            .filter(|i| i.id >= self.invertebrate_mark)
            .map(|i| &i.species_id);
        for species_id in fish.chain(invertebrates) {
            match self.births.iter_mut().find(|(id, _)| id == species_id) {
                Some((_, count)) => *count += 1,
                None => self.births.push((species_id.clone(), 1)),
            }
        }
        self.fish_mark = world.next_fish_id;
        self.invertebrate_mark = world.next_invertebrate_id;
    }

    fn death(&mut self, who: String, cause: DeathCause) {
        self.deaths.push(format!("{who} ({})", cause.describe()));
    }

    fn eaten(&mut self, meal: String, hunter: String) {
        self.deaths.push(format!("{meal} (eaten by {hunter})"));
        self.eaten += 1;
    }

    fn finish(self, world: &World, away: Duration, simulated: Duration) -> OfflineReport {
        let mut milestones = Vec::new();
        let fish = world
            .fish
            .iter()
            .filter(|f| f.is_alive())
            .map(|f| (CreatureRef::Fish(f.id), f.life_stage, f.seed, &f.species_id));
        let invertebrates = world
            .invertebrates
            .iter()
            .filter(|i| i.is_alive())
            .map(|i| {
                (
                    CreatureRef::Invertebrate(i.id),
                    i.life_stage,
                    i.seed,
                    &i.species_id,
                )
            });
        for (who, stage, seed, species_id) in fish.chain(invertebrates) {
            if self.stages.get(&who).is_some_and(|&before| stage > before) {
                milestones.push(format!(
                    "{} {}",
                    describe(world, seed, species_id),
                    milestone(stage)
                ));
            }
        }
        OfflineReport {
            away,
            simulated,
            births: self
                .births
                .into_iter()
                .map(|(id, count)| (species_name(world, &id), count))
                .collect(),
            deaths: self.deaths,
            eaten: self.eaten,
            fins_nipped: self.fins_nipped,
            milestones,
            water_before: self.water,
            water_after: world.water_quality,
            ph_before: self.ph,
            ph_after: world.ph,
            ammonia_before: self.ammonia,
            ammonia_after: world.ammonia,
            nitrate_before: self.nitrate,
            nitrate_after: world.nitrate,
            plants_before: self.plants,
            plants_after: world.plants.len(),
            plant_growth_before: self.plant_growth,
            plant_growth_after: total_plant_growth(world),
            plants_overgrown: world.overgrown_plant_count(),
            algae_before: self.algae,
            algae_after: world.algae.len(),
            tank_points_earned: (world.tank_points - self.tank_points).max(0.0),
        }
    }
}

/// A species' display name, or its id if it is no longer in the registry.
fn species_name(world: &World, species_id: &str) -> String {
    world
        .registry
        .species
        .get(species_id)
        .map_or_else(|| species_id.to_string(), |def| def.name.clone())
}

/// "Bubbles the neon tetra".
fn describe(world: &World, seed: u64, species_id: &str) -> String {
    format!(
        "{} the {}",
        creature_name(seed),
        species_name(world, species_id).to_lowercase()
    )
}

fn milestone(stage: LifeStage) -> &'static str {
    match stage {
        LifeStage::Fry => "hatched",
        LifeStage::Juvenile => "grew into a juvenile",
        LifeStage::Adult => "grew up into an adult",
        LifeStage::Elder => "became an elder",
    }
}

/// `x` rounded up or down at random, in proportion to its fraction, so a
/// rate of 0.3 per step happens on about three steps in ten.
fn random_round(x: f32, rng: &mut SmallRng) -> u32 {
    if !x.is_finite() || x <= 0.0 {
        return 0;
    }
    let whole = x.floor();
    let extra = rng.random_bool(f64::from(x - whole).clamp(0.0, 1.0));
    (whole as u32).saturating_add(u32::from(extra))
}

impl World {
    /// Simulate `away` of wall-clock time spent closed, capped at
    /// [`SimulationConfig::offline_catchup_cap_hours`], in coarse steps with
    /// dampened decay (see the module docs). Returns a summary for the player.
    pub fn catch_up(&mut self, away: Duration) -> OfflineReport {
        let simulated = away.min(self.config.offline_catchup_cap());
        let mut log = AwayLog::new(self);
        let real_total = simulated.as_secs_f64();
        if real_total > 0.0 {
            let speed = f64::from(self.config.simulation_speed);
            let sim_total = real_total * speed;
            let steps = ((sim_total.max(real_total) / OFFLINE_STEP_SECS).ceil() as u64)
                .clamp(1, MAX_OFFLINE_STEPS);
            let real_dt = real_total / steps as f64;
            let ticks_per_sec = f64::from(self.tick_rate.max(1));
            let mut ticks_done = 0;
            for step in 1..=steps {
                // Spread the ticks so the total comes out exact.
                let ticks_due = (real_dt * step as f64 * ticks_per_sec).round() as u64;
                let ticks = ticks_due - ticks_done;
                ticks_done = ticks_due;
                self.step_away((real_dt * speed) as f32, real_dt as f32, ticks, &mut log);
            }
        }
        // Effects left over from catch-up mean nothing to a returning player.
        self.notice = None;
        self.sound_events.clear();
        self.hearts.clear();
        self.bubbles.clear();
        self.ripple_secs = 0.0;
        self.startle_pending = false;
        // The water has had hours to settle: no "sudden swing" on return.
        self.temp_baseline_c = self.temperature_c;
        log.finish(self, away, simulated)
    }

    /// One coarse catch-up step: `dt` simulated seconds, `real_dt` wall-clock
    /// seconds, and `ticks` live ticks' worth of ageing.
    fn step_away(&mut self, dt: f32, real_dt: f32, ticks: u64, log: &mut AwayLog) {
        self.tick = self.tick.wrapping_add(ticks);
        self.medicine_cooldown_ticks = self.medicine_cooldown_ticks.saturating_sub(ticks);
        self.settle_temperature(dt);
        self.advance_clock(dt);
        let water_before = self.water_quality;

        self.fish_away(dt, ticks, log);
        self.forget_lost_mates();
        self.breed_fish_away(dt);
        if self.width == 0 || self.water_rows() == 0 {
            // As in live play, nothing but fish survives a tank with no water.
            self.invertebrates.clear();
            self.algae.clear();
            self.egg_clutches.clear();
        } else {
            self.particles_away(dt);
            self.algae_away(dt, real_dt);
            self.invertebrates_away(dt, ticks);
            self.hatch_clutches(dt);
            self.nests_away(dt);
        }
        // Count newborns before anything can eat them.
        log.tally_births(self);
        for (hunter, meal) in self.hunt_away(dt, AWAY_PREDATION) {
            log.eaten(meal, hunter);
        }
        log.fins_nipped += self.nip_away(dt, AWAY_BEHAVIOR);
        self.bury_invertebrates(log);

        // Plants grow (and overgrow) and draw down nitrate; driftwood
        // leaches tannins; the biofilter works through the ammonia.
        self.step_flora(dt);
        self.step_decorations(dt, 0.0);
        self.cycle_nitrogen(
            dt.max(0.0) / 3600.0,
            self.config.waste_growth * AWAY_CHEMISTRY,
        );
        self.stabilise_water(dt);
        self.foul_water_away(water_before, dt, ticks);

        let earned = self.tank_points_per_second() * f64::from(dt.max(0.0)) * AWAY_TANK_POINTS;
        self.tank_points = (self.tank_points + earned).min(MAX_TANK_POINTS);
    }

    /// The heater brings the water toward its setting at its live rate over
    /// `dt` sim seconds, leaving only a little jitter.
    fn settle_temperature(&mut self, dt: f32) {
        let reach = HEATER_RATE_C_PER_HOUR * dt.max(0.0) / 3600.0;
        let gap = self.heater_setpoint_c - self.temperature_c;
        let jitter = self.rng.random_range(-0.05..=0.05);
        let next = self.temperature_c + gap.clamp(-reach, reach) + jitter;
        if next.is_finite() {
            self.temperature_c = next.clamp(TEMP_MIN, TEMP_MAX);
        }
    }

    /// Age, feed and sicken every fish; corpses float up to wait for the net.
    fn fish_away(&mut self, dt: f32, ticks: u64, log: &mut AwayLog) {
        let water_rows = self.water_rows();
        let chemistry = self.chemistry();
        let social: Vec<f32> = self
            .fish
            .iter()
            .map(|f| {
                self.registry
                    .species
                    .get(&f.species_id)
                    .map_or(0.0, |d| self.social_stress(f, d))
            })
            .collect();
        for (idx, fish) in self.fish.iter_mut().enumerate() {
            let Some(species) = self.registry.species.get(&fish.species_id) else {
                continue;
            };
            let ctx = StepContext {
                social_stress: social[idx],
                obstacles: &[],
                stress_reduction: 0.0,
                comfort_stress: comfort_stress(
                    &species.stats,
                    is_bottom_dweller(&species.movement),
                    &chemistry,
                )
                .0,
                flock: Default::default(),
                ..StepContext::new(
                    self.tick_rate,
                    self.width,
                    water_rows,
                    self.water_quality,
                    &self.config,
                )
            };
            if !fish.is_alive() {
                let (_, _, surface, _) =
                    valid_bounds(self.width, water_rows, Some(species), fish.life_stage);
                fish.y = surface;
                fish.vx = 0.0;
                fish.vy = 0.0;
                continue;
            }
            // A paused simulation doesn't age anything, as in live play.
            if dt <= 0.0 {
                continue;
            }
            if let Some(cause) = fish.live_away(dt, ticks, &ctx, species, &mut self.rng) {
                let who = format!(
                    "{} the {}",
                    creature_name(fish.seed),
                    species.name.to_lowercase()
                );
                log.death(who, cause);
            }
        }
    }

    /// Any two ready fish of a species find each other within a minute, so
    /// pair them up regardless of where they are and roll the live odds.
    /// Pair-bonding species stay faithful: a bonded fish only breeds with
    /// its mate, and singles pair with singles.
    fn breed_fish_away(&mut self, dt: f32) {
        if dt <= 0.0 || self.config.breeding_rate <= 0.0 {
            return;
        }
        let hours = dt / 3600.0;
        let mut ready: Vec<usize> = (0..self.fish.len())
            .filter(|&i| {
                let fish = &self.fish[i];
                self.registry
                    .species
                    .get(&fish.species_id)
                    .is_some_and(|def| ready_to_breed(fish, def, self.water_quality))
            })
            .collect();
        ready.sort_by(|&a, &b| self.fish[a].species_id.cmp(&self.fish[b].species_id));
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for group in ready.chunk_by(|&a, &b| self.fish[a].species_id == self.fish[b].species_id) {
            let bonds = self
                .registry
                .species
                .get(&self.fish[group[0]].species_id)
                .is_some_and(bonds_for_life);
            let mut used = vec![false; group.len()];
            for x in 0..group.len() {
                if used[x] {
                    continue;
                }
                let a = &self.fish[group[x]];
                // A bonded mate first, then anyone compatible.
                let partner = (x + 1..group.len())
                    .filter(|&y| !used[y])
                    .filter(|&y| !bonds || compatible_mates(a, &self.fish[group[y]]))
                    .min_by_key(|&y| a.mate != Some(self.fish[group[y]].id));
                if let Some(y) = partner {
                    used[x] = true;
                    used[y] = true;
                    pairs.push((group[x], group[y]));
                }
            }
        }
        for (i, j) in pairs {
            let Some(def) = self.registry.species.get(&self.fish[i].species_id) else {
                continue;
            };
            if self.tank_room() < 2 || self.species_room(def) < 2 {
                continue;
            }
            let rate = def.breeding.chance_per_hour
                * self.config.breeding_rate
                * pair_fertility(&self.fish[i], &self.fish[j]);
            let p = (1.0 - (-rate * hours).exp()).clamp(0.0, 1.0);
            if p > 0.0 && self.rng.random_bool(f64::from(p)) {
                self.spawn_brood(i, j);
            }
        }
    }

    /// Leftover flakes get eaten or rot, fish foul the floor at their slower
    /// metabolism, and everything sinking reaches the bottom within the step.
    fn particles_away(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        self.feed_leftovers_away();

        let max_x = f32::from(self.width - 1);
        let bottom = f32::from(self.water_rows() - 1);
        for fish in &mut self.fish {
            let Some(species) = self.registry.species.get(&fish.species_id) else {
                continue;
            };
            if fish.is_alive() {
                // Fish roam the whole tank over a minute, so drop it anywhere.
                let x = self.rng.random_range(0.0..=max_x);
                let per_hour = species.stats.waste_per_hour * care::WASTE_PARTICLES_PER_POINT;
                drop_waste_away(
                    &mut fish.waste_timer,
                    dt * AWAY_PACE.metabolism,
                    per_hour,
                    x,
                    bottom,
                    &mut self.waste,
                    &mut self.rng,
                );
            }
        }

        for food in &mut self.food {
            food.float_secs = 0.0;
            settle_away(&mut food.y, &mut food.settled_secs, bottom, dt);
        }
        self.food.retain(|f| !f.is_decomposed());
        for waste in &mut self.waste {
            settle_away(&mut waste.y, &mut waste.settled_secs, bottom, dt);
        }
        self.waste
            .retain(|w| w.settled_secs.is_none_or(|s| s < WASTE_DECOMPOSE_SECS));
        if self.waste.len() > MAX_WASTE {
            let excess = self.waste.len() - MAX_WASTE;
            self.waste.drain(..excess);
        }
    }

    /// Hungry fish finish off any food left in the tank that they eat,
    /// hungriest first, before it can rot.
    fn feed_leftovers_away(&mut self) {
        let mut i = 0;
        while i < self.food.len() {
            let kind = self.food[i].kind;
            let registry = &self.registry;
            let hungriest = self
                .fish
                .iter_mut()
                .filter(|f| f.is_alive() && f.hunger > FORAGE_HUNGER)
                .filter_map(|f| {
                    let def = registry.species.get(&f.species_id)?;
                    let fit = appetite(def, kind, f.hunger)?;
                    Some((f, fit))
                })
                .max_by(|a, b| a.0.hunger.total_cmp(&b.0.hunger));
            let Some((fish, fit)) = hungriest else {
                i += 1;
                continue;
            };
            fish.eat(kind, fit, meal_value(self.food[i].props().nutrition, fit));
            if self.food[i].take_bite() {
                self.food.swap_remove(i);
            }
        }
    }

    /// Algae spreads and thickens at its dampened rate.
    fn algae_away(&mut self, dt: f32, real_dt: f32) {
        let expected = ALGAE_SPAWN_CHANCE_PER_SEC as f32 * real_dt * AWAY_ALGAE;
        for _ in 0..random_round(expected, &mut self.rng) {
            if self.open_algae_count() >= MAX_ALGAE {
                break;
            }
            self.add_algae_patch();
        }
        let structures = self.structures();
        self.sync_structure_algae(&structures);
        self.spawn_structure_algae(real_dt * AWAY_ALGAE, &structures);
        self.grow_algae(dt * AWAY_ALGAE, &structures);
    }

    /// Feed, age and breed the cleanup crew, then place any eggs and
    /// shrimplets. The dead are left for [`Self::bury_invertebrates`].
    fn invertebrates_away(&mut self, dt: f32, ticks: u64) {
        if dt <= 0.0 {
            return;
        }
        let hours = dt / 3600.0;
        let water_rows = self.water_rows();
        let bottom = f32::from(water_rows - 1);
        let chemistry = self.chemistry();
        let mut events = Vec::new();
        for (i, inv) in self.invertebrates.iter_mut().enumerate() {
            let Some(def) = self.registry.species.get(&inv.species_id) else {
                continue;
            };
            if !inv.is_alive() {
                continue;
            }
            // Whatever it was climbing, it has long since come down.
            inv.climb = None;
            inv.airborne = false;
            if inv.surface == Surface::Floor {
                inv.y = bottom;
            }
            forage_away(
                inv,
                def,
                hours,
                &mut self.algae,
                &mut self.food,
                &mut self.waste,
                &mut self.rng,
            );
            inv.grow_older(ticks, self.tick_rate, def);
            let comfort =
                comfort_stress(&def.stats, is_bottom_dweller(&def.movement), &chemistry).0;
            inv.metabolise(dt, def, self.water_quality, comfort, AWAY_PACE);
            if inv.check_death(self.tick_rate, def) {
                continue;
            }
            inv.breed_cooldown = (inv.breed_cooldown - dt).max(0.0);
            match inv.reproduce(def, dt, self.config.breeding_rate, &mut self.rng) {
                InvEvent::None => {}
                event => events.push((i, event)),
            }
            let per_hour = def.stats.waste_per_hour * invertebrates::WASTE_PARTICLES_PER_POINT;
            drop_waste_away(
                &mut inv.waste_timer,
                dt * AWAY_PACE.metabolism,
                per_hour,
                inv.x,
                bottom,
                &mut self.waste,
                &mut self.rng,
            );
        }

        for (i, event) in events {
            // As in live play, a full tank has no room for babies.
            if self.tank_room() == 0 {
                break;
            }
            let parent = &self.invertebrates[i];
            match event {
                InvEvent::Clutch { eggs } => {
                    let y = if self.rng.random_bool(0.5) {
                        0
                    } else {
                        1.min(water_rows - 1)
                    };
                    self.egg_clutches.push(EggClutch {
                        x: clutch_column(parent, self.width),
                        y,
                        species_id: parent.species_id.clone(),
                        eggs,
                        incubate_secs: 0.0,
                        total_secs: SNAIL_EGG_INCUBATION_HOURS * 3600.0,
                        seed: parent.seed,
                    });
                }
                InvEvent::Brood { eggs } => {
                    let (species_id, x) = (parent.species_id.clone(), parent.x);
                    for _ in 0..eggs {
                        let dx = rand_f32(&mut self.rng, -1.5, 1.5);
                        if self.tank_room() == 0
                            || self
                                .spawn_invertebrate_at(&species_id, LifeStage::Fry, x + dx, bottom)
                                .is_none()
                        {
                            break;
                        }
                    }
                }
                InvEvent::None => {}
            }
        }
    }

    /// Record and remove dead invertebrates, as live play does every tick.
    fn bury_invertebrates(&mut self, log: &mut AwayLog) {
        for inv in self.invertebrates.iter().filter(|i| !i.is_alive()) {
            let cause = match self.registry.species.get(&inv.species_id) {
                Some(def) if inv.is_past_lifespan(self.tick_rate, def) => DeathCause::OldAge,
                _ if inv.hunger >= 95.0 => DeathCause::Starvation,
                _ => DeathCause::PoorWater,
            };
            log.death(describe(self, inv.seed, &inv.species_id), cause);
        }
        self.invertebrates.retain(Invertebrate::is_alive);
    }

    /// Apply this step's base decay and debris load, then damp the net fall
    /// in water quality since `before` (see [`AWAY_WATER_FLOOR`]).
    fn foul_water_away(&mut self, before: f32, dt: f32, ticks: u64) {
        let mut load = QUALITY_DECAY_PER_TICK * ticks as f32;
        if self.width > 0 && self.water_rows() > 0 {
            load += self.debris_load_per_hour() * self.config.waste_growth * dt.max(0.0) / 3600.0;
        }
        let after = self.water_quality - load;
        let change = after - before;
        let quality = if change < 0.0 {
            let headroom =
                ((before - AWAY_WATER_FLOOR) / (100.0 - AWAY_WATER_FLOOR)).clamp(0.0, 1.0);
            (before + change * AWAY_WATER_DECLINE * headroom).max(AWAY_WATER_FLOOR.min(before))
        } else {
            after
        };
        if quality.is_finite() {
            self.water_quality = quality.clamp(0.0, 100.0);
        }
    }
}

impl Fish {
    /// Advance a living fish through one coarse step of absence, returning
    /// how it died if it did.
    fn live_away(
        &mut self,
        dt: f32,
        ticks: u64,
        ctx: &StepContext<'_>,
        species: &FishSpeciesDef,
        rng: &mut SmallRng,
    ) -> Option<DeathCause> {
        // Whatever it was doing when the app closed is long over.
        self.idle();
        self.forage_target = None;

        self.grow_older(ticks, ctx.tick_rate, species);
        self.metabolise(dt, ctx, species, AWAY_PACE);
        self.update_sickness(dt * AWAY_SICKNESS, ctx, species, rng);
        self.count_down(dt);
        let cause = self.mortality(ctx.tick_rate, species)?;
        self.die(cause);
        Some(cause)
    }
}

/// What a cleaner finds to eat over `hours` while nobody is watching. It
/// starts on any settled food it likes; then grazers graze algae and
/// scavengers pick up waste.
fn forage_away(
    inv: &mut Invertebrate,
    def: &FishSpeciesDef,
    hours: f32,
    algae: &mut Vec<AlgaePatch>,
    food: &mut Vec<FoodParticle>,
    waste: &mut Vec<Waste>,
    rng: &mut SmallRng,
) {
    let pace = inv.life_stage.speed_scale();
    let rating = def.cleaning.algae_per_hour + def.cleaning.waste_per_hour;
    let bites = random_round(rating * SCAVENGE_PER_RATING * pace * hours, rng);
    for _ in 0..bites {
        let Some((idx, fit)) = food.iter().enumerate().find_map(|(i, f)| {
            f.settled_secs
                .and(appetite(def, f.kind, inv.hunger))
                .map(|fit| (i, fit))
        }) else {
            break;
        };
        inv.eat(&mut food[idx], fit);
        if food[idx].bites == 0 {
            food.swap_remove(idx);
        }
    }
    if let Some(fit) = def.diet_profile.grazing_fit() {
        // A grazer that finds a patch stays until it's gone, as in live play.
        let rating = def.cleaning.algae_per_hour.max(MIN_AWAY_RATING);
        let visits = rating * GRAZE_VISITS_PER_RATING * pace * hours;
        let p = f64::from(1.0 - (-visits).exp()).clamp(0.0, 1.0);
        algae.retain(|patch| {
            let found = rng.random_bool(p);
            if found {
                let value = meal_value(patch.growth.max(0.0) * ALGAE_NUTRITION, fit);
                inv.hunger = (inv.hunger - value).max(0.0);
            }
            !found
        });
    }
    if def.diet_profile.scavenges_detritus {
        let rating = def.cleaning.waste_per_hour.max(MIN_AWAY_RATING);
        let meals = rating * SCAVENGE_PER_RATING * pace * hours;
        for _ in 0..random_round(meals, rng) {
            let Some(idx) = waste.iter().position(|w| w.settled_secs.is_some()) else {
                break;
            };
            waste.swap_remove(idx);
            inv.hunger = (inv.hunger - WASTE_NUTRITION).max(0.0);
        }
    }
}

/// Grazing or scavenging rate assumed for a species whose `cleaning` rating
/// for it is zero.
const MIN_AWAY_RATING: f32 = 0.2;

/// Run a creature's waste timer down by `dt` and drop a settled particle at
/// column `x` each time it runs out, `per_hour` on average.
fn drop_waste_away(
    timer: &mut f32,
    dt: f32,
    per_hour: f32,
    x: f32,
    bottom: f32,
    waste: &mut Vec<Waste>,
    rng: &mut SmallRng,
) {
    if per_hour <= 0.0 || !per_hour.is_finite() {
        return;
    }
    *timer -= dt;
    let mean_interval = 3600.0 / per_hour;
    // Live intervals are minutes long, so one drop per step is the norm; the
    // bound only guards against absurd custom content.
    for _ in 0..8 {
        if *timer > 0.0 {
            break;
        }
        *timer += mean_interval * rng.random_range(0.5..=1.5);
        waste.push(Waste {
            x,
            y: bottom,
            settled_secs: Some(0.0),
        });
    }
    *timer = timer.max(0.0);
}

/// A particle still sinking lands within the step; one already down ages.
fn settle_away(y: &mut f32, settled_secs: &mut Option<f32>, bottom: f32, dt: f32) {
    match settled_secs {
        Some(secs) => *secs += dt,
        None => {
            *y = bottom;
            *settled_secs = Some(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::care::Waste;
    use crate::sim::entities::ColorVariant;

    const HOUR: Duration = Duration::from_secs(3600);

    /// A fresh scratch path for one test's save file.
    fn scratch_path(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("termquarium-storage-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join(SAVE_FILE_NAME)
    }

    fn cleanup(path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// Every number finite and in range, and every entity inside the tank.
    fn assert_sane(world: &World) {
        let finite = |v: f32, what: &str| assert!(v.is_finite(), "{what} = {v}");
        finite(world.water_quality, "water_quality");
        finite(world.temperature_c, "temperature");
        finite(world.temp_baseline_c, "temp baseline");
        finite(world.ph, "pH");
        finite(world.ammonia, "ammonia");
        finite(world.nitrate, "nitrate");
        finite(world.clock_secs, "clock");
        assert!((PH_MIN..=PH_MAX).contains(&world.ph), "pH {}", world.ph);
        assert!(
            (0.0..=8.0).contains(&world.ammonia),
            "NH3 {}",
            world.ammonia
        );
        assert!(
            (0.0..=80.0).contains(&world.nitrate),
            "NO3 {}",
            world.nitrate
        );
        assert!((0.0..=100.0).contains(&world.water_quality));
        assert!((TEMP_MIN..=TEMP_MAX).contains(&world.temperature_c));
        assert!(world.tank_points.is_finite() && world.tank_points >= 0.0);
        assert!(world.tank_points <= MAX_TANK_POINTS);
        let (max_x, bottom) = (
            f32::from(world.width.saturating_sub(1)),
            f32::from(world.water_rows().saturating_sub(1)),
        );
        for f in &world.fish {
            for (v, what) in [
                (f.x, "fish x"),
                (f.y, "fish y"),
                (f.vx, "fish vx"),
                (f.vy, "fish vy"),
                (f.hunger, "fish hunger"),
                (f.health, "fish health"),
                (f.starving_secs, "fish starving_secs"),
                (f.waste_timer, "fish waste_timer"),
                (f.breed_cooldown, "fish breed_cooldown"),
                (f.hunt_cooldown, "fish hunt_cooldown"),
                (f.behavior_cooldown, "fish behavior_cooldown"),
                (f.kin_grace_secs, "fish kin_grace_secs"),
                (f.stress, "fish stress"),
                (f.fin_damage, "fish fin_damage"),
                (f.nutrition_variety, "fish nutrition_variety"),
            ] {
                finite(v, what);
            }
            assert!((0.0..=100.0).contains(&f.hunger) && (0.0..=100.0).contains(&f.health));
            assert!((0.0..=max_x).contains(&f.x) && (0.0..=bottom).contains(&f.y));
            if let Some(s) = f.sickness {
                finite(s.severity, "severity");
                assert!(s.severity > 0.0 && s.severity <= 1.0);
            }
        }
        for inv in &world.invertebrates {
            assert!(inv.is_alive(), "dead invertebrates should be removed");
            for (v, what) in [
                (inv.x, "inv x"),
                (inv.y, "inv y"),
                (inv.hunger, "inv hunger"),
                (inv.health, "inv health"),
                (inv.waste_timer, "inv waste_timer"),
                (inv.berry_secs, "inv berry_secs"),
            ] {
                finite(v, what);
            }
            assert!((0.0..=100.0).contains(&inv.hunger) && (0.0..=100.0).contains(&inv.health));
            assert!((0.0..=max_x).contains(&inv.x) && (0.0..=bottom).contains(&inv.y));
        }
        for patch in &world.algae {
            finite(patch.growth, "algae growth");
            assert!((0.0..=1.0).contains(&patch.growth));
            assert!(patch.x < world.width && patch.y < world.water_rows());
        }
        for clutch in &world.egg_clutches {
            finite(clutch.incubate_secs, "clutch timer");
        }
        for nest in &world.nests {
            finite(nest.incubate_secs, "nest timer");
            finite(nest.guard_left.unwrap_or(0.0), "nest guard");
        }
        let ids: std::collections::HashSet<u64> = world.fish.iter().map(|f| f.id).collect();
        for f in &world.fish {
            if let Some(mate) = f.mate {
                assert!(
                    ids.contains(&mate),
                    "fish {} bonded to missing {mate}",
                    f.id
                );
            }
        }
        for plant in &world.plants {
            finite(plant.growth, "plant growth");
            finite(plant.age_secs, "plant age");
        }
        let particles = world
            .food
            .iter()
            .map(|p| (p.x, p.y, p.settled_secs))
            .chain(world.waste.iter().map(|p| (p.x, p.y, p.settled_secs)));
        for (x, y, settled) in particles {
            finite(x, "particle x");
            finite(y, "particle y");
            finite(settled.unwrap_or(0.0), "particle settled_secs");
            assert!((0.0..=max_x).contains(&x) && (0.0..=bottom).contains(&y));
        }
    }

    fn living(world: &World) -> usize {
        world.living_population()
    }

    /// Load without catching up: the world at its saved size, and when it was saved.
    fn load(
        path: &Path,
        config: SimulationConfig,
        registry: ContentRegistry,
    ) -> Result<Option<(World, u64)>, LoadError> {
        Ok(read_save(path)?.map(|save| {
            let saved_at = save.saved_at;
            (save.into_world(config, registry), saved_at)
        }))
    }

    #[test]
    fn twelve_hours_away_catches_up_without_panics_or_nans() {
        for seed in 0..8 {
            let mut world = World::with_seed(80, 24, seed);
            // Leave some food and waste about, as a real session would.
            world.feed(crate::content::FoodKind::Flakes);
            let bottom = f32::from(world.water_rows() - 1);
            for i in 0..10u16 {
                world.waste.push(Waste {
                    x: f32::from(i * 7),
                    y: bottom,
                    settled_secs: Some(30.0),
                });
            }
            let tick_before = world.tick;
            let ages: Vec<u64> = world.fish.iter().map(|f| f.age_ticks).collect();
            let alive_before = living(&world);

            let report = world.catch_up(12 * HOUR);
            assert_sane(&world);

            let ticks = 12 * 3600 * u64::from(world.tick_rate);
            assert_eq!(world.tick, tick_before + ticks, "seed {seed}");
            for (fish, before) in world.fish.iter().zip(ages) {
                if fish.is_alive() {
                    assert_eq!(fish.age_ticks, before + ticks, "fish aged in real time");
                }
            }
            assert_eq!(report.simulated, 12 * HOUR);
            assert!(!report.capped());
            assert!(
                report.water_after < report.water_before,
                "the water got dirtier"
            );
            assert!(report.water_after >= AWAY_WATER_FLOOR - 1e-3);
            assert!(report.tank_points_earned > 0.0);
            assert!(
                living(&world) * 2 >= alive_before,
                "seed {seed}: 12 hours away shouldn't kill half the tank ({} of {alive_before} left)",
                living(&world)
            );
            assert!(world.notice().is_none());
            assert!(world.hearts.is_empty());

            // And the tank carries on normally afterwards.
            for _ in 0..2_000 {
                world.step();
            }
            assert_sane(&world);
        }
    }

    #[test]
    fn harsh_settings_catch_up_without_panics_or_nans() {
        let config = SimulationConfig {
            simulation_speed: 100.0,
            hunger_decay: 100.0,
            waste_growth: 100.0,
            algae_growth: 100.0,
            sickness_chance: 100.0,
            breeding_rate: 100.0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(80, 24, 3, config, ContentRegistry::builtin());
        let report = world.catch_up(12 * HOUR);
        assert_sane(&world);
        assert_eq!(report.simulated, 12 * HOUR);
    }

    #[test]
    fn a_full_day_away_is_not_a_wipeout() {
        for seed in 0..8 {
            let mut world = World::with_seed(80, 24, seed);
            let alive_before = living(&world);
            let report = world.catch_up(24 * HOUR);
            assert_sane(&world);
            assert!(
                living(&world) * 3 >= alive_before * 2,
                "seed {seed}: lost too much in a day ({} of {alive_before} left; deaths {:?})",
                living(&world),
                report.deaths
            );
            assert!(world.fish.iter().any(Fish::is_alive));
        }
    }

    #[test]
    fn the_tank_moves_on_while_away() {
        let mut world = World::with_seed(80, 24, 11);
        let growth_before: f32 = world.plants.iter().map(|p| p.growth).sum();
        let hunger_before: f32 = world.fish.iter().map(|f| f.hunger).sum();
        let report = world.catch_up(24 * HOUR);

        let growth_after: f32 = world.plants.iter().map(|p| p.growth).sum();
        let hunger_after: f32 = world
            .fish
            .iter()
            .filter(|f| f.is_alive())
            .map(|f| f.hunger)
            .sum();
        assert!(growth_after > growth_before, "plants grow while away");
        assert!(
            hunger_after > hunger_before * 0.5,
            "fish get hungry while away"
        );
        assert!(report.algae_after > 0, "algae appears while away");
        assert!(world.water_quality < 100.0);
    }

    #[test]
    fn a_long_absence_brings_births_and_milestones() {
        // Over a few days some of the starter tank grows up and breeds.
        let config = SimulationConfig {
            offline_catchup_cap_hours: 24 * 7,
            ..Default::default()
        };
        let mut births = 0;
        let mut milestones = 0;
        for seed in 0..6 {
            let mut world = World::with_config_and_registry(
                80,
                24,
                seed,
                config.clone(),
                ContentRegistry::builtin(),
            );
            let report = world.catch_up(72 * HOUR);
            assert_sane(&world);
            births += report.births.iter().map(|(_, n)| n).sum::<usize>();
            milestones += report.milestones.len();
        }
        assert!(births > 0, "three days should bring some births");
        assert!(milestones > 0, "three days should bring some growth");
    }

    #[test]
    fn deaths_are_reported_by_name_and_cause() {
        let mut world = World::with_seed(80, 24, 5);
        let old = world
            .fish
            .iter_mut()
            .find(|f| f.species_id == "neon_tetra" && f.life_stage == LifeStage::Adult)
            .unwrap();
        // Hours from the end of its lifespan.
        old.age_ticks = (599.0 * 3600.0 * 10.0) as u64;
        let name = creature_name(old.seed);
        let report = world.catch_up(3 * HOUR);
        assert!(
            report
                .deaths
                .contains(&format!("{name} the neon tetra (old age)")),
            "{:?}",
            report.deaths
        );
        // The corpse waits at the surface to be netted out.
        assert!(world.fish.iter().any(|f| !f.is_alive()));
    }

    #[test]
    fn hungry_fish_eat_leftover_flakes() {
        let mut world = World::with_seed(80, 24, 6);
        world.invertebrates.clear();
        for fish in &mut world.fish {
            fish.hunger = 80.0;
        }
        world.feed(crate::content::FoodKind::Flakes);
        assert!(!world.food.is_empty());
        world.catch_up(Duration::from_secs(120));
        assert!(world.food.is_empty());
        assert!(world.fish.iter().any(|f| f.hunger < 80.0));
    }

    #[test]
    fn catch_up_is_capped() {
        let mut world = World::with_seed(80, 24, 7);
        let report = world.catch_up(100 * HOUR);
        let cap = world.config.offline_catchup_cap();
        assert_eq!(report.away, 100 * HOUR);
        assert_eq!(report.simulated, cap);
        assert!(report.capped());
        assert_eq!(world.tick, cap.as_secs() * u64::from(world.tick_rate));
    }

    #[test]
    fn catch_up_can_be_disabled() {
        let config = SimulationConfig {
            offline_catchup_cap_hours: 0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(80, 24, 8, config, ContentRegistry::builtin());
        let report = world.catch_up(10 * HOUR);
        assert_eq!(world.tick, 0);
        assert_eq!(report.simulated, Duration::ZERO);
        assert_eq!(report.water_after, report.water_before);
    }

    #[test]
    fn a_paused_tank_does_not_age() {
        let config = SimulationConfig {
            simulation_speed: 0.0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(80, 24, 9, config, ContentRegistry::builtin());
        let ages: Vec<u64> = world.fish.iter().map(|f| f.age_ticks).collect();
        world.catch_up(5 * HOUR);
        assert_sane(&world);
        assert_eq!(
            ages,
            world.fish.iter().map(|f| f.age_ticks).collect::<Vec<_>>()
        );
    }

    #[test]
    fn catching_up_in_a_tank_with_no_water_is_safe() {
        for (w, h) in [(0, 0), (1, 1), (5, 2), (0, 20), (20, 0)] {
            let mut world = World::with_seed(w, h, 10);
            world.catch_up(12 * HOUR);
            assert_sane(&world);
        }
    }

    #[test]
    fn save_and_load_round_trip() {
        let path = scratch_path("round-trip");
        let mut world = World::with_seed(80, 24, 12);
        for _ in 0..500 {
            world.step();
        }
        world.feed(crate::content::FoodKind::Flakes);
        world.feed(crate::content::FoodKind::Wafers);
        world.adjust_heater(3);
        world.fish[0].stress = 42.0;
        world.fish[0].nutrition_variety = 33.0;
        world.fish[0].diet.conditioning = 50.0;
        world.tank_points = 123.5;
        world.obstacles.push(Obstacle {
            x: 10.0,
            y: 5.0,
            width: 4.0,
            height: 3.0,
        });
        save(&world, &path, 1_700_000_000).unwrap();
        assert!(
            !path.with_extension("json.tmp").exists(),
            "temp file cleaned up"
        );

        let (loaded, saved_at) = load(
            &path,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
        )
        .unwrap()
        .expect("a save was written");
        assert_eq!(saved_at, 1_700_000_000);
        assert_eq!(loaded.tick, world.tick);
        assert_eq!((loaded.width, loaded.height), (world.width, world.height));
        assert_eq!(loaded.water_quality, world.water_quality);
        assert_eq!(loaded.temperature_c, world.temperature_c);
        assert_eq!(loaded.heater_setpoint_c, world.heater_setpoint_c);
        assert_eq!(loaded.ammonia, world.ammonia);
        assert_eq!(loaded.tank_points, world.tank_points);
        assert_eq!(loaded.fish, world.fish);
        assert_eq!(loaded.egg_clutches, world.egg_clutches);
        assert_eq!(loaded.food, world.food);
        assert_eq!(loaded.waste, world.waste);
        assert_eq!(loaded.algae, world.algae);
        assert_eq!(loaded.plants, world.plants);
        assert_eq!(loaded.obstacles, world.obstacles);
        assert_eq!(loaded.substrate_seed, world.substrate_seed);
        assert_eq!(loaded.next_fish_id, world.next_fish_id);
        assert_eq!(loaded.next_plant_id, world.next_plant_id);
        // Loading re-clamps the tank, which drops each cleaner's current
        // target; everything else about them survives.
        let strip = |w: &World| -> Vec<Invertebrate> {
            let mut invs = w.invertebrates.clone();
            for inv in &mut invs {
                inv.target = None;
            }
            invs
        };
        assert_eq!(strip(&loaded), strip(&world));
        cleanup(&path);
    }

    #[test]
    fn saves_from_before_food_types_and_the_heater_still_load() {
        let path = scratch_path("pre-food-types");
        let mut world = World::with_seed(80, 24, 15);
        world.feed(crate::content::FoodKind::Flakes);
        save(&world, &path, 1_700_000_000).unwrap();

        // Strip everything this version added, as an older build wrote it.
        let mut json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        json.as_object_mut().unwrap().remove("heater_setpoint");
        for food in json["food"].as_array_mut().unwrap() {
            let food = food.as_object_mut().unwrap();
            for key in ["kind", "float_secs", "bites"] {
                food.remove(key);
            }
        }
        for fish in json["fish"].as_array_mut().unwrap() {
            let fish = fish.as_object_mut().unwrap();
            for key in ["stress", "nutrition_variety", "diet", "growth_lag_ticks"] {
                fish.remove(key);
            }
        }
        for inv in json["invertebrates"].as_array_mut().unwrap() {
            inv.as_object_mut().unwrap().remove("stress");
        }
        fs::write(&path, json.to_string()).unwrap();

        let (loaded, _) = load(
            &path,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
        )
        .unwrap()
        .expect("an older save still loads");
        assert_eq!(loaded.heater_setpoint_c, HEATER_DEFAULT_C);
        assert!(!loaded.food.is_empty());
        assert!(
            loaded
                .food
                .iter()
                .all(|f| f.kind == crate::content::FoodKind::Flakes && f.bites == 1)
        );
        for fish in &loaded.fish {
            assert_eq!(fish.stress, 0.0);
            assert_eq!(
                fish.nutrition_variety,
                crate::sim::nutrition::DEFAULT_VARIETY
            );
        }
        cleanup(&path);
    }

    #[test]
    fn away_fish_feel_the_water_and_the_heater_still_works() {
        let mut world = World::with_seed(80, 24, 16);
        world.adjust_heater(-10);
        world.catch_up(2 * HOUR);
        assert!(
            (world.temperature_c - HEATER_MIN_C).abs() < 0.3,
            "the water should have cooled to the heater setting: {}",
            world.temperature_c
        );
        // Angelfish like it warm, so a 20 °C tank stresses them.
        let angel = world
            .fish
            .iter()
            .find(|f| f.is_alive() && f.species_id == "angelfish")
            .expect("an angelfish survived two hours");
        assert!(angel.stress > 50.0, "angelfish stress {}", angel.stress);
    }

    #[test]
    fn restore_starts_fresh_then_catches_up_a_saved_tank() {
        let path = scratch_path("restore");
        let fresh = restore(
            Some(&path),
            80,
            24,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
            1_000_000,
        );
        assert!(fresh.report.is_none() && fresh.warning.is_none() && fresh.can_save);
        assert!(!fresh.world.fish.is_empty(), "a new tank gets starter fish");

        save(&fresh.world, &path, 1_000_000).unwrap();
        let back = restore(
            Some(&path),
            100,
            30,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
            1_000_000 + 12 * 3600,
        );
        let report = back.report.expect("12 hours away gets a summary");
        assert_eq!(report.away, 12 * HOUR);
        assert_eq!((back.world.width, back.world.height), (100, 30));
        assert_eq!(back.world.tick, fresh.world.tick + 12 * 3600 * 10);
        assert_sane(&back.world);

        // A quick restart catches up silently.
        let quick = restore(
            Some(&path),
            80,
            24,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
            1_000_000 + 5,
        );
        assert!(quick.report.is_none());
        // A clock that went backwards counts as no time away.
        let skewed = restore(
            Some(&path),
            80,
            24,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
            10,
        );
        assert!(skewed.report.is_none());
        assert_eq!(skewed.world.tick, fresh.world.tick);
        cleanup(&path);
    }

    #[test]
    fn an_unreadable_save_is_moved_aside_not_overwritten() {
        let path = scratch_path("corrupt");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{ not json").unwrap();
        let restored = restore(
            Some(&path),
            80,
            24,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
            42,
        );
        let warning = restored.warning.expect("the player is told");
        assert!(warning.contains("unreadable-42"), "{warning}");
        assert!(restored.can_save);
        assert!(!path.exists());
        let backup = path.with_file_name("save.unreadable-42.json");
        assert_eq!(fs::read_to_string(backup).unwrap(), "{ not json");
        assert!(!restored.world.fish.is_empty(), "a fresh tank instead");
        cleanup(&path);
    }

    #[test]
    fn a_save_from_a_newer_version_is_refused() {
        let path = scratch_path("too-new");
        let world = World::with_seed(40, 12, 13);
        save(&world, &path, 1).unwrap();
        let text = fs::read_to_string(&path).unwrap().replacen(
            &format!("\"version\":{SAVE_VERSION}"),
            &format!("\"version\":{}", SAVE_VERSION + 1),
            1,
        );
        fs::write(&path, text).unwrap();
        let err = load(
            &path,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
        )
        .expect_err("refused");
        assert!(matches!(err, LoadError::TooNew(v) if v == SAVE_VERSION + 1));
        cleanup(&path);
    }

    #[test]
    fn no_save_path_means_no_saving() {
        let restored = restore(
            None,
            80,
            24,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
            0,
        );
        assert!(!restored.can_save);
        assert!(restored.warning.is_some());
    }

    // ── Complete v1 state and offline catch-up ──────────────────────────────

    /// A save written by the last release before behaviours, nests, food
    /// types, pair bonds and the active food were saved.
    const LEGACY_SAVE: &str = include_str!("testdata/save_v1_before_behaviors.json");

    /// A tank with every kind of state set away from its default.
    fn busy_world() -> World {
        let mut world = World::with_seed(80, 24, 40);
        for _ in 0..300 {
            world.step();
        }
        world.place_decoration("driftwood", 50).unwrap();
        world.feed(FoodKind::Bloodworms);
        world.active_food = FoodKind::Veggie;
        world.config.free_build = true;
        world.adjust_heater(2);
        world.temperature_c = 24.3;
        world.temp_baseline_c = 24.9;
        world.ph = 6.7;
        world.ammonia = 0.6;
        world.nitrate = 23.0;
        world.water_quality = 81.5;
        world.clock_secs = 12_345.0;
        world.tank_points = 77.25;
        world.medicine_cooldown_ticks = 40;
        let ids: Vec<u64> = world.fish.iter().map(|f| f.id).collect();
        {
            let f = &mut world.fish[0];
            f.mate = Some(ids[1]);
            f.fin_damage = 35.0;
            f.stress = 22.0;
            f.territory = Some((12.0, 6.0));
            f.clutches_laid = 2;
            f.behavior_cooldown = 9.0;
            f.color_variant = crate::sim::entities::ColorVariant::Albino;
        }
        world.fish[1].mate = Some(ids[0]);
        world.nests.push(FishNest {
            species_id: world.fish[0].species_id.clone(),
            x: 20.0,
            y: 10.0,
            parents: [ids[0], ids[1]],
            eggs: 12,
            incubate_secs: 30.0,
            guard_left: None,
            first_clutch: true,
            variants: [world.fish[0].color_variant, world.fish[1].color_variant],
            generation: 1,
        });
        world.egg_clutches.push(EggClutch {
            x: 5,
            y: 0,
            species_id: "mystery_snail".into(),
            eggs: 6,
            incubate_secs: 100.0,
            total_secs: SNAIL_EGG_INCUBATION_HOURS * 3600.0,
            seed: 9,
        });
        world.add_algae_patch();
        let structures = world.structures();
        world.add_structure_algae(&structures);
        world
    }

    #[test]
    fn sculpted_substrate_round_trips_and_old_saves_stay_flat() {
        use crate::sim::terrain::Sculpt;
        let path = scratch_path("terrain");
        let mut world = World::with_seed(80, 24, 41);
        for _ in 0..4 {
            world.sculpt(30, Sculpt::Raise, 3);
        }
        let profile = world.terrain_profile();
        assert!(profile.iter().any(|&h| h > 0));
        save(&world, &path, 1_700_000_000).unwrap();
        let (loaded, _) = load(
            &path,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
        )
        .unwrap()
        .expect("a save was written");
        assert_eq!(loaded.terrain_profile(), profile);

        // A save from before substrate sculpting has no `terrain` at all.
        fs::write(&path, LEGACY_SAVE).unwrap();
        let (legacy, _) = load(
            &path,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
        )
        .unwrap()
        .expect("the legacy save loads");
        assert!(!legacy.has_terrain());
    }

    #[test]
    fn hand_edited_terrain_is_clamped() {
        let path = scratch_path("terrain-clamp");
        let mut world = World::with_seed(80, 24, 42);
        world.terrain = vec![255; 200];
        save(&world, &path, 1_700_000_000).unwrap();
        let (loaded, _) = load(
            &path,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
        )
        .unwrap()
        .expect("a save was written");
        let cap = loaded.terrain_cap();
        assert!(cap > 0);
        assert!(loaded.terrain_profile().iter().all(|&h| h == cap));
    }

    #[test]
    fn the_complete_tank_state_round_trips_through_save_json() {
        let path = scratch_path("complete-state");
        let world = busy_world();
        save(&world, &path, 1_700_000_000).unwrap();

        // Settings are reloaded separately on start-up; the save's own
        // Free-Build flag wins over them.
        let (loaded, _) = load(
            &path,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
        )
        .unwrap()
        .expect("a save was written");
        assert_eq!(loaded.tick, world.tick);
        assert_eq!(loaded.tick_rate, world.tick_rate);
        assert_eq!(loaded.temperature_c, world.temperature_c);
        assert_eq!(loaded.heater_setpoint_c, world.heater_setpoint_c);
        assert_eq!(loaded.temp_baseline_c, world.temp_baseline_c);
        assert_eq!(loaded.water_quality, world.water_quality);
        assert_eq!(loaded.ph, world.ph);
        assert_eq!(loaded.ammonia, world.ammonia);
        assert_eq!(loaded.nitrate, world.nitrate);
        assert_eq!(loaded.clock_secs, world.clock_secs);
        assert_eq!(loaded.tank_points, world.tank_points);
        assert_eq!(
            loaded.medicine_cooldown_ticks,
            world.medicine_cooldown_ticks
        );
        assert_eq!(loaded.active_food, FoodKind::Veggie);
        assert!(loaded.config.free_build, "sandbox state is saved");
        assert_eq!(loaded.fish, world.fish, "behaviour, bonds, fins, variants");
        assert_eq!(loaded.nests, world.nests);
        assert_eq!(loaded.egg_clutches, world.egg_clutches);
        assert_eq!(loaded.plants, world.plants);
        assert_eq!(loaded.decorations, world.decorations);
        assert_eq!(loaded.obstacles, world.obstacles);
        assert_eq!(loaded.food, world.food);
        assert_eq!(loaded.waste, world.waste);
        assert_eq!(loaded.algae, world.algae);
        assert_eq!(
            (loaded.next_fish_id, loaded.next_invertebrate_id),
            (world.next_fish_id, world.next_invertebrate_id)
        );
        assert_eq!(
            (loaded.next_plant_id, loaded.next_decor_id),
            (world.next_plant_id, world.next_decor_id)
        );
        assert_eq!(loaded.flora_seeded_to, world.flora_seeded_to);
        assert_eq!(loaded.substrate_seed, world.substrate_seed);
        assert_eq!(loaded.invertebrates.len(), world.invertebrates.len());
        assert_sane(&loaded);

        // Saving what was loaded writes the same file again.
        let again = scratch_path("complete-state-again");
        save(&loaded, &again, 1_700_000_000).unwrap();
        let (reloaded, _) = load(
            &again,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            fs::read_to_string(&again).unwrap(),
            {
                save(&reloaded, &again, 1_700_000_000).unwrap();
                fs::read_to_string(&again).unwrap()
            },
            "save -> load -> save is stable"
        );
        cleanup(&path);
        cleanup(&again);
    }

    #[test]
    fn a_save_from_the_previous_release_loads_with_defaults_and_catches_up() {
        let path = scratch_path("legacy");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, LEGACY_SAVE).unwrap();
        let config = SimulationConfig {
            free_build: true,
            ..Default::default()
        };
        let (mut world, saved_at) = load(&path, config, ContentRegistry::builtin())
            .unwrap()
            .expect("the old save still loads");
        assert_eq!(saved_at, 1_700_000_000);
        assert!(!world.fish.is_empty() && !world.plants.is_empty());
        assert_eq!(world.active_food, FoodKind::Flakes, "new field defaults");
        assert!(world.config.free_build, "no saved flag keeps the settings'");
        assert!(world.nests.is_empty());
        for fish in &world.fish {
            assert_eq!(fish.mate, None);
            assert_eq!(fish.fin_damage, 0.0);
            assert_eq!(fish.territory, None);
        }
        assert_eq!(world.temp_baseline_c, world.temperature_c);
        assert_sane(&world);

        let report = world.catch_up(8 * HOUR);
        assert_eq!(report.simulated, 8 * HOUR);
        assert_sane(&world);
        // And restore() handles it end to end.
        let restored = restore(
            Some(&path),
            100,
            30,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
            1_700_000_000 + 5 * 3600,
        );
        assert!(restored.warning.is_none(), "{:?}", restored.warning);
        assert!(restored.report.is_some());
        assert_sane(&restored.world);
        cleanup(&path);
    }

    #[test]
    fn a_busy_tank_catches_up_for_days_without_panics_or_nans() {
        let config = SimulationConfig {
            offline_catchup_cap_hours: 24 * 4,
            ..Default::default()
        };
        for seed in 0..4 {
            let mut world = busy_world();
            world.config = config.clone();
            world.substrate_seed = seed;
            let report = world.catch_up(96 * HOUR);
            assert_sane(&world);
            for v in [
                report.water_after,
                report.ph_after,
                report.ammonia_after,
                report.nitrate_after,
                report.plant_growth_after,
                report.plant_growth_percent(),
            ] {
                assert!(v.is_finite(), "seed {seed}: report value {v}");
            }
            assert!(report.tank_points_earned.is_finite());
            assert!(world.temp_baseline_c == world.temperature_c);
            for _ in 0..1_000 {
                world.step();
            }
            assert_sane(&world);
        }
    }

    #[test]
    fn driftwood_softens_the_water_while_away() {
        let mut world = World::with_seed(80, 24, 41);
        world.decorations.clear();
        world.ph = PH_NEUTRAL;
        world.place_decoration("driftwood", 30).unwrap();
        let report = world.catch_up(24 * HOUR);
        assert_eq!(report.ph_before, PH_NEUTRAL);
        assert!(
            report.ph_after < 6.9 && report.ph_after >= PH_MIN,
            "tannins should lower pH while away: {}",
            report.ph_after
        );

        // With no hardscape the buffer pulls an acidic tank back to neutral.
        let mut bare = World::with_seed(80, 24, 41);
        bare.decorations.clear();
        bare.ph = 6.0;
        bare.catch_up(24 * HOUR);
        assert!(bare.ph > 6.5, "pH buffered back toward 7: {}", bare.ph);
    }

    #[test]
    fn the_nitrogen_cycle_runs_while_away_and_follows_waste_growth() {
        let dirty = |waste_growth: f32| {
            let config = SimulationConfig {
                waste_growth,
                ..Default::default()
            };
            let mut world =
                World::with_config_and_registry(80, 24, 42, config, ContentRegistry::builtin());
            world.plants.clear();
            world.ammonia = 0.0;
            world.nitrate = 5.0;
            let bottom = f32::from(world.water_rows() - 1);
            for i in 0..60u16 {
                world.waste.push(Waste {
                    x: f32::from(i),
                    y: bottom,
                    settled_secs: Some(0.0),
                });
            }
            let report = world.catch_up(HOUR);
            assert_sane(&world);
            report
        };
        let report = dirty(1.0);
        assert!(
            report.ammonia_after > 0.05,
            "rotting waste releases ammonia"
        );
        assert!(
            report.nitrate_after > report.nitrate_before,
            "biofilter makes nitrate"
        );
        let off = dirty(0.0);
        assert!(off.ammonia_after < report.ammonia_after * 0.5);
        assert!(off.nitrate_after < report.nitrate_after);
    }

    #[test]
    fn plants_grow_and_overgrow_while_away() {
        let mut world = World::with_seed(80, 24, 43);
        let report = world.catch_up(24 * HOUR);
        assert!(report.plant_growth_after > report.plant_growth_before);
        assert!(report.plant_growth_percent() > 0.0);
        assert_eq!(report.plants_overgrown, world.overgrown_plant_count());
    }

    /// A tank with no cover, a hungry adult angelfish, and exposed fry.
    fn hunting_ground(predation_enabled: bool) -> World {
        let config = SimulationConfig {
            predation_enabled,
            breeding_rate: 0.0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(80, 24, 44, config, ContentRegistry::builtin());
        world.fish.clear();
        world.invertebrates.clear();
        world.plants.clear();
        world.decorations.clear();
        world.obstacles.clear();
        let angel = world
            .spawn_fish("angelfish", LifeStage::Adult, ColorVariant::Standard)
            .unwrap();
        for _ in 0..8 {
            world.spawn_fish("guppy", LifeStage::Fry, ColorVariant::Standard);
        }
        for _ in 0..3 {
            world.spawn_fish("neon_tetra", LifeStage::Adult, ColorVariant::Standard);
        }
        let hunter = world.fish.iter_mut().find(|f| f.id == angel).unwrap();
        hunter.hunger = 75.0;
        world
    }

    #[test]
    fn hungry_hunters_take_exposed_fry_while_away() {
        let mut eaten = 0;
        for seed in 0..4 {
            let mut world = hunting_ground(true);
            world.rng = rand::SeedableRng::seed_from_u64(seed);
            let report = world.catch_up(6 * HOUR);
            assert_sane(&world);
            eaten += report.eaten;
            assert!(
                report
                    .deaths
                    .iter()
                    .filter(|d| d.contains("eaten by"))
                    .count()
                    == report.eaten
            );
            // Grown fish are never stalked while nobody watches.
            assert!(
                report
                    .deaths
                    .iter()
                    .all(|d| !d.starts_with("a neon tetra ("))
            );
        }
        assert!(eaten > 0, "hungry angelfish should catch some exposed fry");

        let mut safe = hunting_ground(false);
        let report = safe.catch_up(6 * HOUR);
        assert_eq!(report.eaten, 0, "predation can be turned off");
    }

    #[test]
    fn fin_nippers_keep_nipping_while_away() {
        let mut world = World::with_seed(80, 24, 45);
        world.fish.clear();
        let mut def = world.registry.species.get("neon_tetra").unwrap().clone();
        def.id = "nippy_tetra".into();
        def.social.fin_nipper = true;
        world.registry.species.insert_for_test(def);
        for _ in 0..4 {
            world.spawn_fish("nippy_tetra", LifeStage::Adult, ColorVariant::Standard);
        }
        for _ in 0..2 {
            world.spawn_fish("angelfish", LifeStage::Adult, ColorVariant::Standard);
        }
        let report = world.catch_up(6 * HOUR);
        assert_sane(&world);
        assert!(report.fins_nipped > 0, "nippers should go after the angels");
        // Without any long-finned tankmate there is nobody to nip.
        world.fish.retain(|f| f.species_id == "nippy_tetra");
        assert_eq!(world.catch_up(6 * HOUR).fins_nipped, 0);
    }

    #[test]
    fn bonded_pairs_stay_faithful_while_away() {
        let config = SimulationConfig {
            breeding_rate: 50.0,
            predation_enabled: false,
            offline_catchup_cap_hours: 72,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(100, 30, 46, config, ContentRegistry::builtin());
        world.fish.clear();
        // Angelfish bond for life; this strain has room for a family.
        let mut def = world.registry.species.get("angelfish").unwrap().clone();
        def.id = "pair_angel".into();
        def.max_population = 0;
        def.breeding.chance_per_hour = 2.0;
        assert!(bonds_for_life(&def));
        world.registry.species.insert_for_test(def);
        let ids: Vec<u64> = (0..4)
            .filter_map(|_| {
                world.spawn_fish("pair_angel", LifeStage::Adult, ColorVariant::Standard)
            })
            .collect();
        let pairs = [(ids[0], ids[3]), (ids[1], ids[2])];
        for &(a, b) in &pairs {
            world.fish.iter_mut().find(|f| f.id == a).unwrap().mate = Some(b);
            world.fish.iter_mut().find(|f| f.id == b).unwrap().mate = Some(a);
        }
        for f in &mut world.fish {
            f.hunger = 0.0;
            f.breed_cooldown = 0.0;
        }
        // ids[3] won't breed again, so its mate ids[0] must stay single.
        world
            .fish
            .iter_mut()
            .find(|f| f.id == ids[3])
            .unwrap()
            .breed_cooldown = 1e9;
        // Short enough that the pairs are still fed enough to breed.
        let report = world.catch_up(4 * HOUR);
        assert!(
            world
                .fish
                .iter()
                .all(|f| f.parents.is_none_or(|p| !p.contains(&ids[0]))),
            "a bonded fish whose mate can't breed must not pair with another"
        );
        assert_sane(&world);
        for &(a, b) in &pairs {
            let mate_of = |id| world.fish.iter().find(|f| f.id == id).and_then(|f| f.mate);
            let both_alive = [a, b]
                .iter()
                .all(|&id| world.fish.iter().any(|f| f.id == id && f.is_alive()));
            if both_alive {
                assert_eq!(mate_of(a), Some(b));
                assert_eq!(mate_of(b), Some(a));
            }
        }
        // Every fry has one of the two bonded pairs as parents.
        for fry in world.fish.iter().filter(|f| f.parents.is_some()) {
            let mut p = fry.parents.unwrap();
            p.sort();
            assert!(
                pairs.iter().any(|&(a, b)| {
                    let mut q = [a, b];
                    q.sort();
                    p == q
                }),
                "fry parents {p:?} break a pair bond"
            );
        }
        assert!(
            report.births.iter().any(|(id, _)| id.contains("ngel")) || !world.nests.is_empty(),
            "the faithful pair should breed: {:?}",
            report.births
        );
    }
}
