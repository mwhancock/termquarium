//! Fish entities, life stages, and organic steering simulation.

use std::f32::consts::TAU;

use rand::RngExt;
use rand::rngs::SmallRng;
use serde::{Deserialize, Serialize};

use crate::content::{
    FishSpeciesDef, LocomotionStyle, PredationStyle, SocialMode, SpeciesStats, SwimZone,
};
use crate::sim::chemistry::{STRESS_HARMFUL, diet_stress, relax_stress, stress_drain_per_hour};
use crate::sim::config::SimulationConfig;
use crate::sim::nutrition::{DEFAULT_VARIETY, DietLog};
use crate::sim::surface::{CONTACT_REACH, Contact, WallSide};

/// Horizontal direction a fish is facing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Facing {
    Left,
    Right,
}

/// Colour tint applied on top of a species' base palette.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorVariant {
    #[default]
    Standard,
    Gold,
    Albino,
    Pastel,
}

/// Developmental stage of a fish, affecting speed and sprite complexity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum LifeStage {
    Fry,
    Juvenile,
    Adult,
    Elder,
}

impl LifeStage {
    /// Compute the life stage corresponding to `age_ticks` for a species.
    pub fn from_age(age_ticks: u64, tick_rate: u32, stats: &SpeciesStats) -> Self {
        let ticks_per_hour = tick_rate.max(1) as f32 * 3600.0;
        let age_hours = age_ticks as f32 / ticks_per_hour;
        if age_hours < stats.maturity_hours * 0.25 {
            Self::Fry
        } else if age_hours < stats.maturity_hours {
            Self::Juvenile
        } else if age_hours < stats.lifespan_hours * 0.80 {
            Self::Adult
        } else {
            Self::Elder
        }
    }

    /// A representative starting age in ticks for spawning a fish at `self`.
    pub fn initial_age_ticks(self, tick_rate: u32, stats: &SpeciesStats) -> u64 {
        let ticks_per_hour = tick_rate.max(1) as f64 * 3600.0;
        let hours = match self {
            Self::Fry => (stats.maturity_hours as f64) * 0.10,
            Self::Juvenile => (stats.maturity_hours as f64) * 0.55,
            Self::Adult => {
                let mid = (stats.maturity_hours as f64 + stats.lifespan_hours as f64 * 0.80) * 0.35;
                mid.max(stats.maturity_hours as f64 * 1.1)
            }
            Self::Elder => (stats.lifespan_hours as f64) * 0.85,
        };
        (hours * ticks_per_hour).max(0.0) as u64
    }

    /// Multiplier on a species' cruising speed for this life stage.
    pub fn speed_scale(self) -> f32 {
        match self {
            Self::Fry => 0.65,
            Self::Juvenile => 0.90,
            Self::Adult => 1.0,
            Self::Elder => 0.75,
        }
    }
}

/// A stable reference to one creature in the tank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CreatureRef {
    Fish(u64),
    Invertebrate(u64),
}

/// What a fish is busy doing beyond ordinary wandering and foraging.
///
/// The world decides transitions each tick (see `sim::breeding` and
/// `sim::predation`); the fish only steers toward [`Fish::activity_target`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Activity {
    #[default]
    Idle,
    /// Circling a mate. Spawns fry once `secs` reaches the courtship length.
    Courting { partner: u64, secs: f32 },
    /// Chasing a small creature to eat. Gives up after a while.
    Hunting { prey: CreatureRef, secs: f32 },
    /// A vulnerable fry darting into cover from a nearby hunter.
    Sheltering,
    /// Settled on the substrate, a flat rock or a low leaf, often beside
    /// others of its kind. `left` counts down in sim seconds.
    Resting { left: f32 },
    /// Patrolling the floor nose-down, sifting the substrate for food.
    Sifting { left: f32 },
    /// Darting to the surface for a gulp of air (`rising`), then back down.
    AirGulp { rising: bool, left: f32 },
    /// Frantic vertical swimming against one side of the glass.
    GlassSurfing { left: f32, right_wall: bool },
    /// Tucked into tall plants or driftwood after a fright.
    Hiding { left: f32 },
    /// A brief, harmless chase of a schoolmate.
    Sparring { rival: u64, left: f32 },
    /// A parent hovering by its clutch or fry, fanning the eggs.
    GuardingNest,
    /// Chasing a tankmate off its nest or claimed territory.
    Territorial { intruder: u64, left: f32 },
    /// Rasping algae off the glass, a rock or the gravel.
    Grazing { left: f32 },
    /// Going after a long-finned tankmate's fins.
    FinNipping { victim: u64, left: f32 },
    /// Riding and weaving through a rising bubble stream for fun.
    Playing { left: f32 },
}

impl Activity {
    /// Low-priority everyday behaviour that anything more pressing (food,
    /// a mate, prey, a fright) may interrupt.
    pub fn is_routine(self) -> bool {
        matches!(
            self,
            Self::Idle
                | Self::Resting { .. }
                | Self::Sifting { .. }
                | Self::Grazing { .. }
                | Self::Playing { .. }
        )
    }

    /// Busy with eggs or fry.
    pub fn is_parenting(self) -> bool {
        matches!(self, Self::GuardingNest | Self::Territorial { .. })
    }
}

/// What a fish's own kind nearby are doing, gathered by the world each tick
/// so schooling and shoaling fish can steer with their group.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Flock {
    /// Same-species neighbours in range.
    pub neighbors: u8,
    /// Their mean position.
    pub center: (f32, f32),
    /// Their mean velocity.
    pub heading: (f32, f32),
    /// A push away from neighbours that are too close, at most length 1.
    pub separation: (f32, f32),
    /// The horizontal room this fish wants from its own kind.
    pub spacing: f32,
    /// Where a bonded mate is, if it is alive.
    pub mate: Option<(f32, f32)>,
    /// Patrol direction of the lowest-numbered fish in the school, if that
    /// isn't this one.
    pub leader_right: Option<bool>,
}

/// Axis-aligned obstacle in tank coordinates (e.g. a placed decoration)
/// that fish softly steer around.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Obstacle {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Below this water quality (0–100) fish risk falling sick.
pub const SICKNESS_WATER_THRESHOLD: f32 = 40.0;
/// Seconds at 100% hunger before starvation puts a fish at risk of sickness.
pub const STARVATION_GRACE_SECS: f32 = 300.0;
/// Expected sickness onsets per hour for an at-risk fish with zero resistance
/// at `sickness_chance = 1.0`.
const SICKNESS_ONSET_PER_HOUR: f32 = 6.0;
/// At [`STRESS_HARMFUL`] stress, the fraction of the full sickness risk a
/// fish runs from stress alone...
const STRESS_SICKNESS_FLOOR: f32 = 0.15;
/// ...rising to this fraction at 100 stress: stress alone is never quite as
/// dangerous as foul water.
const STRESS_SICKNESS_CEILING: f32 = 0.6;
/// Severity a new illness starts at.
const SICKNESS_INITIAL_SEVERITY: f32 = 0.3;
/// Seconds for an untreated, still-at-risk illness to go from 0 to full severity.
const SICKNESS_WORSEN_SECS: f32 = 1800.0;
/// Seconds for an illness to clear from full severity once conditions improve.
const SICKNESS_NATURAL_RECOVERY_SECS: f32 = 3600.0;
/// Seconds for medicine to clear an illness from full severity.
pub const MEDICINE_CURE_SECS: f32 = 60.0;
/// Health lost per hour at full severity.
const SICKNESS_DRAIN_PER_HOUR: f32 = 40.0;
/// Speed multiplier for a sick fish.
const SICK_SPEED_SCALE: f32 = 0.45;
/// Speed multiplier while chasing food.
const FORAGE_SPEED_SCALE: f32 = 1.3;
/// Speed multiplier while chasing prey: a burst that outpaces fry.
const HUNT_SPEED_SCALE: f32 = 1.8;
/// Speed multiplier for a fry fleeing into cover. Fry are weak swimmers, so
/// cover rather than speed is what saves them.
const SHELTER_SPEED_SCALE: f32 = 1.0;
/// Speed multiplier for the slow courtship dance.
const COURT_SPEED_SCALE: f32 = 0.7;
/// An ambush predator creeps up on prey at this fraction of its cruise...
const STALK_SPEED_SCALE: f32 = 0.6;
/// ...until it is this close, then strikes at a burst.
pub const AMBUSH_STRIKE_RANGE: f32 = 4.5;
/// The burst of an ambush strike.
const STRIKE_SPEED_SCALE: f32 = 2.4;
/// Dashing up for air and back down.
const AIR_GULP_SPEED_SCALE: f32 = 2.4;
/// Frantic glass surfing.
const GLASS_SURF_SPEED_SCALE: f32 = 2.0;
/// A sparring chase.
const SPAR_SPEED_SCALE: f32 = 1.9;
/// Chasing an intruder off the nest.
const TERRITORIAL_SPEED_SCALE: f32 = 2.0;
/// Slow nose-down patrol along the substrate.
const SIFT_SPEED_SCALE: f32 = 0.45;
/// Hovering over a clutch.
const GUARD_SPEED_SCALE: f32 = 0.45;
/// At full stress a fish swims this much slower (lethargy).
const LETHARGY_MAX_SLOWDOWN: f32 = 0.5;
/// How strongly a tight schooler matches its neighbours' heading and closes
/// on their centre (`schooling`)...
const SCHOOL_ALIGN: f32 = 0.75;
const SCHOOL_COHESION: f32 = 0.55;
/// Extra forward drive of a patrolling school, as a share of cruising speed.
const SCHOOL_PATROL: f32 = 0.5;
/// ...and a loose shoaler (`shoaling`).
const SHOAL_ALIGN: f32 = 0.2;
const SHOAL_COHESION: f32 = 0.3;
/// A bonded pair keeps within about this many cells of each other.
const MATE_LEASH: f32 = 4.0;
/// How fast a corpse floats toward the surface, in cells per second.
const CORPSE_RISE_SPEED: f32 = 0.6;
/// Rasping algae, nose to the glass.
const GRAZE_SPEED_SCALE: f32 = 0.35;
/// Darting in for a nip.
const NIP_SPEED_SCALE: f32 = 2.0;
/// Frolicking in the bubbles.
const PLAY_SPEED_SCALE: f32 = 1.2;
/// A sleepy fish cruises at this fraction of its normal pace...
const DROWSY_SPEED_SCALE: f32 = 0.45;
/// Fin damage healed per hour.
pub const FIN_HEAL_PER_HOUR: f32 = 12.0;
/// Target stress per point of fin damage...
const FIN_DAMAGE_STRESS: f32 = 0.45;
/// ...and health lost per hour at full fin damage.
const FIN_DAMAGE_DRAIN_PER_HOUR: f32 = 3.0;

