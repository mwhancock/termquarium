//! Cleaner invertebrates (snails, shrimp and the like) and the algae they
//! graze on.
//!
//! Invertebrates are simulated apart from [`crate::sim::entities::Fish`]
//! because their behaviour is surface-bound. Everything they do comes from
//! their species' traits, never their id:
//!
//! - `locomotion_style` picks the body plan ([`InvertebrateKind`]): a
//!   `bottom_hop` (or `dart_and_hover`) species scuttles along the floor in
//!   bursts with the odd hop; anything else crawls. A crawler with
//!   `glass_wall` in its `preferred_zones` climbs the side glass too.
//! - `grazes_tank_algae` rasps algae off the glass and gravel;
//!   `scavenges_detritus` picks up settled waste; dropped food is eaten per
//!   the `diet_profile` lists.
//! - `reproduction_mode` decides how it breeds: an `invertebrate_clutch` on
//!   the glass above the waterline, a `berried_carrier` carrying eggs until
//!   they hatch, or a `livebearer` releasing young directly.
//! - `activity_cycle` slows it down outside its active hours.
//!
//! The module also owns the tank's algae field, snail egg clutches and the
//! Cherry Shrimp "berried" lifecycle, plus the Tank Points economy used by the
//! shop overlay.

use std::f32::consts::TAU;

use rand::RngExt;
use rand::rngs::SmallRng;
use serde::{Deserialize, Serialize};

use crate::content::{FishSpeciesDef, FoodFit, LocomotionStyle, ReproductionMode, SpeciesClass};
use crate::sim::World;
use crate::sim::care::{FoodParticle, Waste};
use crate::sim::chemistry::{
    STRESS_HARMFUL, comfort_stress, is_bottom_dweller, relax_stress, stress_drain_per_hour,
};
use crate::sim::entities::{ColorVariant, Facing, LifeStage, Pace};
use crate::sim::nutrition::{appetite, meal_value};
use crate::sim::structures::{Climb, Hold, Structure, climbs_structures};
use crate::sim::surface::{Contact, Heading, WallSide};

/// Most algae cells the tank will hold at once.
pub const MAX_ALGAE: usize = 80;

// ── Algae ───────────────────────────────────────────────────────────────────

/// Where an algae patch is growing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlgaeSurface {
    /// A column of glass (the left or right wall).
    Glass,
    /// The top row of substrate.
    Substrate,
    /// A rooted plant's stem or leaf.
    Plant,
    /// A rock, driftwood or other decoration.
    Hardscape,
}

impl AlgaeSurface {
    pub fn is_structure(self) -> bool {
        matches!(self, Self::Plant | Self::Hardscape)
    }
}

/// A patch of algae growing on the glass, substrate, a plant or hardscape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlgaePatch {
    pub x: u16,
    pub y: u16,
    pub surface: AlgaeSurface,
    /// Amount of algae, `0.0..=1.0`.
    pub growth: f32,
    /// Stable per-patch seed for procedural detail.
    pub seed: u64,
    /// The plant or decoration cell it grows on; `x` and `y` follow it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
}

impl AlgaePatch {
    /// Whether a cleaner at `(x, y)` can rasp this patch.
    pub(super) fn within_reach(&self, x: f32, y: f32) -> bool {
        (f32::from(self.x) - x).abs() <= 1.0 && (f32::from(self.y) - y).abs() <= 1.0
    }

    /// The subtle green glyph for this patch's current growth.
    pub fn glyph(&self) -> char {
        if self.growth >= 0.5 { ';' } else { '"' }
    }
}

/// Chance per real second that a fresh algae patch appears.
pub(super) const ALGAE_SPAWN_CHANCE_PER_SEC: f64 = 0.03;
/// Growth gained per in-game hour, before suppression and config scaling.
const ALGAE_GROWTH_PER_HOUR: f32 = 0.35;

// ── Snails & shrimp ─────────────────────────────────────────────────────────

/// An invertebrate's body plan, which decides how it moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InvertebrateKind {
    /// A shelled crawler: creeps over the substrate (and the glass, if it
    /// climbs). Its young have hard shells.
    Snail,
    /// A scuttler: darts along the substrate in bursts, with the odd hop.
    Shrimp,
}

impl InvertebrateKind {
    /// The body plan of a species, from its `locomotion_style`.
    pub fn from_species(def: &FishSpeciesDef) -> Self {
        match def.movement.locomotion_style {
            LocomotionStyle::BottomHop | LocomotionStyle::DartAndHover => Self::Shrimp,
            _ => Self::Snail,
        }
    }
}

/// Speed of an invertebrate outside its active hours, as a share of normal.
const DROWSY_SPEED: f32 = 0.35;

/// The surface a snail is currently on (ignored by shrimp).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Surface {
    Floor,
    GlassLeft,
    GlassRight,
}

/// Well-fed fish lay down fat; well-fed invertebrates breed. Below this
/// hunger a mature, healthy adult is ready to reproduce.
pub const WELL_FED_HUNGER: f32 = 40.0;
/// Minimum health (0–100) needed to breed.
pub const BREED_HEALTH: f32 = 60.0;
/// In-game hours a snail clutch incubates before hatching.
pub const SNAIL_EGG_INCUBATION_HOURS: f32 = 3.0;
/// In-game hours a shrimp carries its eggs before releasing shrimplets.
pub const SHRIMP_BERRY_HOURS: f32 = 2.0;

/// Grazing rate, in algae units per second.
const GRAZE_PER_SEC: f32 = 0.2;
/// Hunger removed per unit of algae grazed.
pub(super) const ALGAE_NUTRITION: f32 = 25.0;
/// How close a shrimp must be to eat a flake or waste particle.
const SHRIMP_EAT_REACH: f32 = 1.3;
/// Share of a food's value an invertebrate gets from one bite: they are
/// smaller than fish, so a bite goes a little less far.
pub(super) const INVERTEBRATE_BITE_SHARE: f32 = 0.85;
/// How far, in cells, a cleaner will go for dropped food it eats.
const FOOD_SCENT_RADIUS: f32 = 14.0;
/// Furthest a cleaner stands to either side of a shared target, so a group
/// spreads out. Kept inside the grazing and eating reach.
const PERSONAL_SPACE: f32 = 0.8;
/// How close counts as having arrived at a floor goal.
const ARRIVE_REACH: f32 = 0.15;
/// Hunger removed by one particle of waste.
pub(super) const WASTE_NUTRITION: f32 = 5.0;

/// Shrimp burst-and-coast cadence.
const SHRIMP_BURST_RATE: f32 = 2.4;
/// Downward acceleration during a hop, in cells per second².
const SHRIMP_GRAVITY: f32 = 6.0;
/// Chance a shrimp hops when its movement timer expires.
const SHRIMP_HOP_CHANCE: f64 = 0.35;

/// Water-quality points stabilised per hour per point of cleaner rating.
const CLEANING_STABILISATION: f32 = 8.0;
/// Waste particles produced per point of a species' `waste_per_hour`.
pub(super) const WASTE_PARTICLES_PER_POINT: f32 = 3.0;

/// A snail or shrimp in the tank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Invertebrate {
    pub id: u64,
    pub species_id: String,
    pub kind: InvertebrateKind,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub facing: Facing,
    /// Hunger on a `0.0..=100.0` scale (`0.0` = full, `100.0` = starving).
    pub hunger: f32,
    /// Health on a `0.0..=100.0` scale.
    pub health: f32,
    pub age_ticks: u64,
    pub life_stage: LifeStage,
    pub anim_offset: u64,
    /// Surface a snail is crawling on.
    pub surface: Surface,
    /// Snails on the glass: `-1` crawling up, `+1` crawling down.
    pub glass_dir: f32,
    /// Shrimp: drives the burst-and-coast cadence.
    pub burst_phase: f32,
    /// Shrimp: currently mid-hop.
    pub airborne: bool,
    /// Countdown to the next movement decision, in seconds.
    pub move_timer: f32,
    /// Seconds until this adult can breed again.
    pub breed_cooldown: f32,
    /// Shrimp: carrying eggs.
    pub berried: bool,
    /// Shrimp: seconds spent berried.
    pub berry_secs: f32,
    /// Nearest algae patch / piece of food, set by the world each tick.
    pub target: Option<(f32, f32)>,
    /// Shrimp: the column being wandered to when there is nothing to eat.
    #[serde(default)]
    pub wander_x: Option<f32>,
    /// A visit to a plant or decoration, if one is under way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub climb: Option<Climb>,
    /// Seconds before it will explore another structure.
    #[serde(default)]
    pub climb_rest: f32,
    /// Stable per-entity seed.
    pub seed: u64,
    /// Animation phase.
    pub phase: f32,
    /// Seconds until the next waste particle.
    pub waste_timer: f32,
    /// Stress on a `0.0..=100.0` scale, drifting toward how far the water
    /// sits from what its species prefers.
    #[serde(default)]
    pub stress: f32,
    pub dead: bool,
}

/// What a breeding roll produced, for the world to act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvEvent {
    None,
    /// It wants to lay a clutch of `eggs` on the glass by the waterline.
    Clutch {
        eggs: u16,
    },
    /// It is releasing `eggs` young (a berried carrier's eggs hatching, or a
    /// livebearer giving birth).
    Brood {
        eggs: u16,
    },
}

/// A clutch of snail eggs incubating on the glass near the waterline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EggClutch {
    pub x: u16,
    pub y: u16,
    pub species_id: String,
    pub eggs: u16,
    pub incubate_secs: f32,
    pub total_secs: f32,
    pub seed: u64,
}

impl EggClutch {
    /// Incubation progress, `0.0..=1.0`.
    pub fn progress(&self) -> f32 {
        if self.total_secs <= 0.0 {
            1.0
        } else {
            (self.incubate_secs / self.total_secs).clamp(0.0, 1.0)
        }
    }

    pub fn ready(&self) -> bool {
        self.incubate_secs >= self.total_secs
    }

    /// Glyph for the clutch, showing incubation progress.
    pub fn glyph(&self) -> char {
        if self.progress() >= 0.75 { 'O' } else { 'o' }
    }
}

// ── Spawning ────────────────────────────────────────────────────────────────

impl Invertebrate {
    /// Spawn a creature of `def` at a random valid spot on its preferred surface.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        id: u64,
        def: &FishSpeciesDef,
        life_stage: LifeStage,
        width: u16,
        water_rows: u16,
        tick_rate: u32,
        rng: &mut SmallRng,
    ) -> Self {
        let kind = InvertebrateKind::from_species(def);
        let bottom = water_rows.saturating_sub(1) as f32;
        let max_x = width.saturating_sub(1) as f32;

        let (surface, x, y) = if width == 0 || water_rows == 0 {
            (Surface::Floor, 0.0, 0.0)
        } else if kind == InvertebrateKind::Snail && def.movement.climbs_glass() {
            match rng.random_range(0..3u8) {
                0 => (Surface::GlassLeft, 0.0, rand_f32(rng, 0.0, bottom)),
                1 => (Surface::GlassRight, max_x, rand_f32(rng, 0.0, bottom)),
                _ => (Surface::Floor, rand_f32(rng, 0.0, max_x), bottom),
            }
        } else {
            (Surface::Floor, rand_f32(rng, 0.0, max_x), bottom)
        };

        Self {
            id,
            species_id: def.id.clone(),
            kind,
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            facing: if rng.random_bool(0.5) {
                Facing::Right
            } else {
                Facing::Left
            },
            hunger: rand_f32(rng, 5.0, 25.0),
            health: 100.0,
            age_ticks: life_stage.initial_age_ticks(tick_rate, &def.stats),
            life_stage,
            anim_offset: rng.random_range(0..64u64),
            surface,
            glass_dir: -1.0,
            burst_phase: rand_f32(rng, 0.0, TAU),
            airborne: false,
            move_timer: rand_f32(rng, 0.5, 3.0),
            breed_cooldown: 0.0,
            berried: false,
            berry_secs: 0.0,
            target: None,
            wander_x: None,
            climb: None,
            climb_rest: 0.0,
            seed: rng.random(),
            phase: rand_f32(rng, 0.0, TAU),
            waste_timer: rand_f32(rng, 120.0, 1200.0),
            stress: 0.0,
            dead: false,
        }
    }

    /// Take one bite of `food`, which suits this creature as `fit`.
    pub(super) fn eat(&mut self, food: &mut FoodParticle, fit: FoodFit) {
        let value = meal_value(food.props().nutrition, fit) * INVERTEBRATE_BITE_SHARE;
        food.take_bite();
        self.hunger = (self.hunger - value).max(0.0);
    }

    pub fn is_alive(&self) -> bool {
        !self.dead
    }

    /// The surface this creature is on, with its heading if it is on the
    /// glass (`glass_dir < 0` is climbing up).
    pub fn contact(&self) -> Contact {
        let heading = if self.glass_dir < 0.0 {
            Heading::Up
        } else {
            Heading::Down
        };
        match self.surface {
            Surface::Floor if self.airborne || self.is_on_structure() => Contact::Free,
            Surface::Floor => Contact::Floor,
            Surface::GlassLeft => Contact::Wall {
                side: WallSide::Left,
                heading,
            },
            Surface::GlassRight => Contact::Wall {
                side: WallSide::Right,
                heading,
            },
        }
    }

    /// Glyph for a freshly hatched baby, drawn instead of the full sprite.
    pub fn baby_glyph(&self) -> char {
        match self.kind {
            InvertebrateKind::Snail => 'o',
            InvertebrateKind::Shrimp => '.',
        }
    }

    /// Advance this creature one tick: ageing, hunger, health, movement and
    /// breeding. Feeding is handled by the world, which owns the algae and
    /// the debris. `awake` is how active its species is under the current
    /// lighting (see [`crate::sim::daylight`]).
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        def: &FishSpeciesDef,
        dt: f32,
        tick_rate: u32,
        width: u16,
        water_rows: u16,
        water_quality: f32,
        comfort: f32,
        breeding_rate: f32,
        awake: f32,
        rng: &mut SmallRng,
    ) -> InvEvent {
        if self.dead {
            return InvEvent::None;
        }
        self.grow_older(1, tick_rate, def);
        self.metabolise(dt, def, water_quality, comfort, Pace::LIVE);
        if self.check_death(tick_rate, def) {
            return InvEvent::None;
        }

        self.breed_cooldown = (self.breed_cooldown - dt).max(0.0);

        self.move_stage(def, dt, width, water_rows, awake, rng);

        self.reproduce(def, dt, breeding_rate, rng)
    }

    /// Age by `ticks` ticks, moving on to a later life stage when due.
    pub(super) fn grow_older(&mut self, ticks: u64, tick_rate: u32, def: &FishSpeciesDef) {
        self.age_ticks = self.age_ticks.saturating_add(ticks);
        let stage = LifeStage::from_age(self.age_ticks, tick_rate, &def.stats);
        if stage > self.life_stage {
            self.life_stage = stage;
        }
    }

    /// Hunger and stress damage (or recovery) over `dt` sim seconds, at
    /// `pace`. `comfort` is the target stress from water chemistry (see
    /// [`crate::sim::chemistry::comfort_stress`]).
    pub(super) fn metabolise(
        &mut self,
        dt: f32,
        def: &FishSpeciesDef,
        water_quality: f32,
        comfort: f32,
        pace: Pace,
    ) {
        let hours = dt / 3600.0;
        self.hunger = (self.hunger + def.stats.hunger_per_hour * hours * pace.metabolism)
            .min(pace.hunger_cap.max(self.hunger))
            .clamp(0.0, 100.0);
        self.stress = relax_stress(self.stress, comfort, hours);

        let stressed = water_quality < def.stats.min_water_quality || self.hunger >= 95.0;
        let wear = stress_drain_per_hour(self.stress) * hours * pace.stress;
        if stressed {
            self.health = (self.health - 3.0 * hours * pace.stress).clamp(0.0, 100.0);
        }
        if wear > 0.0 {
            self.health = (self.health - wear).clamp(0.0, 100.0);
        } else if !stressed
            && self.hunger < 60.0
            && self.health < 100.0
            && self.stress < STRESS_HARMFUL
        {
            self.health = (self.health + 2.0 * hours).clamp(0.0, 100.0);
        }
    }

    /// Whether this creature has reached the end of its lifespan.
    pub fn is_past_lifespan(&self, tick_rate: u32, def: &FishSpeciesDef) -> bool {
        let lifespan_ticks = def.stats.lifespan_hours * tick_rate.max(1) as f32 * 3600.0;
        self.age_ticks as f32 >= lifespan_ticks
    }

    /// Mark the creature dead if its health or lifespan has run out.
    /// Returns whether it is dead.
    pub(super) fn check_death(&mut self, tick_rate: u32, def: &FishSpeciesDef) -> bool {
        if self.health <= 0.0 || self.is_past_lifespan(tick_rate, def) {
            self.dead = true;
        }
        self.dead
    }

    /// Roll for breeding and carry any eggs a step further over `dt` sim
    /// seconds, reporting a clutch or brood for the world to place.
    pub(super) fn reproduce(
        &mut self,
        def: &FishSpeciesDef,
        dt: f32,
        breeding_rate: f32,
        rng: &mut SmallRng,
    ) -> InvEvent {
        let hours = dt / 3600.0;
        let fed = self.hunger < WELL_FED_HUNGER && self.health >= BREED_HEALTH;
        if def.breeding.breeds()
            && fed
            && self.life_stage >= LifeStage::Adult
            && self.breed_cooldown <= 0.0
        {
            let rate = def.breeding.chance_per_hour * breeding_rate;
            let p = (1.0 - (-rate * hours).exp()).clamp(0.0, 1.0);
            if p > 0.0 && rng.random_bool(p as f64) {
                let eggs = roll_brood(def, rng);
                self.breed_cooldown = def.breeding.cooldown_hours * 3600.0;
                match def.breeding.reproduction_mode {
                    ReproductionMode::InvertebrateClutch => return InvEvent::Clutch { eggs },
                    ReproductionMode::BerriedCarrier => {
                        self.berried = true;
                        self.berry_secs = 0.0;
                    }
                    ReproductionMode::None => {}
                    // Livebearers, and any fish-only mode content validation
                    // would have refused, release their young directly.
                    _ => return InvEvent::Brood { eggs },
                }
            }
        }

        if self.berried {
            self.berry_secs += dt;
            if self.berry_secs >= SHRIMP_BERRY_HOURS * 3600.0 {
                self.berried = false;
                self.berry_secs = 0.0;
                return InvEvent::Brood {
                    eggs: roll_brood(def, rng),
                };
            }
        }
        InvEvent::None
    }

    fn move_stage(
        &mut self,
        def: &FishSpeciesDef,
        dt: f32,
        width: u16,
        water_rows: u16,
        awake: f32,
        rng: &mut SmallRng,
    ) {
        // The world moves climbers (see `crate::sim::structures`).
        if self.is_on_structure() {
            return;
        }
        let drowsy = DROWSY_SPEED + (1.0 - DROWSY_SPEED) * awake.clamp(0.0, 1.0);
        let speed = def.movement.speed * self.life_stage.speed_scale() * drowsy;
        let max_x = width.saturating_sub(1) as f32;
        let bottom = water_rows.saturating_sub(1) as f32;
        match self.kind {
            InvertebrateKind::Snail => {
                let climbs = def.movement.climbs_glass();
                self.crawl_snail(speed, dt, max_x, bottom, climbs);
            }
            InvertebrateKind::Shrimp => self.scuttle_shrimp(speed, dt, max_x, bottom, rng),
        }
    }

    fn crawl_snail(&mut self, speed: f32, dt: f32, max_x: f32, bottom: f32, climbs: bool) {
        match self.surface {
            Surface::Floor => {
                let dir = match self.target {
                    // Algae on the side glass is climbed to, so head right at it.
                    Some((tx, _)) if tx <= 0.0 || tx >= max_x => (tx - self.x).signum(),
                    Some((tx, _)) => {
                        let gap = self.beside(tx, max_x) - self.x;
                        if gap.abs() > ARRIVE_REACH {
                            gap.signum()
                        } else {
                            0.0
                        }
                    }
                    None if self.vx.abs() > 1e-3 => self.vx.signum(),
                    None => {
                        if self.facing == Facing::Right {
                            1.0
                        } else {
                            -1.0
                        }
                    }
                };
                self.vx = dir * speed;
                self.vy = 0.0;
                self.x += self.vx * dt;
                self.y = bottom;
                self.airborne = false;
                if max_x <= 0.0 {
                    self.x = 0.0;
                } else if self.x <= 0.0 {
                    self.x = 0.0;
                    if climbs {
                        self.surface = Surface::GlassLeft;
                        self.glass_dir = -1.0;
                    } else {
                        // Can't climb: turn back along the floor.
                        self.vx = speed;
                    }
                } else if self.x >= max_x {
                    self.x = max_x;
                    if climbs {
                        self.surface = Surface::GlassRight;
                        self.glass_dir = -1.0;
                    } else {
                        self.vx = -speed;
                    }
                }
                self.update_facing();
            }
            Surface::GlassLeft | Surface::GlassRight => {
                if max_x <= 0.0 {
                    self.surface = Surface::Floor;
                    self.x = 0.0;
                    return;
                }
                self.x = if self.surface == Surface::GlassLeft {
                    0.0
                } else {
                    max_x
                };
                if let Some((tx, ty)) = self.target
                    && (tx - self.x).abs() < 1.0
                    && (ty - self.y).abs() > 0.5
                {
                    self.glass_dir = (ty - self.y).signum();
                }
                self.vx = 0.0;
                self.vy = self.glass_dir * speed;
                self.y = (self.y + self.vy * dt).clamp(0.0, bottom);
                if self.y <= 0.0 {
                    self.glass_dir = 1.0;
                } else if self.y >= bottom {
                    self.surface = Surface::Floor;
                    self.vx = if self.x <= 0.0 { speed } else { -speed };
                }
                self.facing = if self.x <= 0.0 {
                    Facing::Right
                } else {
                    Facing::Left
                };
            }
        }
    }

    fn scuttle_shrimp(&mut self, speed: f32, dt: f32, max_x: f32, bottom: f32, rng: &mut SmallRng) {
        self.burst_phase = (self.burst_phase + dt * SHRIMP_BURST_RATE) % TAU;
        let wave = 0.35 + 0.65 * (0.5 + 0.5 * self.burst_phase.sin());
        let goal = match self.target {
            Some((tx, _)) => {
                self.wander_x = None;
                self.beside(tx, max_x)
            }
            None => match self.wander_x {
                Some(w) if w <= max_x && (w - self.x).abs() > ARRIVE_REACH => w,
                _ => {
                    // Anywhere along the floor, clear of the side glass.
                    let w = if max_x >= 2.0 {
                        rand_f32(rng, 1.0, max_x - 1.0)
                    } else {
                        max_x * 0.5
                    };
                    self.wander_x = Some(w);
                    w
                }
            },
        };
        let gap = goal - self.x;
        self.vx = if gap.abs() > ARRIVE_REACH {
            // Never step past the goal.
            gap.signum() * (speed * wave).min(gap.abs() / dt.max(f32::EPSILON))
        } else {
            0.0
        };
        self.x += self.vx * dt;
        self.x = self.x.clamp(0.0, max_x);

        if self.airborne {
            self.vy += SHRIMP_GRAVITY * dt;
            self.y = (self.y + self.vy * dt).max(0.0);
            if self.y >= bottom {
                self.y = bottom;
                self.vy = 0.0;
                self.airborne = false;
                self.move_timer = rand_f32(rng, 0.8, 3.0);
            }
        } else {
            self.y = bottom;
            self.move_timer -= dt;
            if self.move_timer <= 0.0 {
                self.move_timer = rand_f32(rng, 1.5, 5.0);
                if rng.random_bool(SHRIMP_HOP_CHANCE) {
                    self.airborne = true;
                    self.vy = -rand_f32(rng, 1.2, 2.4);
                }
            }
        }
        self.update_facing();
    }

    /// This creature's own place beside a target at column `tx`. By the side
    /// glass the places fan inward, so creatures do not stack against it.
    fn beside(&self, tx: f32, max_x: f32) -> f32 {
        let offset = personal_offset(self.seed);
        let inward = (offset + 1.0) * 0.5;
        let offset = if tx < PERSONAL_SPACE {
            inward
        } else if tx > max_x - PERSONAL_SPACE {
            -inward
        } else {
            offset
        };
        (tx + offset * PERSONAL_SPACE).clamp(0.0, max_x)
    }

    fn update_facing(&mut self) {
        if self.vx > 0.05 {
            self.facing = Facing::Right;
        } else if self.vx < -0.05 {
            self.facing = Facing::Left;
        }
    }

    /// Clamp this creature into a tank of `(width, water_rows)`.
    pub fn clamp_to_tank(&mut self, width: u16, water_rows: u16) {
        if width == 0 || water_rows == 0 {
            self.x = 0.0;
            self.y = 0.0;
            return;
        }
        let max_x = (width - 1) as f32;
        let bottom = (water_rows - 1) as f32;
        self.x = self.x.clamp(0.0, max_x);
        self.y = self.y.clamp(0.0, bottom);
        match self.surface {
            Surface::GlassLeft => self.x = 0.0,
            Surface::GlassRight => self.x = max_x,
            // A shrimp mid-hop stays in the water; it lands on its own.
            Surface::Floor if !self.airborne && !self.is_on_structure() => self.y = bottom,
            Surface::Floor => {}
        }
        if self.surface != Surface::Floor && max_x <= 0.0 {
            self.surface = Surface::Floor;
        }
        self.target = None;
    }
}