/// An illness. Untreated it worsens while conditions stay poor and drains health.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sickness {
    /// `0.0..=1.0`; the illness clears when it reaches zero.
    pub severity: f32,
    /// Medicine has been given and the illness is clearing.
    pub treated: bool,
}

/// Why a fish died.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeathCause {
    OldAge,
    Illness,
    Starvation,
    PoorWater,
}

impl DeathCause {
    pub fn describe(self) -> &'static str {
        match self {
            Self::OldAge => "old age",
            Self::Illness => "illness",
            Self::Starvation => "starvation",
            Self::PoorWater => "poor water",
        }
    }
}

/// How fast a creature's body runs, relative to live play. Catching up on
/// time the app spent closed uses a gentler pace than [`Pace::LIVE`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    /// Scales hunger gain.
    pub metabolism: f32,
    /// Scales health lost to stress.
    pub stress: f32,
    /// Hunger gain stops here; hunger already above it stays where it is.
    pub hunger_cap: f32,
}

impl Pace {
    pub const LIVE: Self = Self {
        metabolism: 1.0,
        stress: 1.0,
        hunger_cap: 100.0,
    };
}

/// Environment snapshot passed to [`Fish::step`] each simulation tick.
#[derive(Debug, Clone, Copy)]
pub struct StepContext<'a> {
    pub tick_rate: u32,
    pub width: u16,
    pub water_rows: u16,
    pub water_quality: f32,
    pub config: &'a SimulationConfig,
    pub obstacles: &'a [Obstacle],
    /// Stress-reduction fraction (`0.0..=1.0`) from a nearby rock cave or
    /// hollow shelter for shy fish (`movement.shyness`).
    pub stress_reduction: f32,
    /// How far the water's temperature, pH, ammonia and nitrate sit from
    /// what this fish's species prefers, as a target stress (0–100). See
    /// [`crate::sim::chemistry::comfort_stress`].
    pub comfort_stress: f32,
    /// Its own kind nearby, for schooling and shoaling.
    pub flock: Flock,
    /// Extra target stress from being kept with too few of its own kind
    /// (see `social.min_comfort_group_size`).
    pub social_stress: f32,
    /// How awake its species is under the current lighting, `0.0..=1.0`
    /// (see [`crate::sim::daylight`]).
    pub activity_level: f32,
    /// Rock, driftwood and slate spots, for species that like to be on
    /// hardscape (`preferred_zones = ["hardscape_surface"]`).
    pub hardscape_spots: &'a [(f32, f32)],
}

impl<'a> StepContext<'a> {
    /// A context with no obstacles, company, shelter or stressors: calm,
    /// wide-awake conditions. Override fields as needed.
    pub fn new(
        tick_rate: u32,
        width: u16,
        water_rows: u16,
        water_quality: f32,
        config: &'a SimulationConfig,
    ) -> Self {
        Self {
            tick_rate,
            width,
            water_rows,
            water_quality,
            config,
            obstacles: &[],
            stress_reduction: 0.0,
            comfort_stress: 0.0,
            flock: Flock::default(),
            social_stress: 0.0,
            activity_level: 1.0,
            hardscape_spots: &[],
        }
    }
}

/// A single swimming fish in the tank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fish {
    pub id: u64,
    pub species_id: String,
    /// Continuous horizontal coordinate (in cells, anchor position).
    pub x: f32,
    /// Continuous vertical coordinate (in cells from top of water, anchor position).
    pub y: f32,
    /// Horizontal velocity in cells per second.
    pub vx: f32,
    /// Vertical velocity in cells per second.
    pub vy: f32,
    pub facing: Facing,
    /// Hunger on a `0.0..=100.0` scale (`0.0` = full, `100.0` = starving).
    pub hunger: f32,
    /// Health on a `0.0..=100.0` scale (`100.0` = healthy).
    pub health: f32,
    /// Age in simulation ticks.
    pub age_ticks: u64,
    pub color_variant: ColorVariant,
    pub life_stage: LifeStage,
    /// Per-fish animation tick offset so same-species fish don't flap in lockstep.
    pub anim_offset: u64,
    /// Current illness, if any.
    pub sickness: Option<Sickness>,
    /// Set once the fish dies. A dead fish floats to the surface until netted out.
    pub death: Option<DeathCause>,
    /// Continuous seconds spent at 100% hunger.
    pub starving_secs: f32,
    /// Food this fish is steering toward; set by the world each tick.
    pub forage_target: Option<(f32, f32)>,
    /// Seconds until this fish next drops a waste particle.
    pub waste_timer: f32,
    /// Stable per-fish seed (used for its procedurally generated name).
    pub seed: u64,
    /// `1` for bought or starter fish; one more than the older parent for fry.
    pub generation: u32,
    /// Ids of the two parents, for fish bred in the tank.
    pub parents: Option<[u64; 2]>,
    /// Sim seconds left during which this fish's parents won't eat it.
    pub kin_grace_secs: f32,
    /// Sim seconds until this adult can court again.
    pub breed_cooldown: f32,
    /// Sim seconds until this fish will start another hunt after giving up.
    pub hunt_cooldown: f32,
    /// What the fish is busy doing; managed by the world.
    pub activity: Activity,
    /// Where [`Self::activity`] wants the fish to go; set by the world each tick.
    pub activity_target: Option<(f32, f32)>,
    /// Stress on a `0.0..=100.0` scale, drifting toward how uncomfortable
    /// the water and its diet make it. Above
    /// [`crate::sim::chemistry::STRESS_HARMFUL`] it wears down health and
    /// risks illness.
    #[serde(default)]
    pub stress: f32,
    /// How well-rounded its recent diet has been, `0.0..=100.0`. See
    /// [`crate::sim::nutrition`].
    #[serde(default = "default_variety")]
    pub nutrition_variety: f32,
    /// What it has eaten lately.
    #[serde(default)]
    pub diet: DietLog,
    /// Ticks of development lost to a poor diet. A growing fish matures as
    /// if this much younger.
    #[serde(default)]
    pub growth_lag_ticks: f64,
    /// A pair-bonding fish's lifelong mate.
    #[serde(default)]
    pub mate: Option<u64>,
    /// Clutches this fish has laid. A pair with none before is inexperienced
    /// and may eat its first clutch if stressed.
    #[serde(default)]
    pub clutches_laid: u32,
    /// Sim seconds before it starts another everyday behaviour (resting,
    /// sifting, a gulp of air, sparring, glass surfing).
    #[serde(default)]
    pub behavior_cooldown: f32,
    /// Torn fins from fin-nippers, `0.0..=100.0`. Heals over time; while
    /// torn the fish is stressed and slowly loses health.
    #[serde(default)]
    pub fin_damage: f32,
    /// The patch a territorial fish has claimed.
    #[serde(default)]
    pub territory: Option<(f32, f32)>,
    /// The glass or substrate a wall-climbing species is clinging to.
    /// Always [`Contact::Free`] for species that don't climb the glass.
    #[serde(default)]
    pub contact: Contact,
    /// Sim seconds before it will play in the bubbles again.
    #[serde(default)]
    pub play_cooldown: f32,
    /// Sim seconds left in a flight dash (a burst of speed after a fright).
    #[serde(default)]
    pub dash_left: f32,
    /// Sim seconds until it can dash again; counts down once the dash ends.
    #[serde(default)]
    pub dash_cooldown: f32,
    wander_target: (f32, f32),
    wander_timer: f32,
    /// Which way a tight schooler is patrolling the tank.
    #[serde(default)]
    patrol_right: bool,
    /// The wander target was set from outside (shelter, territory, fleeing a
    /// nest), so it overrides the patrol until it is reached or expires.
    #[serde(default)]
    guided: bool,
    bob_phase: f32,
    dart_phase: f32,
}

/// Horizontal velocity deadzone before flipping `facing`, preventing rapid flicker.
const FACING_HYSTERESIS: f32 = 0.25;
/// Top separation push, as a share of cruising speed...
const SEPARATION_STRENGTH: f32 = 0.6;
/// ...and how much of it acts vertically, where fish move more slowly.
const SEPARATION_VERTICAL: f32 = 0.6;

/// Chance a climber already on the glass picks its next spot on the same pane.
const STAY_ON_GLASS_CHANCE: f64 = 0.8;

/// Maximum sub-step duration (seconds) so high `simulation_speed` stays numerically stable.
const MAX_SUBSTEP_DT: f32 = 0.25;

/// A value in `-1.0..=1.0` derived from `seed` and a per-trait `salt`
/// (splitmix64), so each trait of an individual is stable and independent.
fn seeded_unit(seed: u64, salt: u64) -> f32 {
    let mut z = seed.wrapping_add(salt.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u64 << 23) as f32 - 1.0
}