/// Roll a brood size within the species' configured bounds.
pub(super) fn roll_brood(def: &FishSpeciesDef, rng: &mut SmallRng) -> u16 {
    let min = def.breeding.brood_min();
    let max = def.breeding.brood_max();
    rng.random_range(min..=max)
}

/// A stable offset in `-1.0..=1.0` for a creature's `seed`.
pub(super) fn personal_offset(seed: u64) -> f32 {
    (seed % 1001) as f32 / 500.0 - 1.0
}

pub(super) fn rand_f32(rng: &mut SmallRng, lo: f32, hi: f32) -> f32 {
    if hi <= lo {
        lo
    } else {
        rng.random_range(lo..=hi)
    }
}

// ── World integration ───────────────────────────────────────────────────────

/// What kind of entry a shop row sells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShopCategory {
    Fish,
    Invertebrate,
    Plant,
    Hardscape,
}

/// One row of the shop catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShopItem {
    pub species_id: String,
    pub name: String,
    pub category: ShopCategory,
    pub price: u32,
    pub count: usize,
}

/// Passively earned Tank Points per second before the ecosystem modifier.
pub const TANK_POINTS_PER_SECOND: f64 = 0.08;
/// Most Tank Points a player can bank.
pub const MAX_TANK_POINTS: f64 = 9_999.0;

impl World {
    fn has_room(&self, species_id: &str, max_population: u16) -> bool {
        max_population == 0 || self.population(species_id) < max_population as usize
    }

    /// Total living (or incubating) members of a species, across fish,
    /// invertebrates and clutches.
    pub fn population(&self, species_id: &str) -> usize {
        self.fish
            .iter()
            .filter(|f| f.species_id == species_id)
            .count()
            + self
                .invertebrates
                .iter()
                .filter(|i| i.species_id == species_id)
                .count()
            + self
                .egg_clutches
                .iter()
                .filter(|c| c.species_id == species_id)
                .count()
    }

    /// Spawn an invertebrate of `species_id` at a random valid spot.
    pub fn spawn_invertebrate(&mut self, species_id: &str, life_stage: LifeStage) -> Option<u64> {
        let def = self.registry.species.get(species_id)?;
        if def.class != SpeciesClass::Invertebrate || !self.has_room(species_id, def.max_population)
        {
            return None;
        }
        let id = self.next_invertebrate_id;
        self.next_invertebrate_id = self.next_invertebrate_id.wrapping_add(1);
        let inv = Invertebrate::spawn(
            id,
            def,
            life_stage,
            self.width,
            self.water_rows(),
            self.tick_rate,
            &mut self.rng,
        );
        self.invertebrates.push(inv);
        Some(id)
    }

    /// Spawn an invertebrate at a specific cell (used for newborn shrimplets).
    pub fn spawn_invertebrate_at(
        &mut self,
        species_id: &str,
        life_stage: LifeStage,
        x: f32,
        y: f32,
    ) -> Option<u64> {
        let def = self.registry.species.get(species_id)?;
        if def.class != SpeciesClass::Invertebrate || !self.has_room(species_id, def.max_population)
        {
            return None;
        }
        let id = self.next_invertebrate_id;
        self.next_invertebrate_id = self.next_invertebrate_id.wrapping_add(1);
        let mut inv = Invertebrate::spawn(
            id,
            def,
            life_stage,
            self.width,
            self.water_rows(),
            self.tick_rate,
            &mut self.rng,
        );
        inv.x = x.clamp(0.0, self.width.saturating_sub(1) as f32);
        inv.y = y.clamp(0.0, self.water_rows().saturating_sub(1) as f32);
        inv.surface = Surface::Floor;
        inv.airborne = false;
        self.invertebrates.push(inv);
        Some(id)
    }

    /// The shop catalog: every fish, cleaner invertebrate, and plant cutting,
    /// priced and with its current count.
    pub fn shop_items(&self) -> Vec<ShopItem> {
        let mut items: Vec<ShopItem> = self
            .registry
            .species
            .iter()
            .map(|def| ShopItem {
                species_id: def.id.clone(),
                name: def.name.clone(),
                category: match def.class {
                    SpeciesClass::Fish => ShopCategory::Fish,
                    SpeciesClass::Invertebrate => ShopCategory::Invertebrate,
                },
                price: species_price(def),
                count: self.population(&def.id),
            })
            .chain(self.registry.plants.iter().map(|def| ShopItem {
                species_id: def.id.clone(),
                name: def.name.clone(),
                category: ShopCategory::Plant,
                price: crate::sim::flora::plant_price(def),
                count: self.plant_count(&def.id),
            }))
            .chain(self.registry.decor.iter().map(|def| ShopItem {
                species_id: def.id.clone(),
                name: def.name.clone(),
                category: ShopCategory::Hardscape,
                price: crate::sim::hardscape::decor_price(def),
                count: self.decoration_count(&def.id),
            }))
            .collect();
        items.sort_by(|a, b| {
            category_rank(a.category)
                .cmp(&category_rank(b.category))
                .then_with(|| a.price.cmp(&b.price))
                .then_with(|| a.name.cmp(&b.name))
        });
        items
    }

    /// Buy a species, plant cutting, or hardscape decoration with Tank Points.
    pub fn buy(&mut self, species_id: &str) -> Result<(), String> {
        self.acquire(species_id, true)
    }

    /// Add a species, plant cutting, or hardscape decoration to the tank,
    /// paying its Tank Point price when `charge` is set (free build skips it).
    pub fn acquire(&mut self, species_id: &str, charge: bool) -> Result<(), String> {
        if self.registry.species.get(species_id).is_none() {
            if self.registry.plants.get(species_id).is_some() {
                return self.acquire_plant(species_id, charge);
            }
            if self.registry.decor.get(species_id).is_some() {
                return self.acquire_decoration(species_id, charge);
            }
        }
        let (price, class, name, max_population) = match self.registry.species.get(species_id) {
            Some(def) => (
                species_price(def),
                def.class,
                def.name.clone(),
                def.max_population,
            ),
            None => return Err(format!("unknown species `{species_id}`")),
        };
        if charge && self.tank_points + f64::EPSILON < f64::from(price) {
            let msg = format!("need {price} TP for a {name}");
            self.notify(msg.clone());
            return Err(msg);
        }
        if !self.has_room(species_id, max_population) || self.tank_room() == 0 {
            let msg = format!("the tank is full for {name}");
            self.notify(msg.clone());
            return Err(msg);
        }
        let spawned = match class {
            SpeciesClass::Fish => self
                .spawn_fish(species_id, LifeStage::Adult, ColorVariant::Standard)
                .is_some(),
            SpeciesClass::Invertebrate => self
                .spawn_invertebrate(species_id, LifeStage::Adult)
                .is_some(),
        };
        if !spawned {
            let msg = format!("the tank is full for {name}");
            self.notify(msg.clone());
            return Err(msg);
        }
        if charge {
            self.tank_points -= f64::from(price);
            self.notify(format!("Bought a {name} for {price} TP"));
        } else {
            self.notify(format!("Added a {name} (free build)"));
        }
        Ok(())
    }