impl Fish {
    /// Spawn a fish of `species` inside a tank of `(width, water_rows)`.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        id: u64,
        species: &FishSpeciesDef,
        life_stage: LifeStage,
        color_variant: ColorVariant,
        width: u16,
        water_rows: u16,
        tick_rate: u32,
        rng: &mut SmallRng,
    ) -> Self {
        let (min_x, max_x, min_y, max_y) =
            valid_bounds(width, water_rows, Some(species), life_stage);
        let (pref_min_y, pref_max_y) =
            preferred_y_range(&species.movement.preferred_zones, min_y, max_y);

        let x = random_in_range(rng, min_x, max_x);
        let y = random_in_range(rng, pref_min_y, pref_max_y);
        let facing = if rng.random_bool(0.5) {
            Facing::Right
        } else {
            Facing::Left
        };
        let initial_speed = species.movement.speed * life_stage.speed_scale() * 0.5;
        let vx = match facing {
            Facing::Right => initial_speed,
            Facing::Left => -initial_speed,
        };

        let mut fish = Self {
            id,
            species_id: species.id.clone(),
            x,
            y,
            vx,
            vy: 0.0,
            facing,
            hunger: rng.random_range(5.0..=25.0),
            health: 100.0,
            age_ticks: life_stage.initial_age_ticks(tick_rate, &species.stats),
            color_variant,
            life_stage,
            anim_offset: rng.random_range(0..64),
            sickness: None,
            death: None,
            starving_secs: 0.0,
            forage_target: None,
            waste_timer: rng.random_range(60.0..=600.0),
            seed: rng.random(),
            generation: 1,
            parents: None,
            kin_grace_secs: 0.0,
            breed_cooldown: 0.0,
            hunt_cooldown: 0.0,
            activity: Activity::Idle,
            activity_target: None,
            stress: 0.0,
            nutrition_variety: DEFAULT_VARIETY,
            diet: DietLog::default(),
            growth_lag_ticks: 0.0,
            mate: None,
            clutches_laid: 0,
            behavior_cooldown: rng.random_range(0.0..=30.0),
            fin_damage: 0.0,
            territory: None,
            contact: Contact::Free,
            play_cooldown: 0.0,
            dash_left: 0.0,
            dash_cooldown: 0.0,
            wander_target: (x, y),
            wander_timer: 0.0,
            patrol_right: rng.random_bool(0.5),
            guided: false,
            bob_phase: rng.random_range(0.0..TAU),
            dart_phase: rng.random_range(0.0..TAU),
        };
        fish.pick_wander_target(species, width, water_rows, &[], rng);
        fish
    }

    /// Current wander target `(x, y)` in tank coordinates.
    #[allow(dead_code)]
    pub fn wander_target(&self) -> (f32, f32) {
        self.wander_target
    }

    /// Guide this fish's idle wander target (e.g. to a rock perch or cave).
    pub(crate) fn set_wander_target(&mut self, x: f32, y: f32, timer: f32) {
        self.wander_target = (x, y);
        self.wander_timer = timer;
        self.guided = true;
    }

    pub fn is_alive(&self) -> bool {
        self.death.is_none()
    }

    pub fn is_sick(&self) -> bool {
        self.is_alive() && self.sickness.is_some()
    }

    /// Start treating this fish's illness. Returns whether there was one to treat.
    pub fn medicate(&mut self) -> bool {
        match &mut self.sickness {
            Some(s) if self.death.is_none() => {
                s.treated = true;
                true
            }
            _ => false,
        }
    }

    /// Advance this fish by one simulation tick.
    pub fn step(&mut self, ctx: &StepContext<'_>, species: &FishSpeciesDef, rng: &mut SmallRng) {
        let base_dt = 1.0 / ctx.tick_rate.max(1) as f32;
        let total_dt = base_dt * ctx.config.simulation_speed;
        if total_dt <= 0.0 || !total_dt.is_finite() {
            self.clamp_to_tank(ctx.width, ctx.water_rows, Some(species));
            return;
        }

        if self.death.is_some() {
            self.contact = Contact::Free;
            self.drift_corpse(total_dt, ctx, species);
            return;
        }

        self.grow_older(1, ctx.tick_rate, species);
        self.metabolise(total_dt, ctx, species, Pace::LIVE);
        self.update_sickness(total_dt, ctx, species, rng);
        self.count_down(total_dt);

        if let Some(cause) = self.mortality(ctx.tick_rate, species) {
            self.die(cause);
            return;
        }

        if ctx.width == 0 || ctx.water_rows == 0 {
            self.x = 0.0;
            self.y = 0.0;
            self.vx = 0.0;
            self.vy = 0.0;
            return;
        }

        // Sub-step integration so high `simulation_speed` remains smooth and bounded.
        let steps = (total_dt / MAX_SUBSTEP_DT).ceil().max(1.0) as u32;
        let step_dt = total_dt / steps as f32;
        for _ in 0..steps {
            self.integrate(step_dt, ctx, species, rng);
        }
    }

    /// Age by `ticks` ticks, moving on to a later life stage when due.
    ///
    /// A poorly fed fry or juvenile develops more slowly (see
    /// [`Self::growth_rate`]), so it reaches adulthood later; old age comes
    /// on schedule regardless.
    pub(super) fn grow_older(&mut self, ticks: u64, tick_rate: u32, species: &FishSpeciesDef) {
        self.age_ticks = self.age_ticks.saturating_add(ticks);
        if self.life_stage < LifeStage::Adult {
            let lag = ticks as f64 * f64::from(1.0 - self.growth_rate());
            if lag.is_finite() && lag > 0.0 {
                self.growth_lag_ticks = (self.growth_lag_ticks + lag).min(self.age_ticks as f64);
            }
        }
        let developed = self
            .age_ticks
            .saturating_sub(self.growth_lag_ticks.max(0.0) as u64);
        let by_age = LifeStage::from_age(self.age_ticks, tick_rate, &species.stats);
        let by_development =
            LifeStage::from_age(developed, tick_rate, &species.stats).min(LifeStage::Adult);
        let stage = if by_age == LifeStage::Elder {
            LifeStage::Elder
        } else {
            by_development
        };
        if stage > self.life_stage {
            self.life_stage = stage;
        }
    }

    /// Hunger, starvation and stress damage (or recovery) over `dt` sim
    /// seconds, at `pace`.
    pub(super) fn metabolise(
        &mut self,
        dt: f32,
        ctx: &StepContext<'_>,
        species: &FishSpeciesDef,
        pace: Pace,
    ) {
        let hours = dt / 3600.0;
        let hunger_gain =
            species.stats.hunger_per_hour * ctx.config.hunger_decay * hours * pace.metabolism;
        self.hunger = (self.hunger + hunger_gain)
            .min(pace.hunger_cap.max(self.hunger))
            .clamp(0.0, 100.0);

        if self.hunger >= 100.0 {
            self.starving_secs += dt;
        } else {
            self.starving_secs = 0.0;
        }

        // Diet: fade the log of recent meals and update nutrition variety.
        self.digest(hours);

        // Shy fish calm down in a cave or hollow.
        let shelter_scale = if species.movement.shyness > 0.0 {
            1.0 - ctx.stress_reduction.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let resistance_scale = 1.0 - species.stats.sickness_resistance.clamp(0.0, 1.0) * 0.5;

        // Torn fins heal slowly.
        self.fin_damage = (self.fin_damage - FIN_HEAL_PER_HOUR * hours).clamp(0.0, 100.0);

        // Stress drifts toward how uncomfortable the water, diet, company
        // and any torn fins make it.
        let target = (ctx.comfort_stress
            + diet_stress(self.nutrition_variety)
            + ctx.social_stress.max(0.0)
            + self.fin_damage * FIN_DAMAGE_STRESS)
            * shelter_scale;
        self.stress = relax_stress(self.stress, target, hours);

        let stressed = ctx.water_quality < species.stats.min_water_quality || self.hunger >= 95.0;
        if stressed {
            let health_loss = 2.0 * resistance_scale * shelter_scale * hours * pace.stress;
            self.health = (self.health - health_loss).clamp(0.0, 100.0);
        }
        // Lasting stress, a poor diet and torn fins each wear a fish down.
        let wear = (stress_drain_per_hour(self.stress) * resistance_scale
            + self.poor_diet_drain_per_hour()
            + FIN_DAMAGE_DRAIN_PER_HOUR * self.fin_damage / 100.0)
            * hours
            * pace.stress;
        if wear > 0.0 {
            self.health = (self.health - wear).clamp(0.0, 100.0);
        } else if !stressed
            && self.health > 0.0
            && self.health < 100.0
            && self.hunger < 60.0
            && self.sickness.is_none()
        {
            self.health = (self.health + 1.0 * hours).clamp(0.0, 100.0);
        }
    }

    /// How much of the full sickness risk this fish runs right now
    /// (`0.0` = none): all of it in foul water or when starving, and a
    /// growing share as stress climbs past [`STRESS_HARMFUL`].
    pub fn sickness_risk(&self, ctx: &StepContext<'_>) -> f32 {
        if ctx.water_quality < SICKNESS_WATER_THRESHOLD
            || self.starving_secs >= STARVATION_GRACE_SECS
        {
            1.0
        } else if self.stress > STRESS_HARMFUL {
            let over = (self.stress - STRESS_HARMFUL) / (100.0 - STRESS_HARMFUL);
            STRESS_SICKNESS_FLOOR
                + (STRESS_SICKNESS_CEILING - STRESS_SICKNESS_FLOOR) * over.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Run down the kin-grace, breeding and hunting timers by `dt` sim seconds.
    pub(super) fn count_down(&mut self, dt: f32) {
        self.kin_grace_secs = (self.kin_grace_secs - dt).max(0.0);
        self.breed_cooldown = (self.breed_cooldown - dt).max(0.0);
        self.hunt_cooldown = (self.hunt_cooldown - dt).max(0.0);
        self.behavior_cooldown = (self.behavior_cooldown - dt).max(0.0);
        self.play_cooldown = (self.play_cooldown - dt).max(0.0);
        if self.dash_left > 0.0 {
            self.dash_left = (self.dash_left - dt).max(0.0);
        } else {
            self.dash_cooldown = (self.dash_cooldown - dt).max(0.0);
        }
    }

    /// This fish's own pace relative to its species, from `1 - variance` to
    /// `1 + variance`. Fixed for life: it comes from the fish's seed.
    pub fn speed_factor(&self, species: &FishSpeciesDef) -> f32 {
        1.0 + seeded_unit(self.seed, 0x5eed_0001) * species.movement.speed_variance
    }

    /// How sharply this fish turns relative to its species, `1.0` on average.
    pub fn agility(&self, species: &FishSpeciesDef) -> f32 {
        1.0 + seeded_unit(self.seed, 0xa611_0002) * species.movement.speed_variance
    }

    /// Whether it is mid-dash.
    pub fn is_dashing(&self) -> bool {
        self.is_alive() && self.dash_left > 0.0
    }

    /// Startle the fish into a dash, unless it is already dashing, still
    /// catching its breath, or its species never dashes. Returns whether a
    /// dash began.
    pub(crate) fn spook(&mut self, species: &FishSpeciesDef) -> bool {
        let m = &species.movement;
        if !self.is_alive()
            || self.dash_left > 0.0
            || self.dash_cooldown > 0.0
            || m.dash_secs <= 0.0
            || m.dash_speed_multiplier <= 1.0
        {
            return false;
        }
        // Nimbler fish hold the burst a little longer.
        self.dash_left = m.dash_secs * self.agility(species).clamp(0.5, 1.5);
        self.dash_cooldown = m.dash_cooldown_secs;
        true
    }

    /// How much a stressed fish slows down, `1.0` when it isn't.
    pub fn lethargy_scale(&self) -> f32 {
        let over = (self.stress - STRESS_HARMFUL).max(0.0) / (100.0 - STRESS_HARMFUL);
        1.0 - LETHARGY_MAX_SLOWDOWN * over.clamp(0.0, 1.0)
    }

    /// Whether it is visibly sluggish from stress.
    pub fn is_lethargic(&self) -> bool {
        self.is_alive() && self.stress > STRESS_HARMFUL
    }

    /// Roll for, worsen, or heal an illness, applying its health drain.
    pub(super) fn update_sickness(
        &mut self,
        dt: f32,
        ctx: &StepContext<'_>,
        species: &FishSpeciesDef,
        rng: &mut SmallRng,
    ) {
        let hours = dt / 3600.0;
        let risk = self.sickness_risk(ctx);
        let at_risk = risk > 0.0;
        match &mut self.sickness {
            None if at_risk => {
                let resistance = species.stats.sickness_resistance.clamp(0.0, 1.0);
                let rate = SICKNESS_ONSET_PER_HOUR
                    * (1.0 - resistance)
                    * ctx.config.sickness_chance
                    * risk;
                let p = (1.0 - (-rate * hours).exp()).clamp(0.0, 1.0);
                if p > 0.0 && rng.random_bool(p as f64) {
                    self.sickness = Some(Sickness {
                        severity: SICKNESS_INITIAL_SEVERITY,
                        treated: false,
                    });
                }
            }
            None => {}
            Some(sickness) => {
                let delta = if sickness.treated {
                    -dt / MEDICINE_CURE_SECS
                } else if at_risk {
                    dt / SICKNESS_WORSEN_SECS
                } else {
                    -dt / SICKNESS_NATURAL_RECOVERY_SECS
                };
                sickness.severity = (sickness.severity + delta).min(1.0);
                if sickness.severity <= 0.0 {
                    self.sickness = None;
                } else {
                    let drain = SICKNESS_DRAIN_PER_HOUR * sickness.severity * hours;
                    self.health = (self.health - drain).clamp(0.0, 100.0);
                }
            }
        }
    }

    /// The cause of death if this fish should die now.
    pub(super) fn mortality(&self, tick_rate: u32, species: &FishSpeciesDef) -> Option<DeathCause> {
        let ticks_per_hour = tick_rate.max(1) as f64 * 3600.0;
        let age_hours = self.age_ticks as f64 / ticks_per_hour;
        let lifespan = species.stats.lifespan_hours as f64;
        if lifespan > 0.0 && age_hours >= lifespan {
            Some(DeathCause::OldAge)
        } else if self.health <= 0.0 {
            Some(if self.sickness.is_some() {
                DeathCause::Illness
            } else if self.hunger >= 95.0 {
                DeathCause::Starvation
            } else {
                DeathCause::PoorWater
            })
        } else {
            None
        }
    }

    pub(crate) fn die(&mut self, cause: DeathCause) {
        self.death = Some(cause);
        self.health = 0.0;
        self.sickness = None;
        self.forage_target = None;
        self.activity = Activity::Idle;
        self.activity_target = None;
        self.vy = 0.0;
    }

    /// Drop whatever the fish was busy with and go back to wandering.
    pub(crate) fn idle(&mut self) {
        self.activity = Activity::Idle;
        self.activity_target = None;
    }

    /// Whether this fish is small enough that others may prey on it.
    pub fn is_vulnerable(&self) -> bool {
        self.is_alive() && self.life_stage == LifeStage::Fry
    }

    /// A corpse drifts slowly upward and settles at the surface.
    fn drift_corpse(&mut self, dt: f32, ctx: &StepContext<'_>, species: &FishSpeciesDef) {
        if ctx.width == 0 || ctx.water_rows == 0 {
            self.clamp_to_tank(ctx.width, ctx.water_rows, Some(species));
            return;
        }
        let (min_x, max_x, min_y, max_y) =
            valid_bounds(ctx.width, ctx.water_rows, Some(species), self.life_stage);
        let alpha = 1.0 - (-1.5 * dt).exp();
        self.vy += (-CORPSE_RISE_SPEED - self.vy) * alpha;
        self.vx *= (-0.8 * dt).exp();
        self.x = (self.x + self.vx * dt).clamp(min_x, max_x);
        self.y = (self.y + self.vy * dt).clamp(min_y, max_y);
        if self.y <= min_y {
            self.vy = 0.0;
        }
    }

    fn integrate(
        &mut self,
        dt: f32,
        ctx: &StepContext<'_>,
        species: &FishSpeciesDef,
        rng: &mut SmallRng,
    ) {
        let (min_x, max_x, min_y, max_y) =
            valid_bounds(ctx.width, ctx.water_rows, Some(species), self.life_stage);
        let span_x = (max_x - min_x).max(0.0);
        let span_y = (max_y - min_y).max(0.0);

        // Keep wander target inside the current tank bounds (e.g. after a resize).
        self.wander_target.0 = self.wander_target.0.clamp(min_x, max_x);
        self.wander_target.1 = self.wander_target.1.clamp(min_y, max_y);

        // Refresh wander target when reached or timer expires.
        self.wander_timer -= dt;
        let dx = self.wander_target.0 - self.x;
        let dy = self.wander_target.1 - self.y;
        let dist_sq = dx * dx + dy * dy;
        if self.wander_timer <= 0.0 || dist_sq < 4.0 {
            self.pick_wander_target(species, ctx.width, ctx.water_rows, ctx.hardscape_spots, rng);
        }

        let mut cruise = self.effective_cruise_speed(species, dt);
        let style = species.movement.locomotion_style;
        // Food wins over any activity target; the world clears it when a
        // fleeing fry should ignore food.
        let goal = self.forage_target.or(self.activity_target);
        let foraging = goal.is_some();

        // 1. Steer toward food or the activity target if there is one,
        //    otherwise toward the wander target (biased into the species'
        //    preferred depth zone).
        let target = match goal {
            Some((fx, fy)) => (fx.clamp(min_x, max_x), fy.clamp(min_y, max_y)),
            None => self.wander_target,
        };
        let to_x = target.0 - self.x;
        let to_y = target.1 - self.y;
        let dist = (to_x * to_x + to_y * to_y).sqrt().max(0.001);

        if foraging {
            cruise *= self.activity_speed_scale(species, dist);
        } else {
            // A drowsy fish (out of its active hours) potters about slowly.
            let awake = ctx.activity_level.clamp(0.0, 1.0);
            cruise *= DROWSY_SPEED_SCALE + (1.0 - DROWSY_SPEED_SCALE) * awake;
        }
        let severity = self.sickness.map_or(0.0, |s| s.severity);
        if self.sickness.is_some() {
            cruise *= SICK_SPEED_SCALE;
        }
        cruise *= self.lethargy_scale();
        if self.dash_left > 0.0 {
            cruise *= species.movement.dash_speed_multiplier.max(1.0);
        }

        // Slow down on final approach so a forager doesn't overshoot its
        // food. A hunter strikes, and a frantic or chasing fish dashes, at
        // full speed instead.
        let dashing = self.forage_target.is_none()
            && matches!(
                self.activity,
                Activity::Hunting { .. }
                    | Activity::AirGulp { .. }
                    | Activity::GlassSurfing { .. }
                    | Activity::Sparring { .. }
                    | Activity::Territorial { .. }
                    | Activity::FinNipping { .. }
            );
        let approach = if foraging && !dashing {
            (dist / 2.0).clamp(0.3, 1.0)
        } else {
            1.0
        };
        let vertical_scale = if foraging { 1.0 } else { 0.45 };
        let mut desired_vx = (to_x / dist) * cruise * approach;
        let mut desired_vy = (to_y / dist) * cruise * vertical_scale * approach;

        // A tight school patrols the length of the tank rather than heading
        // for each fish's own spot, which would cancel out across the group.
        // The wander target still sets its depth.
        let patrol =
            (!foraging && !self.guided && species.social.social_mode == SocialMode::TightSchool)
                .then(|| self.patrol_direction(&ctx.flock, min_x, max_x));
        if patrol.is_some() {
            desired_vy = (to_y / 2.0).clamp(-1.0, 1.0) * cruise * vertical_scale;
        }

        // Schooling and shoaling: while just cruising, blend in the group's
        // heading and close on its centre.
        if !foraging {
            let (dvx, dvy) = self.flocking(species, &ctx.flock, cruise);
            desired_vx = desired_vx * self.flock_keep(species, &ctx.flock) + dvx;
            desired_vy = desired_vy * self.flock_keep(species, &ctx.flock) + dvy;
        }
        if let Some(dir) = patrol {
            // Forward drive replaces the horizontal wander. Neighbours still
            // swimming the other way don't hold back a turn.
            let heading = if ctx.flock.neighbors > 0 {
                ctx.flock.heading.0
            } else {
                0.0
            };
            let agreeing = (heading * dir).max(0.0) * dir;
            // `flocking` already added the raw heading; swap in the agreeing part.
            desired_vx += (agreeing - heading) * SCHOOL_ALIGN + dir * cruise * (1.0 - SCHOOL_ALIGN);
            desired_vx += dir * cruise * SCHOOL_PATROL;
        }

        // Keep personal space, again only while just cruising: food and
        // activities may bring fish together. Fade the push out against the
        // glass so it never presses a fish into the edge of the tank.
        if !foraging {
            let (sx, sy) = ctx.flock.separation;
            let room = |push: f32, pos: f32, min: f32, max: f32| {
                let gap = if push < 0.0 { pos - min } else { max - pos };
                push * gap.clamp(0.0, 1.0)
            };
            let strength = SEPARATION_STRENGTH * cruise;
            desired_vx += room(sx, self.x, min_x, max_x) * strength;
            desired_vy += room(sy, self.y, min_y, max_y) * strength * SEPARATION_VERTICAL;
        }

        // Sick fish swim sluggishly and erratically.
        if severity > 0.0 {
            let jitter = cruise.max(0.5) * (0.8 + 1.2 * severity);
            desired_vx += rng.random_range(-1.0..=1.0) * jitter;
            desired_vy += rng.random_range(-1.0..=1.0) * jitter * 0.6;
        }

        // 2. Gentle sinusoidal vertical bobbing (a wriggle for undulating
        //    swimmers). Resting, sifting, and floor-settled fish hold steady
        //    against their surface instead of lifting off it.
        let gait = Gait::of(style);
        self.bob_phase = (self.bob_phase + dt * gait.bob_frequency) % TAU;
        let settled_on_surface = self.forage_target.is_none()
            && matches!(
                self.activity,
                Activity::Resting { .. } | Activity::Sifting { .. }
            );
        let on_floor = target.1 >= max_y - 0.5 && self.y >= max_y - 1.0;
        let bob_amp = if settled_on_surface || on_floor {
            0.0
        } else {
            match self.life_stage {
                LifeStage::Fry => 0.18,
                _ => gait.bob_amplitude,
            }
        };
        desired_vy += self.bob_phase.sin() * bob_amp;

        // 3. Soft wall avoidance steering near tank bounds.
        let margin_x = (span_x * 0.22).clamp(0.5, 6.0);
        let margin_y = (span_y * 0.22).clamp(0.5, 2.5);
        let wall_strength = cruise.max(1.0) * 1.6;

        // Grazing the glass and glass surfing mean going right up to it, as
        // does a climber heading for a spot on the glass.
        let wall_bound = (matches!(
            self.activity,
            Activity::Grazing { .. } | Activity::GlassSurfing { .. }
        ) && self.forage_target.is_none())
            || (species.movement.climbs_glass()
                && (target.0 <= min_x + CONTACT_REACH || target.0 >= max_x - CONTACT_REACH));
        // Activities and bottom-oriented targets that intentionally meet the
        // substrate shouldn't be pushed back up by the soft floor cushion.
        let floor_activity = self.forage_target.is_none()
            && matches!(
                self.activity,
                Activity::Sifting { .. }
                    | Activity::Resting { .. }
                    | Activity::Grazing { .. }
                    | Activity::GlassSurfing { .. }
                    | Activity::AirGulp { rising: false, .. }
            );
        let floor_bound = floor_activity
            || target.1 >= max_y - margin_y
            || (species.movement.is_bottom_dweller()
                && matches!(
                    style,
                    LocomotionStyle::BottomHop | LocomotionStyle::WallAndSurfaceCling
                ));
        if span_x > 0.0 && !wall_bound {
            if self.x < min_x + margin_x {
                let t = ((min_x + margin_x - self.x) / margin_x).clamp(0.0, 1.0);
                desired_vx += wall_strength * t * t;
            } else if self.x > max_x - margin_x {
                let t = ((self.x - (max_x - margin_x)) / margin_x).clamp(0.0, 1.0);
                desired_vx -= wall_strength * t * t;
            }
        }
        if span_y > 0.0 {
            if self.y < min_y + margin_y {
                let t = ((min_y + margin_y - self.y) / margin_y).clamp(0.0, 1.0);
                desired_vy += wall_strength * 0.7 * t * t;
            } else if self.y > max_y - margin_y && !floor_bound {
                let t = ((self.y - (max_y - margin_y)) / margin_y).clamp(0.0, 1.0);
                desired_vy -= wall_strength * 0.7 * t * t;
            }
        }

        // 4. Soft decoration / obstacle avoidance steering.
        let (avoid_x, avoid_y) = obstacle_avoidance(self.x, self.y, ctx.obstacles, cruise.max(1.0));
        desired_vx += avoid_x;
        desired_vy += avoid_y;

        // 5. Horizontal & vertical velocity damping so turns are smooth, never snapping.
        let (turn_rate_x, turn_rate_y) = gait.turn_rates;
        let agility = self.agility(species);
        let alpha_x = 1.0 - (-turn_rate_x * agility * dt).exp();
        let alpha_y = 1.0 - (-turn_rate_y * agility * dt).exp();

        self.vx += (desired_vx - self.vx) * alpha_x;
        self.vy += (desired_vy - self.vy) * alpha_y;

        // Cap velocity so combined steering forces remain natural.
        let max_vx = (cruise * 1.4).max(0.5);
        let max_vy = (cruise * 0.75).max(0.4);
        self.vx = self.vx.clamp(-max_vx, max_vx);
        self.vy = self.vy.clamp(-max_vy, max_vy);

        // Integrate position.
        self.x += self.vx * dt;
        self.y += self.vy * dt;

        // A bottom-dweller heading for the floor settles the last row onto it
        // rather than hovering above the gravel while its velocity decays.
        if self.forage_target.is_none()
            && target.1 >= max_y - 0.5
            && (floor_activity || species.movement.is_bottom_dweller())
            && self.y < max_y
            && self.y > max_y - 1.0
        {
            self.y += (max_y - self.y) * 0.5;
            if max_y - self.y < 0.05 {
                self.y = max_y;
            }
        }

        // Hard clamp to tank bounds and damp velocity into the wall if touched.
        if self.x < min_x {
            self.x = min_x;
            if self.vx < 0.0 {
                self.vx *= -0.25;
            }
        } else if self.x > max_x {
            self.x = max_x;
            if self.vx > 0.0 {
                self.vx *= -0.25;
            }
        }

        if self.y < min_y {
            self.y = min_y;
            if self.vy < 0.0 {
                self.vy *= -0.25;
            }
        } else if self.y > max_y {
            self.y = max_y;
            if self.vy > 0.0 {
                self.vy *= -0.25;
            }
        }

        // Update facing with hysteresis so fish turn smoothly without flickering.
        if self.vx > FACING_HYSTERESIS {
            self.facing = Facing::Right;
        } else if self.vx < -FACING_HYSTERESIS {
            self.facing = Facing::Left;
        }

        self.update_contact(species, (min_x, max_x, min_y, max_y));
    }

    /// Note which surface a glass-climbing fish is clinging to.
    ///
    /// Only routine behaviour (pottering, resting, grazing) clings; a fish
    /// that is hunting, fleeing or glass surfing is swimming, not climbing.
    pub(crate) fn update_contact(
        &mut self,
        species: &FishSpeciesDef,
        bounds: (f32, f32, f32, f32),
    ) {
        let clings = species.movement.climbs_glass()
            && self.is_alive()
            && self.life_stage != LifeStage::Fry
            && self.activity.is_routine();
        self.contact = if clings {
            Contact::detect(self.x, self.y, self.vy, bounds, self.contact)
        } else {
            Contact::Free
        };
    }

    /// Speed multiplier for chasing the current goal, `dist` cells away.
    fn activity_speed_scale(&self, species: &FishSpeciesDef, dist: f32) -> f32 {
        if self.forage_target.is_some() {
            return FORAGE_SPEED_SCALE;
        }
        match self.activity {
            // An ambush predator creeps close, then strikes.
            Activity::Hunting { .. }
                if species.predation.predation_style == PredationStyle::AmbushPiscivore =>
            {
                if dist > AMBUSH_STRIKE_RANGE {
                    STALK_SPEED_SCALE
                } else {
                    STRIKE_SPEED_SCALE
                }
            }
            Activity::Hunting { .. } => HUNT_SPEED_SCALE,
            Activity::Sheltering => SHELTER_SPEED_SCALE,
            Activity::Courting { .. } => COURT_SPEED_SCALE,
            // Settle gently once there.
            Activity::Resting { .. } => (dist / 3.0).clamp(0.1, 0.7),
            Activity::Sifting { .. } => SIFT_SPEED_SCALE,
            Activity::AirGulp { .. } => AIR_GULP_SPEED_SCALE,
            Activity::GlassSurfing { .. } => GLASS_SURF_SPEED_SCALE,
            // Bolt for cover, then hold still in it.
            Activity::Hiding { .. } => (dist / 2.0).clamp(0.15, 1.5),
            Activity::Sparring { .. } => SPAR_SPEED_SCALE,
            Activity::GuardingNest => GUARD_SPEED_SCALE,
            Activity::Territorial { .. } => TERRITORIAL_SPEED_SCALE,
            // Creep up to the algae, then hold still and rasp.
            Activity::Grazing { .. } => (dist / 2.0).clamp(GRAZE_SPEED_SCALE * 0.3, 1.0),
            Activity::FinNipping { .. } => NIP_SPEED_SCALE,
            Activity::Playing { .. } => PLAY_SPEED_SCALE,
            Activity::Idle => 1.0,
        }
    }

    /// The share of its own wander steering a flocking fish keeps.
    fn flock_keep(&self, species: &FishSpeciesDef, flock: &Flock) -> f32 {
        if flock.neighbors == 0 {
            return 1.0;
        }
        match species.social.social_mode {
            SocialMode::TightSchool => 1.0 - SCHOOL_ALIGN,
            SocialMode::LooseGroup => 1.0 - SHOAL_ALIGN,
            _ => 1.0,
        }
    }

    /// Extra steering toward a school, shoal or bonded mate.
    fn flocking(&self, species: &FishSpeciesDef, flock: &Flock, cruise: f32) -> (f32, f32) {
        let mut out = (0.0, 0.0);
        // Pull starts `slack` cells out and reaches full strength `ramp` later.
        let toward = |(tx, ty): (f32, f32), weight: f32, slack: f32, ramp: f32| {
            let (dx, dy) = (tx - self.x, ty - self.y);
            let d = dx.hypot(dy);
            if d <= 0.001 {
                return (0.0, 0.0);
            }
            let pull = weight * cruise * ((d - slack) / ramp).clamp(0.0, 1.0);
            (dx / d * pull, dy / d * pull)
        };
        if flock.neighbors > 0 {
            let (align, cohesion, leash) = match species.social.social_mode {
                SocialMode::TightSchool => (SCHOOL_ALIGN, SCHOOL_COHESION, 1.5),
                SocialMode::LooseGroup => (SHOAL_ALIGN, SHOAL_COHESION, 3.0),
                _ => (0.0, 0.0, 1.0),
            };
            // Don't pull in closer than the room each fish wants, or the two
            // forces would fight and jitter.
            let (cx, cy) = toward(
                flock.center,
                cohesion,
                f32::max(leash, flock.spacing),
                leash,
            );
            out.0 += flock.heading.0 * align + cx;
            out.1 += flock.heading.1 * align + cy;
        }
        if let Some(mate) = flock.mate {
            let (mx, my) = toward(mate, 0.5, MATE_LEASH, MATE_LEASH);
            out.0 += mx;
            out.1 += my;
        }
        out
    }

    /// `1.0` to patrol rightward, `-1.0` leftward. A schooler follows its
    /// leader; whoever leads turns back when it or the school nears an end.
    fn patrol_direction(&mut self, flock: &Flock, min_x: f32, max_x: f32) -> f32 {
        if let Some(right) = flock.leader_right {
            self.patrol_right = right;
        } else {
            let margin = ((max_x - min_x) * 0.15).clamp(0.5, 8.0);
            let center = if flock.neighbors > 0 {
                flock.center.0
            } else {
                self.x
            };
            if self.x.min(center) < min_x + margin {
                self.patrol_right = true;
            } else if self.x.max(center) > max_x - margin {
                self.patrol_right = false;
            }
        }
        if self.patrol_right { 1.0 } else { -1.0 }
    }

    /// Which way this fish is patrolling, for its schoolmates to follow.
    pub(crate) fn patrol_right(&self) -> bool {
        self.patrol_right
    }

    fn effective_cruise_speed(&mut self, species: &FishSpeciesDef, dt: f32) -> f32 {
        let base =
            species.movement.speed * self.life_stage.speed_scale() * self.speed_factor(species);
        match species.movement.locomotion_style {
            LocomotionStyle::DartAndHover => {
                // A burst, a coast, then a brief near-stationary hover.
                self.dart_phase = (self.dart_phase + dt * 1.35) % TAU;
                let wave = 0.5 + 0.5 * self.dart_phase.sin();
                base * (0.3 + 0.9 * wave * wave)
            }
            LocomotionStyle::BottomHop => {
                // Short hops along the floor with pauses between.
                self.dart_phase = (self.dart_phase + dt * 2.4) % TAU;
                let wave = (0.5 + 0.5 * self.dart_phase.sin()).powi(3);
                base * (0.15 + 1.3 * wave)
            }
            LocomotionStyle::Undulate => {
                // A steady, sinuous wriggle.
                self.dart_phase = (self.dart_phase + dt * 0.7) % TAU;
                base * (0.75 + 0.25 * self.dart_phase.sin())
            }
            _ => base,
        }
    }

    fn pick_wander_target(
        &mut self,
        species: &FishSpeciesDef,
        width: u16,
        water_rows: u16,
        hardscape_spots: &[(f32, f32)],
        rng: &mut SmallRng,
    ) {
        let (min_x, max_x, min_y, max_y) =
            valid_bounds(width, water_rows, Some(species), self.life_stage);
        let span_x = (max_x - min_x).max(0.0);
        let pad_x = (span_x * 0.12).min(4.0);
        let inner_min_x = (min_x + pad_x).min(max_x);
        let inner_max_x = (max_x - pad_x).max(inner_min_x);

        // Pick a horizontal target, mildly preferring travel across the tank.
        let mut tx = random_in_range(rng, inner_min_x, inner_max_x);
        if span_x > 10.0 && (tx - self.x).abs() < span_x * 0.2 {
            tx = random_in_range(rng, inner_min_x, inner_max_x);
        }

        // Bias the target into one of the species' preferred zones.
        let zones = &species.movement.preferred_zones;
        let zone = (!zones.is_empty()).then(|| zones[rng.random_range(0..zones.len())]);
        let (pref_min_y, pref_max_y) = match zone {
            Some(z) => zone_y_bounds(z, min_y, max_y),
            None => (min_y, max_y),
        };
        let mut ty = random_in_range(rng, pref_min_y, pref_max_y);
        match zone {
            // Make for a spot right on the side glass, to cling there. A
            // climber already on a pane mostly keeps working along it.
            Some(SwimZone::GlassWall) => {
                let left = match self.contact.wall() {
                    Some((side, _)) if rng.random_bool(STAY_ON_GLASS_CHANCE) => {
                        side == WallSide::Left
                    }
                    _ => rng.random_bool(0.5),
                };
                tx = if left { min_x } else { max_x };
            }
            // Anything that works the bottom (crawlers, hoppers and cruising
            // sifters alike) goes right down onto the substrate, not a row or
            // two above it.
            Some(SwimZone::Bottom) => {
                ty = max_y;
            }
            // Pick over a rock, a piece of wood or a slate.
            Some(SwimZone::HardscapeSurface) if !hardscape_spots.is_empty() => {
                let (sx, sy) = hardscape_spots[rng.random_range(0..hardscape_spots.len())];
                tx = (sx + rng.random_range(-1.5..=1.5)).clamp(min_x, max_x);
                ty = (sy - rng.random_range(0.0..=1.0)).clamp(min_y, max_y);
            }
            _ => {}
        }

        self.wander_target = (tx, ty);
        self.guided = false;
        let (lo, hi) = Gait::of(species.movement.locomotion_style).wander_secs;
        self.wander_timer = rng.random_range(lo..=hi);
    }

    /// Clamp this fish into the given tank dimensions (safe for any size, including 0).
    pub fn clamp_to_tank(&mut self, width: u16, water_rows: u16, species: Option<&FishSpeciesDef>) {
        if width == 0 || water_rows == 0 {
            self.x = 0.0;
            self.y = 0.0;
            self.vx = 0.0;
            self.vy = 0.0;
            self.wander_target = (0.0, 0.0);
            return;
        }
        let (min_x, max_x, min_y, max_y) =
            valid_bounds(width, water_rows, species, self.life_stage);
        self.x = self.x.clamp(min_x, max_x);
        self.y = self.y.clamp(min_y, max_y);
        self.wander_target.0 = self.wander_target.0.clamp(min_x, max_x);
        self.wander_target.1 = self.wander_target.1.clamp(min_y, max_y);
    }
}

/// Sprite dimensions `(width, height, anchor_x, anchor_y)` used for bounds clamping.
///
/// `Fry` use compact 2x1 sprites regardless of the adult sprite size.
pub fn sprite_extent(
    species: Option<&FishSpeciesDef>,
    life_stage: LifeStage,
) -> (u16, u16, u16, u16) {
    if life_stage == LifeStage::Fry {
        return (2, 1, 1, 0);
    }
    match species {
        Some(def) => {
            let w = def.sprite.width().max(1) as u16;
            let h = def.sprite.height().max(1) as u16;
            let ax = def.sprite.anchor.x.min(w.saturating_sub(1));
            let ay = def.sprite.anchor.y.min(h.saturating_sub(1));
            (w, h, ax, ay)
        }
        None => (1, 1, 0, 0),
    }
}

/// Valid anchor `(min_x, max_x, min_y, max_y)` keeping the full sprite inside `0..width` and `0..water_rows`.
///
/// Uses symmetric horizontal padding so turning around never pushes a sprite cell out of bounds.
pub fn valid_bounds(
    width: u16,
    water_rows: u16,
    species: Option<&FishSpeciesDef>,
    life_stage: LifeStage,
) -> (f32, f32, f32, f32) {
    if width == 0 || water_rows == 0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let (sw, sh, ax, ay) = sprite_extent(species, life_stage);
    let max_col = (width - 1) as f32;
    let max_row = (water_rows - 1) as f32;

    let left_extent = ax;
    let right_extent = sw.saturating_sub(1).saturating_sub(ax);
    let pad_x = left_extent.max(right_extent) as f32;

    let (min_x, max_x) = if (width as f32) > pad_x * 2.0 {
        (pad_x, max_col - pad_x)
    } else {
        let mid = max_col * 0.5;
        (mid, mid)
    };

    let top_pad = ay as f32;
    let bottom_pad = sh.saturating_sub(1).saturating_sub(ay) as f32;
    let (min_y, max_y) = if (water_rows as f32) > top_pad + bottom_pad {
        (top_pad, max_row - bottom_pad)
    } else {
        let mid = max_row * 0.5;
        (mid, mid)
    };

    (min_x, max_x, min_y, max_y)
}

/// Normalized vertical fraction `(top, bottom)` in `0.0..=1.0` for a
/// preferred [`SwimZone`].
pub fn zone_y_fraction(zone: SwimZone) -> (f32, f32) {
    match zone {
        SwimZone::Surface => (0.00, 0.15),
        SwimZone::Upper => (0.10, 0.38),
        SwimZone::Middle => (0.30, 0.68),
        SwimZone::Lower => (0.60, 0.88),
        SwimZone::Bottom => (0.78, 1.00),
        // Hardscape sits on the substrate and rises a little way up.
        SwimZone::HardscapeSurface => (0.55, 1.00),
        SwimZone::GlassWall => (0.00, 1.00),
    }
}

fn zone_y_bounds(zone: SwimZone, min_y: f32, max_y: f32) -> (f32, f32) {
    let (f0, f1) = zone_y_fraction(zone);
    let span = (max_y - min_y).max(0.0);
    (min_y + span * f0, min_y + span * f1)
}

/// Combined vertical range covering all preferred `zones`, clamped to `[min_y, max_y]`.
pub fn preferred_y_range(zones: &[SwimZone], min_y: f32, max_y: f32) -> (f32, f32) {
    if zones.is_empty() {
        return (min_y, max_y);
    }
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for &z in zones {
        let (a, b) = zone_y_bounds(z, min_y, max_y);
        lo = lo.min(a);
        hi = hi.max(b);
    }
    (lo.clamp(min_y, max_y), hi.clamp(min_y, max_y))
}

/// The feel of a [`LocomotionStyle`]: how a fish bobs, turns and wanders.
struct Gait {
    /// Radians per second of the vertical bob.
    bob_frequency: f32,
    /// Cells per second of vertical bob.
    bob_amplitude: f32,
    /// How quickly velocity follows steering, horizontally and vertically.
    turn_rates: (f32, f32),
    /// Seconds between new wander targets.
    wander_secs: (f32, f32),
}

impl Gait {
    fn of(style: LocomotionStyle) -> Self {
        let (bob_frequency, bob_amplitude, turn_rates, wander_secs) = match style {
            LocomotionStyle::Cruise => (1.9, 0.32, (2.3, 2.5), (3.5, 7.5)),
            LocomotionStyle::Glide => (1.3, 0.30, (1.5, 1.8), (5.0, 10.0)),
            LocomotionStyle::DartAndHover => (2.4, 0.25, (3.0, 2.8), (2.5, 5.5)),
            LocomotionStyle::Undulate => (3.2, 0.45, (1.8, 2.2), (4.0, 9.0)),
            LocomotionStyle::BottomHop => (1.2, 0.10, (3.2, 3.0), (2.0, 5.0)),
            LocomotionStyle::WallAndSurfaceCling => (0.8, 0.05, (2.5, 2.5), (6.0, 12.0)),
        };
        Self {
            bob_frequency,
            bob_amplitude,
            turn_rates,
            wander_secs,
        }
    }
}

/// Compute soft repulsive steering away from any nearby decoration/obstacle.
fn obstacle_avoidance(x: f32, y: f32, obstacles: &[Obstacle], scale: f32) -> (f32, f32) {
    const PAD: f32 = 2.0;
    let mut fx = 0.0;
    let mut fy = 0.0;
    for obs in obstacles {
        let cx = obs.x + obs.width * 0.5;
        let cy = obs.y + obs.height * 0.5;
        let half_w = obs.width * 0.5 + PAD;
        let half_h = obs.height * 0.5 + PAD;

        let dx = x - cx;
        let dy = y - cy;
        if dx.abs() < half_w && dy.abs() < half_h {
            let nx = 1.0 - (dx.abs() / half_w);
            let ny = 1.0 - (dy.abs() / half_h);
            let proximity = nx.min(ny).clamp(0.0, 1.0);
            let push = scale * 2.2 * proximity;
            let len = (dx * dx + dy * dy).sqrt();
            if len > 0.001 {
                fx += (dx / len) * push;
                fy += (dy / len) * push;
            } else {
                // Directly on center: steer gently upward.
                fy -= push;
            }
        }
    }
    (fx, fy)
}

fn default_variety() -> f32 {
    DEFAULT_VARIETY
}

fn random_in_range(rng: &mut SmallRng, lo: f32, hi: f32) -> f32 {
    if (hi - lo).abs() <= f32::EPSILON || hi <= lo {
        lo
    } else {
        rng.random_range(lo..=hi)
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;

    use super::*;
    use crate::content::ContentRegistry;

    #[test]
    fn fish_stays_in_bounds_over_long_simulation() {
        let reg = ContentRegistry::builtin();
        let cfg = SimulationConfig::default();
        let mut rng = SmallRng::seed_from_u64(42);
        let species = reg.species.get("angelfish").unwrap();
        let mut fish = Fish::spawn(
            1,
            species,
            LifeStage::Adult,
            ColorVariant::Standard,
            60,
            20,
            10,
            &mut rng,
        );

        let obstacles = [Obstacle {
            x: 25.0,
            y: 12.0,
            width: 6.0,
            height: 5.0,
        }];
        for tick in 0..5_000 {
            let ctx = StepContext {
                obstacles: &obstacles,
                stress_reduction: 0.0,
                comfort_stress: 0.0,
                flock: Default::default(),
                ..StepContext::new(10, 60, 20, 100.0, &cfg)
            };
            fish.step(&ctx, species, &mut rng);
            let (min_x, max_x, min_y, max_y) = valid_bounds(60, 20, Some(species), fish.life_stage);
            assert!(
                (min_x..=max_x).contains(&fish.x),
                "x={} outside [{min_x}, {max_x}] at tick {tick}",
                fish.x
            );
            assert!(
                (min_y..=max_y).contains(&fish.y),
                "y={} outside [{min_y}, {max_y}] at tick {tick}",
                fish.y
            );
            assert!((0.0..=100.0).contains(&fish.hunger));
            assert!((0.0..=100.0).contains(&fish.health));
        }
    }

    #[test]
    fn simulation_speed_zero_pauses_fish() {
        let reg = ContentRegistry::builtin();
        let cfg = SimulationConfig {
            simulation_speed: 0.0,
            ..Default::default()
        };
        let mut rng = SmallRng::seed_from_u64(7);
        let species = reg.species.get("neon_tetra").unwrap();
        let mut fish = Fish::spawn(
            1,
            species,
            LifeStage::Adult,
            ColorVariant::Gold,
            60,
            20,
            10,
            &mut rng,
        );
        let before = (fish.x, fish.y, fish.age_ticks, fish.hunger);

        let ctx = StepContext {
            obstacles: &[],
            stress_reduction: 0.0,
            comfort_stress: 0.0,
            flock: Default::default(),
            ..StepContext::new(10, 60, 20, 100.0, &cfg)
        };
        fish.step(&ctx, species, &mut rng);
        assert_eq!((fish.x, fish.y, fish.age_ticks, fish.hunger), before);
    }

    #[test]
    fn preferred_depth_zones_separate_species() {
        let reg = ContentRegistry::builtin();
        let cfg = SimulationConfig::default();
        let mut rng = SmallRng::seed_from_u64(99);
        let tetra_def = reg.species.get("neon_tetra").unwrap();
        let cory_def = reg.species.get("corydoras_catfish").unwrap();

        let mut tetra = Fish::spawn(
            1,
            tetra_def,
            LifeStage::Adult,
            ColorVariant::Standard,
            80,
            30,
            10,
            &mut rng,
        );
        let mut cory = Fish::spawn(
            2,
            cory_def,
            LifeStage::Adult,
            ColorVariant::Standard,
            80,
            30,
            10,
            &mut rng,
        );

        let mut tetra_y_sum = 0.0f64;
        let mut cory_y_sum = 0.0f64;
        let samples = 1_000;
        for _ in 0..samples {
            let ctx = StepContext {
                obstacles: &[],
                stress_reduction: 0.0,
                comfort_stress: 0.0,
                flock: Default::default(),
                ..StepContext::new(10, 80, 30, 100.0, &cfg)
            };
            tetra.step(&ctx, tetra_def, &mut rng);
            cory.step(&ctx, cory_def, &mut rng);
            tetra_y_sum += tetra.y as f64;
            cory_y_sum += cory.y as f64;
        }
        let avg_tetra_y = tetra_y_sum / samples as f64;
        let avg_cory_y = cory_y_sum / samples as f64;
        assert!(
            avg_tetra_y < avg_cory_y - 5.0,
            "expected neon tetra (avg y={avg_tetra_y:.2}) to swim higher than corydoras (avg y={avg_cory_y:.2})"
        );
    }

    #[test]
    fn velocity_damping_prevents_instant_snapping() {
        let reg = ContentRegistry::builtin();
        let cfg = SimulationConfig::default();
        let mut rng = SmallRng::seed_from_u64(5);
        let species = reg.species.get("angelfish").unwrap();
        let mut fish = Fish::spawn(
            1,
            species,
            LifeStage::Adult,
            ColorVariant::Standard,
            80,
            24,
            10,
            &mut rng,
        );

        // Place fish moving right near the right wall so steering wants it to turn left.
        fish.x = 74.0;
        fish.vx = 1.5;
        fish.facing = Facing::Right;
        fish.wander_target = (10.0, 12.0);
        fish.wander_timer = 5.0;

        let ctx = StepContext {
            obstacles: &[],
            stress_reduction: 0.0,
            comfort_stress: 0.0,
            flock: Default::default(),
            ..StepContext::new(10, 80, 24, 100.0, &cfg)
        };
        fish.step(&ctx, species, &mut rng);
        // Should decelerate smoothly rather than immediately snapping to -1.5.
        assert!(
            fish.vx < 1.5 && fish.vx > 0.0,
            "expected smooth deceleration, got vx={}",
            fish.vx
        );
        assert_eq!(fish.facing, Facing::Right);
    }

    #[test]
    fn life_stages_progress_monotonically() {
        let stats = SpeciesStats {
            maturity_hours: 100.0,
            lifespan_hours: 1000.0,
            ..Default::default()
        };
        assert_eq!(LifeStage::from_age(0, 10, &stats), LifeStage::Fry);
        assert_eq!(
            LifeStage::from_age(
                LifeStage::Juvenile.initial_age_ticks(10, &stats),
                10,
                &stats
            ),
            LifeStage::Juvenile
        );
        assert_eq!(
            LifeStage::from_age(LifeStage::Adult.initial_age_ticks(10, &stats), 10, &stats),
            LifeStage::Adult
        );
        assert_eq!(
            LifeStage::from_age(LifeStage::Elder.initial_age_ticks(10, &stats), 10, &stats),
            LifeStage::Elder
        );
    }

    #[test]
    fn glass_climbing_fish_clings_to_the_nearest_wall() {
        use crate::sim::surface::{Contact, Heading, WallSide};

        let reg = ContentRegistry::builtin();
        let mut pleco = reg.species.get("corydoras_catfish").unwrap().clone();
        pleco.id = "test_pleco".into();
        pleco.movement.preferred_zones = vec![SwimZone::Bottom, SwimZone::GlassWall];
        let mut rng = SmallRng::seed_from_u64(4);
        let mut fish = Fish::spawn(
            1,
            &pleco,
            LifeStage::Adult,
            ColorVariant::Standard,
            60,
            20,
            10,
            &mut rng,
        );
        let bounds = valid_bounds(60, 20, Some(&pleco), LifeStage::Adult);
        let (min_x, max_x, _, max_y) = bounds;

        fish.x = min_x;
        fish.y = 8.0;
        fish.vy = -0.4;
        fish.update_contact(&pleco, bounds);
        assert_eq!(fish.contact.wall(), Some((WallSide::Left, Heading::Up)));

        fish.x = max_x - 0.5;
        fish.vy = 0.4;
        fish.update_contact(&pleco, bounds);
        assert_eq!(fish.contact.wall(), Some((WallSide::Right, Heading::Down)));

        // Holding still on the glass keeps its last heading.
        fish.vy = 0.0;
        fish.update_contact(&pleco, bounds);
        assert_eq!(fish.contact.wall(), Some((WallSide::Right, Heading::Down)));

        fish.x = 30.0;
        fish.y = max_y;
        fish.update_contact(&pleco, bounds);
        assert_eq!(fish.contact, Contact::Floor);

        // Swimming after prey isn't climbing.
        fish.x = min_x;
        fish.activity = Activity::Hunting {
            prey: CreatureRef::Fish(2),
            secs: 0.0,
        };
        fish.update_contact(&pleco, bounds);
        assert_eq!(fish.contact, Contact::Free);

        // Species that never climb never cling.
        let cory = reg.species.get("corydoras_catfish").unwrap();
        fish.activity = Activity::Idle;
        fish.update_contact(cory, bounds);
        assert_eq!(fish.contact, Contact::Free);
    }

    #[test]
    fn glass_climbing_fish_reaches_and_clings_to_the_glass() {
        let reg = ContentRegistry::builtin();
        let cfg = SimulationConfig::default();
        let mut pleco = reg.species.get("corydoras_catfish").unwrap().clone();
        pleco.id = "test_pleco".into();
        pleco.movement.preferred_zones = vec![SwimZone::GlassWall];
        let ctx = StepContext::new(10, 60, 20, 100.0, &cfg);
        for seed in 0..6 {
            let mut rng = SmallRng::seed_from_u64(seed);
            let mut fish = Fish::spawn(
                1,
                &pleco,
                LifeStage::Adult,
                ColorVariant::Standard,
                60,
                20,
                10,
                &mut rng,
            );
            let mut on_glass = 0;
            for _ in 0..6000 {
                fish.step(&ctx, &pleco, &mut rng);
                if fish.contact.wall().is_some() {
                    on_glass += 1;
                }
            }
            assert!(
                on_glass > 1000,
                "seed {seed}: only {on_glass} of 6000 ticks on the glass"
            );
        }
    }

    #[test]
    fn resting_fish_settles_flush_on_the_floor() {
        let reg = ContentRegistry::builtin();
        let cfg = SimulationConfig::default();
        let cory = reg.species.get("corydoras_catfish").unwrap();
        let ctx = StepContext::new(10, 60, 20, 100.0, &cfg);
        let (_, _, _, max_y) = valid_bounds(60, 20, Some(cory), LifeStage::Adult);
        let mut rng = SmallRng::seed_from_u64(11);
        let mut fish = Fish::spawn(
            1,
            cory,
            LifeStage::Adult,
            ColorVariant::Standard,
            60,
            20,
            10,
            &mut rng,
        );
        fish.x = 30.0;
        fish.y = max_y - 3.0;
        fish.vx = 0.0;
        fish.vy = 0.0;
        fish.activity = Activity::Resting { left: 60.0 };
        fish.activity_target = Some((30.0, max_y));

        // 20 seconds at 10 Hz: plenty of time to settle and stay settled across bob cycles.
        for tick in 0..200 {
            fish.step(&ctx, cory, &mut rng);
            if tick >= 100 {
                assert!(
                    (max_y - fish.y).abs() < 0.15 && fish.y.round() == max_y,
                    "tick {tick}: resting fish floated at y={} (max_y={max_y})",
                    fish.y
                );
            }
        }
    }

    #[test]
    fn sifting_fish_cruises_flush_along_the_floor() {
        let reg = ContentRegistry::builtin();
        let cfg = SimulationConfig::default();
        let cory = reg.species.get("corydoras_catfish").unwrap();
        let ctx = StepContext::new(10, 60, 20, 100.0, &cfg);
        let (min_x, max_x, _, max_y) = valid_bounds(60, 20, Some(cory), LifeStage::Adult);
        let mut rng = SmallRng::seed_from_u64(19);
        let mut fish = Fish::spawn(
            1,
            cory,
            LifeStage::Adult,
            ColorVariant::Standard,
            60,
            20,
            10,
            &mut rng,
        );
        fish.x = 20.0;
        fish.y = max_y - 2.0;
        fish.vx = 1.0;
        fish.vy = 0.0;
        fish.activity = Activity::Sifting { left: 40.0 };

        for tick in 0..200 {
            let dir = if fish.x >= max_x - 2.0 {
                -1.0
            } else if fish.x <= min_x + 2.0 {
                1.0
            } else if fish.vx.abs() > 0.05 {
                fish.vx.signum()
            } else {
                1.0
            };
            fish.activity_target = Some(((fish.x + dir * 4.0).clamp(min_x, max_x), max_y));
            fish.step(&ctx, cory, &mut rng);
            if tick >= 100 {
                assert!(
                    (max_y - fish.y).abs() < 0.25,
                    "tick {tick}: sifting fish floated at y={} (max_y={max_y})",
                    fish.y
                );
            }
        }
    }

    #[test]
    fn floor_clinger_reaches_substrate_with_floor_contact() {
        use crate::sim::surface::Contact;

        let reg = ContentRegistry::builtin();
        let cfg = SimulationConfig::default();
        let mut pleco = reg.species.get("corydoras_catfish").unwrap().clone();
        pleco.id = "test_pleco".into();
        pleco.movement.locomotion_style = LocomotionStyle::WallAndSurfaceCling;
        pleco.movement.preferred_zones = vec![SwimZone::Bottom];
        let ctx = StepContext::new(10, 60, 20, 100.0, &cfg);
        let (_, _, _, max_y) = valid_bounds(60, 20, Some(&pleco), LifeStage::Adult);
        // Enable glass_wall too so `update_contact` detects Contact::Floor.
        pleco.movement.preferred_zones = vec![SwimZone::Bottom, SwimZone::GlassWall];

        let mut rng = SmallRng::seed_from_u64(7);
        let mut fish = Fish::spawn(
            1,
            &pleco,
            LifeStage::Adult,
            ColorVariant::Standard,
            60,
            20,
            10,
            &mut rng,
        );
        fish.x = 30.0;
        fish.y = max_y - 3.0;
        fish.set_wander_target(35.0, max_y, 20.0);

        let mut on_floor = 0;
        for _ in 0..200 {
            fish.step(&ctx, &pleco, &mut rng);
            if fish.contact == Contact::Floor && (max_y - fish.y).abs() < 0.35 {
                on_floor += 1;
            }
        }
        assert!(
            on_floor > 50,
            "floor clinger only spent {on_floor} ticks flush on the floor (y={}, max_y={max_y})",
            fish.y
        );
    }
}

#[cfg(test)]
mod dash_tests {
    use super::*;
    use crate::content::ContentRegistry;
    use rand::SeedableRng;

    fn species() -> FishSpeciesDef {
        let reg = ContentRegistry::builtin();
        reg.species.get("neon_tetra").unwrap().clone()
    }

    #[test]
    fn individuals_differ_within_variance() {
        let def = species();
        let mut rng = SmallRng::seed_from_u64(1);
        let v = def.movement.speed_variance;
        let factors: Vec<f32> = (0..40)
            .map(|id| {
                let f = Fish::spawn(
                    id,
                    &def,
                    LifeStage::Adult,
                    ColorVariant::default(),
                    60,
                    20,
                    10,
                    &mut rng,
                );
                f.speed_factor(&def)
            })
            .collect();
        assert!(factors.iter().all(|f| (1.0 - v..=1.0 + v).contains(f)));
        let (min, max) = factors
            .iter()
            .fold((f32::MAX, f32::MIN), |a, &f| (a.0.min(f), a.1.max(f)));
        assert!(max - min > v, "fish should differ: {min}..{max}");
    }

    #[test]
    fn spook_dashes_then_cools_down() {
        let def = species();
        let mut rng = SmallRng::seed_from_u64(2);
        let mut f = Fish::spawn(
            1,
            &def,
            LifeStage::Adult,
            ColorVariant::default(),
            60,
            20,
            10,
            &mut rng,
        );
        assert!(f.spook(&def));
        assert!(f.is_dashing());
        assert!(!f.spook(&def), "no re-trigger mid-dash");
        f.count_down(10.0);
        assert!(!f.is_dashing());
        assert!(!f.spook(&def), "cooling down");
        f.count_down(100.0);
        assert!(f.spook(&def));
    }

    #[test]
    fn no_dash_when_multiplier_is_one() {
        let mut def = species();
        def.movement.dash_speed_multiplier = 1.0;
        let mut rng = SmallRng::seed_from_u64(3);
        let mut f = Fish::spawn(
            1,
            &def,
            LifeStage::Adult,
            ColorVariant::default(),
            60,
            20,
            10,
            &mut rng,
        );
        assert!(!f.spook(&def));
    }

    #[test]
    fn cruising_bottom_dweller_does_not_hover_a_row_above_the_floor() {
        let reg = ContentRegistry::builtin();
        let cfg = SimulationConfig::default();
        let cory = reg.species.get("corydoras_catfish").unwrap();
        let ctx = StepContext::new(10, 60, 20, 100.0, &cfg);
        let (_, _, _, max_y) = valid_bounds(60, 20, Some(cory), LifeStage::Adult);
        let mut rng = SmallRng::seed_from_u64(23);
        let mut fish = Fish::spawn(
            1,
            cory,
            LifeStage::Adult,
            ColorVariant::Standard,
            60,
            20,
            10,
            &mut rng,
        );
        fish.x = 30.0;
        fish.y = max_y - 4.0;
        fish.activity = Activity::Idle;
        fish.set_wander_target(40.0, max_y, 20.0);

        let mut near_floor = 0;
        for tick in 0..300 {
            fish.step(&ctx, cory, &mut rng);
            // Once heading for the floor, it is either still descending or
            // flush on it: never parked a row above.
            if fish.wander_target().1 >= max_y - 0.5 && fish.y > max_y - 1.0 {
                near_floor += 1;
                assert!(
                    fish.y.round() == max_y,
                    "tick {tick}: cruiser hovers at y={} (max_y={max_y})",
                    fish.y
                );
            }
        }
        assert!(
            near_floor > 20,
            "never settled onto the floor ({near_floor})"
        );
    }
}