    /// Advance algae, invertebrates, eggs and the Tank Points economy.
    pub(super) fn step_invertebrates(&mut self, dt: f32, real_dt: f32) {
        if self.width == 0 || self.water_rows() == 0 {
            self.invertebrates.clear();
            self.algae.clear();
            self.egg_clutches.clear();
            return;
        }

        let structures = self.structures();
        self.sync_structure_algae(&structures);
        self.grow_algae(dt, &structures);
        self.spawn_algae(real_dt);
        self.spawn_structure_algae(real_dt, &structures);
        self.assign_invertebrate_targets();

        let width = self.width;
        let water_rows = self.water_rows();
        let bottom = water_rows.saturating_sub(1) as f32;
        let max_x = (width - 1) as f32;
        let tick_rate = self.tick_rate;
        let breeding_rate = self.config.breeding_rate;
        let water_quality = self.water_quality;
        let chemistry = self.chemistry();

        let mut newborns: Vec<(String, f32, f32)> = Vec::new();
        let mut laid_clutch: Option<String> = None;
        let phase = self.light_phase();

        for i in 0..self.invertebrates.len() {
            self.drive_climb(i, dt, &structures);
            let Some(def) = self.registry.species.get(&self.invertebrates[i].species_id) else {
                continue;
            };
            // Feed first, then move and roll for reproduction, so a meal this
            // tick can tip a borderline adult over the well-fed threshold.
            feed_invertebrate(
                &mut self.invertebrates[i],
                def,
                dt,
                &mut self.algae,
                &mut self.food,
                &mut self.waste,
            );

            let comfort =
                comfort_stress(&def.stats, is_bottom_dweller(&def.movement), &chemistry).0;
            let event = self.invertebrates[i].step(
                def,
                dt,
                tick_rate,
                width,
                water_rows,
                water_quality,
                comfort,
                breeding_rate,
                crate::sim::daylight::activity_level(def.movement.activity_cycle, phase),
                &mut self.rng,
            );

            match event {
                // A crowded tank has no room for babies.
                InvEvent::Clutch { .. } | InvEvent::Brood { .. } if self.tank_room() == 0 => {}
                InvEvent::Clutch { eggs } => {
                    let x = clutch_column(&self.invertebrates[i], width);
                    let y = if rand_f32(&mut self.rng, 0.0, 1.0) < 0.5 {
                        0
                    } else {
                        1.min(water_rows - 1)
                    };
                    self.egg_clutches.push(EggClutch {
                        x,
                        y,
                        species_id: self.invertebrates[i].species_id.clone(),
                        eggs,
                        incubate_secs: 0.0,
                        total_secs: SNAIL_EGG_INCUBATION_HOURS * 3600.0,
                        seed: self.invertebrates[i].seed,
                    });
                    laid_clutch = Some(def.name.clone());
                }
                InvEvent::Brood { eggs } => {
                    for _ in 0..eggs {
                        let dx = rand_f32(&mut self.rng, -1.5, 1.5);
                        newborns.push((
                            self.invertebrates[i].species_id.clone(),
                            self.invertebrates[i].x + dx,
                            bottom,
                        ));
                    }
                }
                InvEvent::None => {}
            }

            // Drop a little waste, inlined so `def` (borrowed from the
            // registry) stays alive across the loop.
            let inv = &mut self.invertebrates[i];
            if inv.is_alive() {
                inv.waste_timer -= dt;
                if inv.waste_timer <= 0.0 {
                    let per_hour = def.stats.waste_per_hour * WASTE_PARTICLES_PER_POINT;
                    if per_hour > 0.0 && per_hour.is_finite() {
                        let mean_interval = 3600.0 / per_hour;
                        inv.waste_timer = mean_interval * rand_f32(&mut self.rng, 0.5, 1.5);
                        let x = inv.x.clamp(0.0, max_x);
                        let y = inv.y.clamp(0.0, bottom);
                        self.waste.push(Waste {
                            x,
                            y,
                            settled_secs: None,
                        });
                    } else {
                        inv.waste_timer = 3600.0;
                    }
                }
            }
        }

        if let Some(name) = laid_clutch {
            self.notify(format!("A {name} laid an egg clutch"));
        }

        for (species_id, x, y) in newborns {
            if self.tank_room() == 0
                || self
                    .spawn_invertebrate_at(&species_id, LifeStage::Fry, x, y)
                    .is_none()
            {
                break;
            }
        }

        self.hatch_clutches(dt);
        self.stabilise_water(dt);

        let before = self.invertebrates.len();
        self.invertebrates.retain(Invertebrate::is_alive);
        if self.invertebrates.len() < before {
            let n = before - self.invertebrates.len();
            self.notify(format!(
                "{n} invertebrate{} died",
                if n == 1 { "" } else { "s" }
            ));
        }

        let gained = self.tank_points_per_second() * f64::from(dt.max(0.0));
        self.tank_points = (self.tank_points + gained).min(MAX_TANK_POINTS);
    }

    pub(super) fn grow_algae(&mut self, dt: f32, structures: &[Structure]) {
        let hours = dt / 3600.0;
        let suppression = self.algae_suppression();
        let rate =
            ALGAE_GROWTH_PER_HOUR * self.config.algae_growth * (1.0 - suppression).max(0.0) * hours;
        let conditions = if self.algae.iter().any(|a| a.hold.is_some()) {
            self.fouling_conditions()
        } else {
            0.0
        };
        for patch in &mut self.algae {
            let factor = match patch.hold {
                Some(hold) => structures
                    .iter()
                    .find(|s| s.host == hold.host)
                    .map_or(0.0, |s| s.fouling * conditions),
                None => 1.0,
            };
            patch.growth = (patch.growth + rate * factor).clamp(0.0, 1.0);
        }
    }

    fn spawn_algae(&mut self, real_dt: f32) {
        if self.open_algae_count() >= MAX_ALGAE || real_dt <= 0.0 {
            return;
        }
        let p = ALGAE_SPAWN_CHANCE_PER_SEC * f64::from(real_dt);
        if !self.rng.random_bool(p.min(1.0)) {
            return;
        }
        self.add_algae_patch();
    }

    /// Patches on the glass and gravel, which have their own limit.
    pub(super) fn open_algae_count(&self) -> usize {
        self.algae
            .iter()
            .filter(|a| !a.surface.is_structure())
            .count()
    }

    /// Start a fresh algae patch on a random glass or substrate cell.
    ///
    /// The tank must have at least one column and one row of water.
    pub(super) fn add_algae_patch(&mut self) {
        let water = self.water_rows();
        let bottom = water - 1;
        let (x, y, surface) = match self.rng.random_range(0..3u8) {
            0 => (0u16, self.rng.random_range(0..=bottom), AlgaeSurface::Glass),
            1 => (
                self.width - 1,
                self.rng.random_range(0..=bottom),
                AlgaeSurface::Glass,
            ),
            _ => (
                self.rng.random_range(0..self.width),
                bottom,
                AlgaeSurface::Substrate,
            ),
        };
        self.algae.push(AlgaePatch {
            x,
            y,
            surface,
            growth: 0.05,
            seed: self.rng.random(),
            hold: None,
        });
    }

    fn algae_suppression(&self) -> f32 {
        self.plant_algae_suppression()
    }

    /// Point each cleaner at the nearest thing worth eating: dropped food
    /// it likes first, then the nearest algae it can reach (grazers) or
    /// settled debris (scavengers).
    fn assign_invertebrate_targets(&mut self) {
        let floor = self.water_rows().saturating_sub(1) as f32;
        for inv in &mut self.invertebrates {
            if !inv.is_alive() {
                inv.target = None;
                continue;
            }
            let Some(def) = self.registry.species.get(&inv.species_id) else {
                inv.target = None;
                continue;
            };
            let food = self
                .food
                .iter()
                .filter(|f| f.settled_secs.is_some())
                .filter(|f| appetite(def, f.kind, inv.hunger).is_some())
                .map(|f| ((f.x, f.y), (f.x - inv.x).hypot(f.y - inv.y)))
                .filter(|&(_, d)| d <= FOOD_SCENT_RADIUS)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(p, _)| p);
            let climbs = inv.kind == InvertebrateKind::Snail && def.movement.climbs_glass();
            let scales = climbs_structures(def);
            let algae = def
                .diet_profile
                .grazes_tank_algae
                .then(|| {
                    self.algae
                        .iter()
                        // Non-climbers can only reach the bottom rows.
                        .filter(|a| {
                            let up_there = if a.surface.is_structure() {
                                scales
                            } else {
                                climbs
                            };
                            up_there || a.y as f32 >= floor - 1.0
                        })
                        .map(|a| {
                            (
                                (a.x as f32, a.y as f32),
                                (a.x as f32 - inv.x).hypot(a.y as f32 - inv.y),
                            )
                        })
                        .filter(|&(_, d)| d <= 12.0)
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                })
                .flatten();
            let debris = def
                .diet_profile
                .scavenges_detritus
                .then(|| {
                    self.waste
                        .iter()
                        .filter(|w| w.settled_secs.is_some())
                        .map(|w| ((w.x, w.y), (w.x - inv.x).hypot(w.y - inv.y)))
                        .filter(|&(_, d)| d <= 14.0)
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                })
                .flatten();
            let scraps = algae
                .into_iter()
                .chain(debris)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(p, _)| p);
            inv.target = food.or(scraps);
        }
    }

    pub(super) fn hatch_clutches(&mut self, dt: f32) {
        let mut ready: Vec<EggClutch> = Vec::new();
        let mut i = 0;
        while i < self.egg_clutches.len() {
            self.egg_clutches[i].incubate_secs += dt;
            if self.egg_clutches[i].ready() {
                ready.push(self.egg_clutches.swap_remove(i));
            } else {
                i += 1;
            }
        }
        for clutch in ready {
            for _ in 0..clutch.eggs {
                if self.tank_room() == 0
                    || self
                        .spawn_invertebrate(&clutch.species_id, LifeStage::Fry)
                        .is_none()
                {
                    break;
                }
            }
        }
    }

    pub(super) fn stabilise_water(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let mut cleaning = 0.0f32;
        for inv in &self.invertebrates {
            if let Some(def) = self.registry.species.get(&inv.species_id) {
                cleaning += (def.cleaning.algae_per_hour + def.cleaning.waste_per_hour)
                    * inv.life_stage.speed_scale();
            }
        }
        if cleaning > 0.0 {
            self.water_quality = (self.water_quality
                + cleaning * CLEANING_STABILISATION * dt / 3600.0)
                .clamp(0.0, 100.0);
        }
    }

    /// Tank Points earned per simulated second by a healthy, well-kept tank.
    pub fn tank_points_per_second(&self) -> f64 {
        let quality = f64::from((self.water_quality / 100.0).clamp(0.0, 1.0));
        let alive = self.fish.iter().filter(|f| f.is_alive()).count()
            + self.invertebrates.iter().filter(|i| i.is_alive()).count();
        if alive == 0 {
            return TANK_POINTS_PER_SECOND * 0.25 * quality;
        }
        let population_bonus = (alive as f64 * 0.02).min(0.5);
        TANK_POINTS_PER_SECOND * quality * (1.0 + population_bonus)
    }

    /// Keep every invertebrate, algae patch and clutch inside the tank.
    pub(super) fn clamp_invertebrates(&mut self) {
        let width = self.width;
        let water = self.water_rows();
        if width == 0 || water == 0 {
            self.invertebrates.clear();
            self.algae.clear();
            self.egg_clutches.clear();
            return;
        }
        for inv in &mut self.invertebrates {
            inv.clamp_to_tank(width, water);
        }
        let structures = self.structures();
        self.sync_structure_algae(&structures);
        self.reseat_climbers(&structures);
        self.algae
            .retain(|a| u32::from(a.x) < u32::from(width) && u32::from(a.y) < u32::from(water));
        self.egg_clutches
            .retain(|c| u32::from(c.x) < u32::from(width) && u32::from(c.y) < u32::from(water));
    }
}

/// Which glass column a snail on `inv` would lay its clutch on.
pub(super) fn clutch_column(inv: &Invertebrate, width: u16) -> u16 {
    let max_x = width.saturating_sub(1);
    if inv.x <= 0.5 {
        0
    } else if inv.x >= max_x as f32 - 0.5 || inv.facing == Facing::Right {
        max_x
    } else {
        0
    }
}

/// Feed a cleaner from the algae field or the debris on the floor.
fn feed_invertebrate(
    inv: &mut Invertebrate,
    def: &FishSpeciesDef,
    dt: f32,
    algae: &mut Vec<AlgaePatch>,
    food: &mut Vec<FoodParticle>,
    waste: &mut Vec<Waste>,
) {
    if !inv.is_alive() || dt <= 0.0 {
        return;
    }
    // Dropped food it likes comes first.
    if let Some((idx, fit)) = food.iter().enumerate().find_map(|(i, f)| {
        let near = f.settled_secs.is_some() && (f.x - inv.x).hypot(f.y - inv.y) <= SHRIMP_EAT_REACH;
        near.then(|| appetite(def, f.kind, inv.hunger))
            .flatten()
            .map(|fit| (i, fit))
    }) {
        inv.eat(&mut food[idx], fit);
        if food[idx].bites == 0 {
            food.remove(idx);
        }
        return;
    }
    if let Some(fit) = def.diet_profile.grazing_fit()
        && let Some(idx) = algae.iter().position(|a| a.within_reach(inv.x, inv.y))
    {
        let grazed = (GRAZE_PER_SEC * dt).min(algae[idx].growth);
        algae[idx].growth -= grazed;
        inv.hunger = (inv.hunger - meal_value(grazed * ALGAE_NUTRITION, fit)).max(0.0);
        if algae[idx].growth <= 1e-3 {
            algae.remove(idx);
        }
        return;
    }
    if def.diet_profile.scavenges_detritus
        && let Some(idx) = waste.iter().position(|w| {
            w.settled_secs.is_some() && (w.x - inv.x).hypot(w.y - inv.y) <= SHRIMP_EAT_REACH
        })
    {
        waste.remove(idx);
        inv.hunger = (inv.hunger - WASTE_NUTRITION).max(0.0);
    }
}

/// A species' shop price in Tank Points.
pub fn species_price(def: &FishSpeciesDef) -> u32 {
    let rarity = 1.0 / def.spawn_weight.max(0.1);
    let base = match def.class {
        SpeciesClass::Fish => 18.0,
        SpeciesClass::Invertebrate => 10.0,
    };
    let size = 1.0 + def.stats.maturity_hours / 300.0;
    ((base * rarity.sqrt() * size).round() as u32).clamp(5, 500)
}

fn category_rank(category: ShopCategory) -> u8 {
    match category {
        ShopCategory::Fish => 0,
        ShopCategory::Invertebrate => 1,
        ShopCategory::Plant => 2,
        ShopCategory::Hardscape => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::config::SimulationConfig;

    fn world(seed: u64) -> World {
        World::with_seed(80, 24, seed)
    }

    fn fresh_world(config: SimulationConfig) -> World {
        World::with_config_and_registry(80, 24, 5, config, ContentRegistry::builtin())
    }

    #[test]
    fn starter_tank_has_cleaners_in_bounds() {
        let world = world(1);
        assert!(
            world
                .invertebrates
                .iter()
                .any(|i| i.kind == InvertebrateKind::Snail)
        );
        assert!(
            world
                .invertebrates
                .iter()
                .any(|i| i.kind == InvertebrateKind::Shrimp)
        );
        for inv in &world.invertebrates {
            assert!(inv.x >= 0.0 && inv.x < world.width as f32);
            assert!(inv.y >= 0.0 && inv.y < world.water_rows() as f32);
        }
    }

    #[test]
    fn snails_crawl_the_floor_and_glass_over_time() {
        let mut world = world(3);
        world.invertebrates.clear();
        world
            .spawn_invertebrate("mystery_snail", LifeStage::Adult)
            .unwrap();
        let mut saw_floor = false;
        let mut saw_glass = false;
        for _ in 0..20_000 {
            world.step();
            let inv = &world.invertebrates[0];
            match inv.surface {
                Surface::Floor => saw_floor = true,
                Surface::GlassLeft | Surface::GlassRight => saw_glass = true,
            }
            assert!(inv.x >= 0.0 && inv.x <= (world.width - 1) as f32);
            assert!(inv.y >= 0.0 && inv.y <= (world.water_rows() - 1) as f32);
        }
        assert!(saw_floor && saw_glass, "snail never visited both surfaces");
    }

    #[test]
    fn shrimp_scuttle_and_hop_off_the_floor() {
        let mut world = world(4);
        world.invertebrates.clear();
        world
            .spawn_invertebrate("cherry_shrimp", LifeStage::Adult)
            .unwrap();
        let mut hopped = false;
        for _ in 0..20_000 {
            world.step();
            let inv = &world.invertebrates[0];
            assert!(inv.x >= 0.0 && inv.x <= (world.width - 1) as f32);
            assert!(inv.y >= 0.0 && inv.y <= (world.water_rows() - 1) as f32);
            if inv.airborne {
                hopped = true;
            }
        }
        assert!(hopped, "shrimp never hopped");
    }

    #[test]
    fn idle_shrimp_do_not_stick_to_the_side_glass() {
        let mut world = world(4);
        world.invertebrates.clear();
        world
            .spawn_invertebrate("cherry_shrimp", LifeStage::Adult)
            .unwrap();
        let def = world.registry.species.get("cherry_shrimp").unwrap().clone();
        let mut rng = world.rng.clone();
        let inv = &mut world.invertebrates[0];
        let max_x = 79.0;
        inv.x = max_x;
        inv.vx = 1.0;
        let (mut left, mut right) = (false, false);
        for _ in 0..200_000 {
            inv.move_stage(&def, 0.1, 80, 20, 1.0, &mut rng);
            left |= inv.x < max_x * 0.25;
            right |= inv.x > max_x * 0.75;
        }
        assert!(left && right, "shrimp did not roam the whole floor");
    }

    #[test]
    fn shrimp_sharing_a_target_spread_out() {
        let mut world = world(4);
        world.invertebrates.clear();
        for _ in 0..2 {
            world
                .spawn_invertebrate("cherry_shrimp", LifeStage::Adult)
                .unwrap();
        }
        let def = world.registry.species.get("cherry_shrimp").unwrap().clone();
        let mut rng = world.rng.clone();
        for (inv, seed) in world.invertebrates.iter_mut().zip([100, 900]) {
            inv.seed = seed;
            inv.x = 10.0;
            inv.target = Some((79.0, 19.0));
            for _ in 0..2_000 {
                inv.move_stage(&def, 0.1, 80, 20, 1.0, &mut rng);
            }
            assert!((inv.x - 79.0).abs() <= PERSONAL_SPACE + ARRIVE_REACH);
        }
        let gap = (world.invertebrates[0].x - world.invertebrates[1].x).abs();
        assert!(gap > 0.5, "shrimp stacked, gap {gap}");
    }

    #[test]
    fn snails_graze_algae_away() {
        let mut world = world(6);
        world.invertebrates.clear();
        let id = world
            .spawn_invertebrate("mystery_snail", LifeStage::Adult)
            .unwrap();
        let inv = world.invertebrates.iter().find(|i| i.id == id).unwrap();
        let (x, y) = (inv.x.round() as u16, inv.y.round() as u16);
        world.algae.push(AlgaePatch {
            x,
            y,
            surface: AlgaeSurface::Substrate,
            hold: None,
            growth: 1.0,
            seed: 1,
        });
        for _ in 0..500 {
            world.step();
        }
        assert!(
            world.algae.iter().all(|a| a.growth < 1.0),
            "algae was never grazed"
        );
    }

    #[test]
    fn shrimp_eat_settled_wafers_and_waste() {
        let mut world = world(7);
        world.invertebrates.clear();
        let id = world
            .spawn_invertebrate("cherry_shrimp", LifeStage::Adult)
            .unwrap();
        let inv = world.invertebrates.iter().find(|i| i.id == id).unwrap();
        let (x, y) = (inv.x, inv.y);
        let mut wafer = FoodParticle::new(crate::content::FoodKind::Wafers, x, y, &mut world.rng);
        wafer.settled_secs = Some(10.0);
        world.food.push(wafer);
        world.waste.push(Waste {
            x,
            y,
            settled_secs: Some(10.0),
        });
        for _ in 0..400 {
            world.step();
        }
        assert!(world.food.is_empty(), "shrimp never ate the wafer");
        assert!(world.waste.is_empty(), "shrimp never ate the waste");
    }

    #[test]
    fn snail_lays_eggs_that_hatch_into_babies() {
        let config = SimulationConfig {
            breeding_rate: 100.0,
            simulation_speed: 20.0,
            ..Default::default()
        };
        let mut world = fresh_world(config);
        world
            .invertebrates
            .retain(|i| i.species_id != "mystery_snail");
        world.egg_clutches.clear();
        world
            .spawn_invertebrate("mystery_snail", LifeStage::Adult)
            .unwrap();
        for inv in &mut world.invertebrates {
            inv.hunger = 0.0;
        }
        for _ in 0..20_000 {
            world.step();
            if !world.egg_clutches.is_empty() {
                break;
            }
        }
        assert!(!world.egg_clutches.is_empty(), "no clutch was laid");
        let clutch_x = world.egg_clutches[0].x;
        assert!(
            clutch_x == 0 || clutch_x == world.width - 1,
            "clutch should be on the glass"
        );
        assert!(
            world.egg_clutches[0].y <= 1,
            "clutch should be near the waterline"
        );

        let before = world.invertebrates.len();
        for _ in 0..40_000 {
            world.step();
            if world.invertebrates.len() > before {
                break;
            }
        }
        assert!(world.invertebrates.len() > before, "clutch never hatched");
    }

    #[test]
    fn well_fed_shrimp_become_berried_then_release_shrimplets() {
        let config = SimulationConfig {
            breeding_rate: 100.0,
            simulation_speed: 20.0,
            ..Default::default()
        };
        let mut world = fresh_world(config);
        world.invertebrates.clear();
        world
            .spawn_invertebrate("cherry_shrimp", LifeStage::Adult)
            .unwrap();
        for inv in &mut world.invertebrates {
            inv.hunger = 0.0;
        }
        let mut saw_berried = false;
        for _ in 0..20_000 {
            world.step();
            if world.invertebrates.iter().any(|i| i.berried) {
                saw_berried = true;
                break;
            }
        }
        assert!(saw_berried, "shrimp never became berried");

        let before = world.invertebrates.len();
        for _ in 0..40_000 {
            world.step();
            if world.invertebrates.len() > before {
                break;
            }
        }
        assert!(
            world.invertebrates.len() > before,
            "no shrimplets were released"
        );
    }

    #[test]
    fn shop_prices_are_positive_and_buying_deducts_points() {
        let mut world = world(8);
        world.invertebrates.clear();
        world.egg_clutches.clear();
        let items = world.shop_items();
        assert!(!items.is_empty());
        assert!(items.iter().all(|i| i.price >= 5));
        assert!(
            items
                .iter()
                .any(|i| i.category == ShopCategory::Invertebrate)
        );
        assert!(items.iter().any(|i| i.category == ShopCategory::Plant));

        let snail = items
            .iter()
            .find(|i| i.species_id == "mystery_snail")
            .unwrap();
        world.tank_points = 0.0;
        assert!(
            world.buy("mystery_snail").is_err(),
            "buying with no points should fail"
        );

        world.tank_points = f64::from(snail.price) + 1.0;
        let before = world
            .invertebrates
            .iter()
            .filter(|i| i.species_id == "mystery_snail")
            .count();
        world.buy("mystery_snail").unwrap();
        assert_eq!(
            world
                .invertebrates
                .iter()
                .filter(|i| i.species_id == "mystery_snail")
                .count(),
            before + 1
        );
        assert!(world.tank_points <= 1.0 + 1e-9);
    }

    #[test]
    fn shop_respects_population_caps() {
        let mut world = world(12);
        world.invertebrates.clear();
        world.egg_clutches.clear();
        world.fish.retain(|f| f.species_id != "angelfish");
        // Max out angelfish (max_population = 4 in the built-in content).
        let max = world
            .registry
            .species
            .get("angelfish")
            .unwrap()
            .max_population;
        world.tank_points = 10_000.0;
        for _ in 0..max {
            world.buy("angelfish").unwrap();
        }
        assert_eq!(
            world
                .fish
                .iter()
                .filter(|f| f.species_id == "angelfish")
                .count(),
            max as usize
        );
        let before = world.tank_points;
        assert!(world.buy("angelfish").is_err(), "should be at capacity");
        assert_eq!(
            world.tank_points, before,
            "a rejected purchase must not cost points"
        );
    }

    #[test]
    fn tank_points_accrue_in_a_healthy_tank() {
        let mut world = world(9);
        world.water_quality = 100.0;
        let before = world.tank_points;
        for _ in 0..1_000 {
            world.step();
        }
        assert!(world.tank_points > before);
    }

    #[test]
    fn resizing_keeps_invertebrates_and_algae_in_bounds() {
        let mut world = world(11);
        for (w, h) in [(0, 0), (1, 1), (3, 2), (120, 40), (0, 30), (30, 0), (5, 5)] {
            world.resize(w, h);
            let bottom = world.water_rows().saturating_sub(1) as f32;
            for inv in &world.invertebrates {
                assert!(inv.x >= 0.0 && inv.x <= world.width.saturating_sub(1) as f32);
                assert!(inv.y >= 0.0 && inv.y <= bottom);
            }
            for a in &world.algae {
                assert!(a.x < world.width && a.y < world.water_rows());
            }
        }
    }

    #[test]
    fn soak_with_cleaners_stays_sane() {
        let config = SimulationConfig {
            simulation_speed: 10.0,
            breeding_rate: 20.0,
            ..Default::default()
        };
        let mut world = fresh_world(config);
        for _ in 0..10_000 {
            world.step();
            for inv in &world.invertebrates {
                assert!(inv.x.is_finite() && inv.y.is_finite());
                assert!((0.0..=100.0).contains(&inv.hunger));
                assert!((0.0..=100.0).contains(&inv.health));
            }
            for a in &world.algae {
                assert!(a.growth.is_finite() && (0.0..=1.0).contains(&a.growth));
            }
        }
    }

    #[test]
    fn snails_eat_veggie_wafers_but_shrimp_wait_to_be_hungry_for_flakes() {
        let tests_world = world;
        let mut world = tests_world(23);
        world.invertebrates.clear();
        world.algae.clear();
        let id = world
            .spawn_invertebrate("mystery_snail", LifeStage::Adult)
            .unwrap();
        let floor = (world.water_rows() - 1) as f32;
        let snail = world.invertebrates.iter_mut().find(|i| i.id == id).unwrap();
        snail.surface = Surface::Floor;
        snail.y = floor;
        snail.hunger = 50.0;
        let (x, y) = (snail.x, snail.y);
        let mut veggie = FoodParticle::new(crate::content::FoodKind::Veggie, x, y, &mut world.rng);
        veggie.settled_secs = Some(5.0);
        world.food.push(veggie);
        for _ in 0..20 {
            world.step();
        }
        assert!(world.food.is_empty(), "the snail never finished the wafer");
        let snail = world.invertebrates.iter().find(|i| i.id == id).unwrap();
        assert!(snail.hunger < 40.0, "snail hunger {}", snail.hunger);

        // A well-fed shrimp leaves a flake it only tolerates.
        let mut world = tests_world(24);
        world.invertebrates.clear();
        world.fish.clear();
        let id = world
            .spawn_invertebrate("cherry_shrimp", LifeStage::Adult)
            .unwrap();
        let shrimp = world.invertebrates.iter_mut().find(|i| i.id == id).unwrap();
        shrimp.hunger = 10.0;
        let (x, y) = (shrimp.x, shrimp.y);
        let mut flake = FoodParticle::new(crate::content::FoodKind::Flakes, x, y, &mut world.rng);
        flake.settled_secs = Some(5.0);
        world.food.push(flake);
        for _ in 0..20 {
            world.step();
        }
        assert_eq!(world.food.len(), 1, "a sated shrimp ate a flake");
    }

    #[test]
    fn invertebrate_traits_come_from_data_not_ids() {
        // A crawling, non-climbing, livebearing scavenger with no algae diet.
        let config = SimulationConfig {
            breeding_rate: 100.0,
            simulation_speed: 20.0,
            ..Default::default()
        };
        let mut world = fresh_world(config);
        world.invertebrates.clear();
        world.egg_clutches.clear();
        let mut def = world.registry.species.get("mystery_snail").unwrap().clone();
        def.id = "rabbit_snail".into();
        def.movement.preferred_zones = vec![crate::content::SwimZone::Bottom];
        def.diet_profile.grazes_tank_algae = false;
        def.diet_profile.scavenges_detritus = true;
        def.diet_profile.staple_foods = vec![crate::content::DietFood::SinkingWafers];
        def.breeding.reproduction_mode = ReproductionMode::Livebearer;
        def.breeding.brood_size = [1, 2];
        assert!(crate::content::Validate::problems(&def).is_empty());
        world.registry.species.insert_for_test(def);
        world
            .spawn_invertebrate("rabbit_snail", LifeStage::Adult)
            .unwrap();
        world.invertebrates[0].hunger = 0.0;
        let mut on_glass = false;
        let before = world.invertebrates.len();
        for _ in 0..20_000 {
            world.step();
            on_glass |= world
                .invertebrates
                .iter()
                .any(|i| i.surface != Surface::Floor);
            if world.invertebrates.len() > before {
                break;
            }
        }
        assert!(!on_glass, "a snail without `glass_wall` stays on the floor");
        assert!(world.egg_clutches.is_empty(), "livebearers lay no clutch");
        assert!(world.invertebrates.len() > before, "no young were born");
        assert_eq!(
            world.invertebrates[0].kind,
            InvertebrateKind::Snail,
            "a non-hopping invertebrate crawls"
        );
    }

    #[test]
    fn climbing_snail_tracks_wall_and_heading() {
        use crate::sim::surface::{Contact, Heading, WallSide};

        let reg = ContentRegistry::builtin();
        let def = reg.species.get("nerite_snail").unwrap();
        let mut rng = <SmallRng as rand::SeedableRng>::seed_from_u64(9);
        let (width, rows) = (20u16, 10u16);
        let mut snail = Invertebrate::spawn(1, def, LifeStage::Adult, width, rows, 10, &mut rng);

        // Crawling left along the floor until it reaches the left glass.
        snail.surface = Surface::Floor;
        snail.x = 1.0;
        snail.y = 9.0;
        snail.vx = -0.2;
        snail.target = None;
        assert_eq!(snail.contact(), Contact::Floor);
        for _ in 0..200 {
            snail.crawl_snail(0.5, 0.5, 19.0, 9.0, true);
            if snail.surface != Surface::Floor {
                break;
            }
        }
        assert_eq!(snail.surface, Surface::GlassLeft);
        assert_eq!(
            snail.contact(),
            Contact::Wall {
                side: WallSide::Left,
                heading: Heading::Up
            }
        );

        // Climbing up: it is moving toward the waterline.
        snail.crawl_snail(0.5, 0.5, 19.0, 9.0, true);
        assert!(snail.vy < 0.0);
        assert_eq!(snail.x, 0.0);

        // At the waterline it turns and heads back down.
        for _ in 0..200 {
            snail.crawl_snail(0.5, 0.5, 19.0, 9.0, true);
            if snail.y <= 0.0 {
                break;
            }
        }
        snail.crawl_snail(0.5, 0.5, 19.0, 9.0, true);
        assert!(snail.vy > 0.0);
        assert_eq!(
            snail.contact().wall(),
            Some((WallSide::Left, Heading::Down))
        );

        // The right glass, and a snail that has left the glass for the floor.
        snail.surface = Surface::GlassRight;
        snail.glass_dir = -1.0;
        assert_eq!(snail.contact().wall(), Some((WallSide::Right, Heading::Up)));
        for _ in 0..200 {
            snail.glass_dir = 1.0;
            snail.crawl_snail(0.5, 0.5, 19.0, 9.0, true);
            if snail.surface == Surface::Floor {
                break;
            }
        }
        assert_eq!(snail.contact(), Contact::Floor);
    }

    #[test]
    fn hopping_shrimp_is_not_on_a_surface() {
        use crate::sim::surface::Contact;

        let reg = ContentRegistry::builtin();
        let def = reg.species.get("cherry_shrimp").unwrap();
        let mut rng = <SmallRng as rand::SeedableRng>::seed_from_u64(2);
        let mut shrimp = Invertebrate::spawn(1, def, LifeStage::Adult, 20, 10, 10, &mut rng);
        shrimp.airborne = true;
        assert_eq!(shrimp.contact(), Contact::Free);
        shrimp.airborne = false;
        assert_eq!(shrimp.contact(), Contact::Floor);
    }
}
