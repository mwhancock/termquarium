//! Tank care: feeding, waste, water chemistry, medicine and removing the dead.
//!
//! Particles (food flakes, waste, bubbles) live in water coordinates: `x` in
//! `0..width`, `y` in `0..water_rows` with row `water_rows - 1` resting on the
//! substrate. Settled food and waste foul the water each tick; a partial water
//! change (`w`) restores quality and siphons some of it away.

use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::content::Food;
use crate::sim::World;
use crate::sim::entities::{Facing, valid_bounds};

/// Fish start looking for food above this hunger (0–100).
pub const FORAGE_HUNGER: f32 = 30.0;
/// How far, in cells, a hungry fish can spot food.
pub const FORAGE_RADIUS: f32 = 16.0;
/// A fish eats a flake once its anchor is this close to it.
const EAT_REACH: f32 = 1.2;
/// Hunger removed by one flake.
pub const FLAKE_NUTRITION: f32 = 12.0;

/// Flakes dropped per `f` press.
const FLAKES_PER_FEED: std::ops::RangeInclusive<usize> = 3..=5;
/// Most flakes allowed in the tank at once, so mashing `f` stays bounded.
pub const MAX_FOOD: usize = 60;
/// Sinking speed of a flake, in cells per second.
const FLAKE_SINK_SPEED: f32 = 0.35;
/// Peak horizontal drift of a sinking flake, in cells per second.
const FLAKE_DRIFT: f32 = 0.5;
/// Seconds a settled flake lies on the substrate before it starts to rot.
pub const FOOD_ROT_DELAY_SECS: f32 = 90.0;
/// Seconds a settled flake lasts before it has fully decomposed.
pub(super) const FOOD_DECOMPOSE_SECS: f32 = 1200.0;
/// Water quality lost per hour per rotting flake.
const FOOD_ROT_LOAD_PER_HOUR: f32 = 2.0;

/// Waste particles produced per species `waste_per_hour` point.
pub(super) const WASTE_PARTICLES_PER_POINT: f32 = 6.0;
/// Sinking speed of waste, in cells per second.
const WASTE_SINK_SPEED: f32 = 0.25;
/// Water quality lost per hour per settled waste particle.
const WASTE_LOAD_PER_HOUR: f32 = 1.5;
/// Seconds settled waste lasts before bacteria break it down.
pub(super) const WASTE_DECOMPOSE_SECS: f32 = 1800.0;
/// Most waste particles kept; the oldest are dropped beyond this.
pub const MAX_WASTE: usize = 200;

/// Water quality lost per hour per uncollected corpse.
const CORPSE_LOAD_PER_HOUR: f32 = 5.0;

/// Water quality restored by one partial water change.
pub const WATER_CHANGE_AMOUNT: f32 = 25.0;
/// Chance that a water change siphons away each settled particle.
const SIPHON_CHANCE: f64 = 0.25;
/// Bubbles released by a water change.
const WATER_CHANGE_BUBBLES: usize = 14;
/// How long the surface ripples after a water change, in seconds.
const RIPPLE_SECS: f32 = 2.0;
/// Bubble rise speed, in cells per second.
const BUBBLE_RISE_SPEED: f32 = 3.0;

/// Seconds between doses of medicine.
pub const MEDICINE_COOLDOWN_SECS: u64 = 120;
/// How long a HUD notice stays up, in seconds.
const NOTICE_SECS: u64 = 4;

/// A food flake, sinking or settled on the substrate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoodFlake {
    pub x: f32,
    pub y: f32,
    /// `.` or `*`.
    pub glyph: char,
    pub(crate) drift_phase: f32,
    /// Seconds since it came to rest, or `None` while still sinking.
    pub settled_secs: Option<f32>,
}

impl FoodFlake {
    pub fn is_rotting(&self) -> bool {
        self.settled_secs.is_some_and(|s| s >= FOOD_ROT_DELAY_SECS)
    }
}

/// A particle of fish waste.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Waste {
    pub x: f32,
    pub y: f32,
    /// Seconds since it came to rest, or `None` while still sinking.
    pub settled_secs: Option<f32>,
}

/// A purely visual bubble rising after a water change.
#[derive(Debug, Clone, PartialEq)]
pub struct Bubble {
    pub x: f32,
    pub y: f32,
    pub glyph: char,
    phase: f32,
}

impl Bubble {
    pub fn new(x: f32, y: f32, glyph: char, phase: f32) -> Self {
        Self { x, y, glyph, phase }
    }
}

/// A short message shown in the HUD.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub text: String,
    /// Tick after which the notice disappears.
    pub until_tick: u64,
}

impl World {
    /// Drop 3–5 flakes near the surface. Returns how many were added.
    pub fn feed(&mut self) -> usize {
        if self.width == 0 || self.water_rows() == 0 {
            return 0;
        }
        let room = MAX_FOOD.saturating_sub(self.food.len());
        let count = self.rng.random_range(FLAKES_PER_FEED).min(room);
        if count == 0 {
            self.notify("Plenty of food in the tank already");
            return 0;
        }
        let max_x = (self.width - 1) as f32;
        let surface_rows = (self.water_rows() as f32 * 0.15).min(1.0);
        for _ in 0..count {
            let x = self.rng.random_range(0.0..=max_x);
            let y = self.rng.random_range(0.0..=surface_rows);
            let glyph = if self.rng.random_bool(0.5) { '.' } else { '*' };
            let drift_phase = self.rng.random_range(0.0..std::f32::consts::TAU);
            self.food.push(FoodFlake {
                x,
                y,
                glyph,
                drift_phase,
                settled_secs: None,
            });
        }
        self.notify(format!("Dropped {count} flakes"));
        count
    }

    /// Partial water change: restore quality, dilute ammonia/nitrate, gently
    /// buffer pH back toward neutral, siphon some debris, and bubble.
    pub fn water_change(&mut self) {
        let before = self.water_quality;
        self.water_quality = (self.water_quality + WATER_CHANGE_AMOUNT).clamp(0.0, 100.0);
        self.ammonia = (self.ammonia * 0.70).clamp(0.0, 8.0);
        self.nitrate = (self.nitrate * 0.75).clamp(0.0, 80.0);
        self.ph = (self.ph + (crate::sim::hardscape::PH_NEUTRAL - self.ph) * 0.25)
            .clamp(crate::sim::hardscape::PH_MIN, crate::sim::hardscape::PH_MAX);

        let rng = &mut self.rng;
        self.waste
            .retain(|w| w.settled_secs.is_none() || !rng.random_bool(SIPHON_CHANCE));
        self.food
            .retain(|f| !f.is_rotting() || !rng.random_bool(SIPHON_CHANCE));

        if self.width > 0 && self.water_rows() > 0 {
            let max_x = (self.width - 1) as f32;
            let bottom = (self.water_rows() - 1) as f32;
            for _ in 0..WATER_CHANGE_BUBBLES {
                let x = self.rng.random_range(0.0..=max_x);
                let y = self.rng.random_range(bottom * 0.5..=bottom);
                let glyph = if self.rng.random_bool(0.6) { 'o' } else { '°' };
                let phase = self.rng.random_range(0.0..std::f32::consts::TAU);
                self.bubbles.push(Bubble { x, y, glyph, phase });
            }
            self.ripple_secs = RIPPLE_SECS;
        }
        let after = self.water_quality;
        self.notify(format!("Water change: quality {before:.0}% → {after:.0}%"));
    }

    /// Dose the tank with medicine, treating every sick fish.
    ///
    /// Returns whether any fish was treated. Nothing is used up (and the
    /// cooldown doesn't start) if no fish is sick.
    pub fn medicate(&mut self) -> bool {
        if self.medicine_cooldown_ticks > 0 {
            let secs = self
                .medicine_cooldown_ticks
                .div_ceil(self.tick_rate.max(1) as u64);
            self.notify(format!("Medicine ready in {secs}s"));
            return false;
        }
        let treated = self
            .fish
            .iter_mut()
            .map(|f| f.medicate())
            .filter(|&treated| treated)
            .count();
        if treated == 0 {
            self.notify("No sick fish to treat");
            return false;
        }
        self.medicine_cooldown_ticks = MEDICINE_COOLDOWN_SECS * self.tick_rate.max(1) as u64;
        self.notify(format!("Medicine given to {treated} sick fish"));
        true
    }

    /// Net out every dead fish. Returns how many were removed.
    pub fn net_dead(&mut self) -> usize {
        let before = self.fish.len();
        self.fish.retain(|f| f.is_alive());
        let netted = before - self.fish.len();
        if netted == 0 {
            self.notify("Nothing to net out");
        } else {
            self.notify(format!("Netted out {netted} dead fish"));
        }
        netted
    }

    pub fn medicine_ready(&self) -> bool {
        self.medicine_cooldown_ticks == 0
    }

    /// The current HUD notice, if it hasn't expired.
    pub fn notice(&self) -> Option<&str> {
        self.notice
            .as_ref()
            .filter(|n| self.tick <= n.until_tick)
            .map(|n| n.text.as_str())
    }

    /// Show `text` in the HUD for a few seconds.
    pub fn notify(&mut self, text: impl Into<String>) {
        let until_tick = self
            .tick
            .saturating_add(NOTICE_SECS * self.tick_rate.max(1) as u64);
        self.notice = Some(Notice {
            text: text.into(),
            until_tick,
        });
    }

    /// Point each hungry fish at the nearest flake it can see.
    pub(super) fn assign_forage_targets(&mut self) {
        for fish in &mut self.fish {
            fish.forage_target = None;
            if !fish.is_alive() || fish.hunger <= FORAGE_HUNGER {
                continue;
            }
            let eats_flakes = self
                .registry
                .species
                .get(&fish.species_id)
                .is_some_and(|s| s.diet.contains(&Food::Flakes));
            if !eats_flakes {
                continue;
            }
            fish.forage_target = self
                .food
                .iter()
                .map(|f| (f, (f.x - fish.x).hypot(f.y - fish.y)))
                .filter(|&(_, d)| d <= FORAGE_RADIUS)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(f, _)| (f.x, f.y));
        }
    }

    /// Let foraging fish eat any flake within reach.
    pub(super) fn eat_food(&mut self) {
        let water_rows = self.water_rows();
        for fish in &mut self.fish {
            if !fish.is_alive() || fish.forage_target.is_none() {
                continue;
            }
            let species = self.registry.species.get(&fish.species_id);
            let (min_x, max_x, min_y, max_y) =
                valid_bounds(self.width, water_rows, species, fish.life_stage);
            // The closest point the fish's anchor can reach to each flake.
            let eaten = self.food.iter().position(|f| {
                let cx = f.x.clamp(min_x, max_x);
                let cy = f.y.clamp(min_y, max_y);
                (fish.x - cx).hypot(fish.y - cy) <= EAT_REACH
            });
            if let Some(i) = eaten {
                self.food.swap_remove(i);
                fish.hunger = (fish.hunger - FLAKE_NUTRITION).max(0.0);
                fish.starving_secs = 0.0;
                fish.forage_target = None;
            }
        }
    }

    /// Advance particles, fish waste and water chemistry by `dt` sim seconds,
    /// and visual effects by `real_dt` seconds.
    pub(super) fn step_care(&mut self, dt: f32, real_dt: f32) {
        self.medicine_cooldown_ticks = self.medicine_cooldown_ticks.saturating_sub(1);
        if self.width == 0 || self.water_rows() == 0 {
            self.bubbles.clear();
            self.ripple_secs = 0.0;
            return;
        }
        let max_x = (self.width - 1) as f32;
        let bottom = (self.water_rows() - 1) as f32;

        self.spawn_waste(dt);

        for flake in &mut self.food {
            match &mut flake.settled_secs {
                Some(secs) => *secs += dt,
                None => {
                    flake.drift_phase = (flake.drift_phase + dt * 1.7) % std::f32::consts::TAU;
                    flake.x =
                        (flake.x + flake.drift_phase.sin() * FLAKE_DRIFT * dt).clamp(0.0, max_x);
                    flake.y += FLAKE_SINK_SPEED * dt;
                    if flake.y >= bottom {
                        flake.y = bottom;
                        flake.settled_secs = Some(0.0);
                    }
                }
            }
        }
        self.food
            .retain(|f| f.settled_secs.is_none_or(|s| s < FOOD_DECOMPOSE_SECS));

        for waste in &mut self.waste {
            match &mut waste.settled_secs {
                Some(secs) => *secs += dt,
                None => {
                    waste.y += WASTE_SINK_SPEED * dt;
                    if waste.y >= bottom {
                        waste.y = bottom;
                        waste.settled_secs = Some(0.0);
                    }
                }
            }
        }
        self.waste
            .retain(|w| w.settled_secs.is_none_or(|s| s < WASTE_DECOMPOSE_SECS));

        // Water chemistry: everything rotting on the bottom fouls the water
        // and releases ammonia; biofilter bacteria convert ammonia into nitrate.
        let load_per_hour = self.debris_load_per_hour();
        let hours = dt / 3600.0;
        let loss = load_per_hour * self.config.waste_growth * hours;
        if loss.is_finite() {
            self.water_quality = (self.water_quality - loss).clamp(0.0, 100.0);
        }
        if hours.is_finite() && hours > 0.0 {
            let ammonia_in = load_per_hour * 0.04 * self.config.waste_growth * hours;
            // Beneficial biofilter nitrifies ammonia -> nitrate.
            let nitrified = (self.ammonia * 0.35 * hours).min(self.ammonia);
            self.ammonia = (self.ammonia + ammonia_in - nitrified).clamp(0.0, 8.0);
            let nitrate_in = nitrified * 6.0 + load_per_hour * 0.12 * self.config.waste_growth * hours;
            self.nitrate = (self.nitrate + nitrate_in).clamp(0.0, 80.0);
        }

        // Visual effects run in real time so they still play while paused.
        for bubble in &mut self.bubbles {
            bubble.phase += real_dt * 6.0;
            bubble.y -= BUBBLE_RISE_SPEED * real_dt;
            bubble.x = (bubble.x + bubble.phase.sin() * 0.6 * real_dt).clamp(0.0, max_x);
        }
        self.bubbles.retain(|b| b.y >= 0.0);
        self.ripple_secs = (self.ripple_secs - real_dt).max(0.0);
    }

    /// Water quality lost per hour (before `waste_growth`) from rotting food,
    /// settled waste and uncollected corpses.
    pub fn debris_load_per_hour(&self) -> f32 {
        let rotting_food = self.food.iter().filter(|f| f.is_rotting()).count() as f32;
        let settled_waste = self
            .waste
            .iter()
            .filter(|w| w.settled_secs.is_some())
            .count() as f32;
        let corpses = self.fish.iter().filter(|f| !f.is_alive()).count() as f32;
        rotting_food * FOOD_ROT_LOAD_PER_HOUR
            + settled_waste * WASTE_LOAD_PER_HOUR
            + corpses * CORPSE_LOAD_PER_HOUR
    }

    /// Count down each living fish's waste timer and drop a particle when it expires.
    fn spawn_waste(&mut self, dt: f32) {
        let max_x = (self.width - 1) as f32;
        let bottom = (self.water_rows() - 1) as f32;
        for fish in &mut self.fish {
            if !fish.is_alive() {
                continue;
            }
            let Some(species) = self.registry.species.get(&fish.species_id) else {
                continue;
            };
            let per_hour = species.stats.waste_per_hour * WASTE_PARTICLES_PER_POINT;
            if per_hour <= 0.0 || !per_hour.is_finite() {
                continue;
            }
            fish.waste_timer -= dt;
            if fish.waste_timer > 0.0 {
                continue;
            }
            let mean_interval = 3600.0 / per_hour;
            fish.waste_timer = mean_interval * self.rng.random_range(0.5..=1.5);
            // Drop it just behind the fish.
            let behind = match fish.facing {
                Facing::Right => -1.5,
                Facing::Left => 1.5,
            };
            let x = (fish.x + behind).clamp(0.0, max_x);
            let y = (fish.y + 0.5).clamp(0.0, bottom);
            self.waste.push(Waste {
                x,
                y,
                settled_secs: None,
            });
        }
        if self.waste.len() > MAX_WASTE {
            let excess = self.waste.len() - MAX_WASTE;
            self.waste.drain(..excess);
        }
    }

    /// Clamp every particle into the current tank.
    pub(super) fn clamp_particles(&mut self) {
        let (max_x, bottom) = if self.width == 0 || self.water_rows() == 0 {
            (0.0, 0.0)
        } else {
            ((self.width - 1) as f32, (self.water_rows() - 1) as f32)
        };
        for f in &mut self.food {
            f.x = f.x.clamp(0.0, max_x);
            f.y = f.y.clamp(0.0, bottom);
            // Settled particles stay on the floor, wherever a resize moved it.
            if f.settled_secs.is_some() && f.y < bottom {
                f.y = bottom;
            }
        }
        for w in &mut self.waste {
            w.x = w.x.clamp(0.0, max_x);
            w.y = w.y.clamp(0.0, bottom);
            if w.settled_secs.is_some() && w.y < bottom {
                w.y = bottom;
            }
        }
        for b in &mut self.bubbles {
            b.x = b.x.clamp(0.0, max_x);
            b.y = b.y.clamp(0.0, bottom);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::config::SimulationConfig;
    use crate::sim::entities::{DeathCause, MEDICINE_CURE_SECS, STARVATION_GRACE_SECS, Sickness};

    fn world(seed: u64) -> World {
        World::with_seed(80, 24, seed)
    }

    fn satiate(world: &mut World) {
        for fish in &mut world.fish {
            fish.hunger = 0.0;
        }
    }

    #[test]
    fn feeding_drops_flakes_that_sink_and_settle() {
        let mut world = world(1);
        // Cleaners would eat the flakes; this test is about the flakes themselves.
        world.invertebrates.clear();
        satiate(&mut world);
        let added = world.feed();
        assert!((3..=5).contains(&added), "dropped {added}");
        assert_eq!(world.food.len(), added);
        assert!(
            world
                .food
                .iter()
                .all(|f| f.y <= 1.0 && matches!(f.glyph, '.' | '*'))
        );

        let bottom = (world.water_rows() - 1) as f32;
        for _ in 0..2_000 {
            world.step();
        }
        assert_eq!(
            world.food.len(),
            added,
            "nobody was hungry, so nothing should be eaten"
        );
        assert!(
            world
                .food
                .iter()
                .all(|f| f.y == bottom && f.settled_secs.is_some())
        );
        assert!(world.food.iter().all(FoodFlake::is_rotting));
    }

    #[test]
    fn feeding_is_capped() {
        let mut world = world(2);
        for _ in 0..100 {
            world.feed();
        }
        assert_eq!(world.food.len(), MAX_FOOD);
    }

    #[test]
    fn hungry_fish_forage_and_eat() {
        let mut world = world(3);
        satiate(&mut world);
        let idx = world
            .fish
            .iter()
            .position(|f| f.species_id == "angelfish")
            .unwrap();
        world.fish[idx].hunger = 80.0;
        world.feed();
        // Put one flake a short swim away from the hungry fish.
        let (fx, fy) = (world.fish[idx].x, world.fish[idx].y);
        world.food[0].x = (fx + 8.0).min((world.width - 1) as f32);
        world.food[0].y = fy;

        world.assign_forage_targets();
        assert!(world.fish[idx].forage_target.is_some());
        assert!(
            world
                .fish
                .iter()
                .enumerate()
                .all(|(i, f)| i == idx || f.forage_target.is_none())
        );

        let flakes = world.food.len();
        for _ in 0..600 {
            world.step();
            if world.food.len() < flakes {
                break;
            }
        }
        assert!(
            world.food.len() < flakes,
            "the hungry fish never reached the food"
        );
        assert!(world.fish[idx].hunger < 80.0 - FLAKE_NUTRITION + 1.0);
    }

    #[test]
    fn rotting_food_and_waste_foul_the_water() {
        let mut clean = world(4);
        let mut dirty = world(4);
        // This test measures the load from waste, not the cleaners that eat it.
        clean.invertebrates.clear();
        dirty.invertebrates.clear();
        let bottom = (dirty.water_rows() - 1) as f32;
        for i in 0..40 {
            dirty.waste.push(Waste {
                x: i as f32,
                y: bottom,
                settled_secs: Some(0.0),
            });
        }
        for _ in 0..1_000 {
            clean.step();
            dirty.step();
        }
        assert!(dirty.water_quality < clean.water_quality - 1.0);

        // With waste_growth at zero the debris does no harm.
        let config = SimulationConfig {
            waste_growth: 0.0,
            ..Default::default()
        };
        let mut inert =
            World::with_config_and_registry(80, 24, 4, config, ContentRegistry::builtin());
        inert.invertebrates.clear();
        inert.waste = dirty.waste.clone();
        for _ in 0..1_000 {
            inert.step();
        }
        assert!((inert.water_quality - clean.water_quality).abs() < 0.01);
    }

    #[test]
    fn fish_produce_waste_that_sinks() {
        let mut world = world(5);
        // Cleaners would eat the waste before it settles.
        world.invertebrates.clear();
        for fish in &mut world.fish {
            fish.waste_timer = 0.0;
        }
        world.step();
        assert_eq!(world.waste.len(), world.fish.len());
        for _ in 0..2_000 {
            world.step();
        }
        assert!(world.waste.iter().any(|w| w.settled_secs.is_some()));
    }

    #[test]
    fn water_change_restores_quality_with_effects() {
        let mut world = world(6);
        world.water_quality = 30.0;
        world.water_change();
        assert_eq!(world.water_quality, 30.0 + WATER_CHANGE_AMOUNT);
        assert!(!world.bubbles.is_empty());
        assert!(world.ripple_secs > 0.0);
        world.water_change();
        world.water_change();
        assert_eq!(world.water_quality, 100.0);

        for _ in 0..200 {
            world.step();
        }
        assert!(
            world.bubbles.is_empty(),
            "bubbles should rise out of the tank"
        );
        assert_eq!(world.ripple_secs, 0.0);
    }

    #[test]
    fn poor_water_makes_fish_sick_and_medicine_cures_them() {
        let config = SimulationConfig {
            sickness_chance: 100.0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(80, 24, 7, config, ContentRegistry::builtin());
        assert!(!world.medicate(), "nobody is sick yet");
        assert!(
            world.medicine_ready(),
            "an unneeded dose shouldn't start the cooldown"
        );

        world.water_quality = 10.0;
        for _ in 0..600 {
            world.step();
            world.water_quality = 10.0;
        }
        let sick = world.fish.iter().filter(|f| f.is_sick()).count();
        assert!(sick > 0, "no fish fell sick in foul water");

        world.water_quality = 100.0;
        assert!(world.medicate());
        assert!(!world.medicine_ready());
        assert!(!world.medicate(), "second dose should be on cooldown");
        assert!(world.notice().unwrap().contains("ready in"));

        for _ in 0..(MEDICINE_CURE_SECS as u32 + 5) * world.tick_rate {
            world.step();
        }
        assert_eq!(world.fish.iter().filter(|f| f.is_sick()).count(), 0);
        for _ in 0..MEDICINE_COOLDOWN_SECS * world.tick_rate as u64 {
            world.step();
        }
        assert!(world.medicine_ready());
    }

    #[test]
    fn long_starvation_risks_sickness() {
        let config = SimulationConfig {
            sickness_chance: 100.0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(80, 24, 8, config, ContentRegistry::builtin());
        for fish in &mut world.fish {
            fish.hunger = 100.0;
        }
        for _ in 0..(STARVATION_GRACE_SECS as u32 + 60) * world.tick_rate {
            world.step();
        }
        assert!(world.fish.iter().any(|f| f.is_sick()));
    }

    #[test]
    fn dead_fish_float_up_foul_water_and_can_be_netted() {
        let mut world = world(9);
        let count = world.fish.len();
        world.fish[0].health = 0.0;
        world.fish[0].sickness = Some(Sickness {
            severity: 1.0,
            treated: false,
        });
        world.fish[2].health = 0.0;
        // Old age kills regardless of health.
        world.fish[1].age_ticks = u64::MAX / 2;
        world.step();
        assert_eq!(world.fish[0].death, Some(DeathCause::Illness));
        assert_eq!(world.fish[1].death, Some(DeathCause::OldAge));
        assert!(
            world.fish[2].death.is_some(),
            "zero health must kill even without sickness"
        );
        assert!(world.notice().unwrap().contains("died"));
        assert!(world.debris_load_per_hour() >= 3.0 * CORPSE_LOAD_PER_HOUR);

        let start_y = world.fish[0].y;
        world.feed();
        for _ in 0..600 {
            world.step();
        }
        assert!(
            world.fish[0].y < start_y || start_y < 1.0,
            "corpse should float up"
        );
        assert!(world.fish[..3].iter().all(|f| f.forage_target.is_none()));

        assert_eq!(world.net_dead(), 3);
        assert_eq!(world.fish.len(), count - 3);
        assert!(world.fish.iter().all(|f| f.is_alive()));
        assert_eq!(world.net_dead(), 0);
    }

    fn assert_sane(world: &World, tick: u64) {
        let finite = |v: f32, what: &str| assert!(v.is_finite(), "{what} = {v} at tick {tick}");
        finite(world.water_quality, "water_quality");
        finite(world.temperature, "temperature");
        finite(world.ripple_secs, "ripple_secs");
        assert!((0.0..=100.0).contains(&world.water_quality));
        let (max_x, bottom) = if world.width == 0 || world.water_rows() == 0 {
            (0.0, 0.0)
        } else {
            ((world.width - 1) as f32, (world.water_rows() - 1) as f32)
        };
        for f in &world.fish {
            for (v, what) in [
                (f.x, "x"),
                (f.y, "y"),
                (f.vx, "vx"),
                (f.vy, "vy"),
                (f.hunger, "hunger"),
                (f.health, "health"),
            ] {
                finite(v, what);
            }
            assert!((0.0..=100.0).contains(&f.hunger) && (0.0..=100.0).contains(&f.health));
            assert!(
                f.x >= 0.0 && f.x <= max_x && f.y >= 0.0 && f.y <= bottom,
                "fish out of bounds at tick {tick}"
            );
            if let Some(s) = f.sickness {
                finite(s.severity, "severity");
                assert!(s.severity > 0.0 && s.severity <= 1.0);
            }
        }
        for inv in &world.invertebrates {
            for (v, what) in [
                (inv.x, "inv x"),
                (inv.y, "inv y"),
                (inv.hunger, "inv hunger"),
                (inv.health, "inv health"),
            ] {
                finite(v, what);
            }
            assert!((0.0..=100.0).contains(&inv.hunger) && (0.0..=100.0).contains(&inv.health));
            assert!(
                inv.x >= 0.0 && inv.x <= max_x && inv.y >= 0.0 && inv.y <= bottom,
                "invertebrate out of bounds at tick {tick}"
            );
        }
        for patch in &world.algae {
            finite(patch.growth, "algae growth");
            assert!((0.0..=1.0).contains(&patch.growth));
            assert!(
                u32::from(patch.x) < u32::from(world.width)
                    && u32::from(patch.y) < u32::from(world.water_rows())
            );
        }
        for clutch in &world.egg_clutches {
            finite(clutch.incubate_secs, "clutch timer");
            assert!(u32::from(clutch.x) < u32::from(world.width));
        }
        let particles = world
            .food
            .iter()
            .map(|p| (p.x, p.y))
            .chain(world.waste.iter().map(|p| (p.x, p.y)))
            .chain(world.bubbles.iter().map(|p| (p.x, p.y)));
        for (x, y) in particles {
            finite(x, "particle x");
            finite(y, "particle y");
            assert!(
                x >= 0.0 && x <= max_x && y <= bottom,
                "particle ({x}, {y}) out of bounds at tick {tick}"
            );
        }
        assert!(world.food.len() <= MAX_FOOD && world.waste.len() <= MAX_WASTE);
    }

    /// Drive a world through many ticks of play: feeding, water changes,
    /// medicine, netting and resizes, checking for NaNs and panics throughout.
    fn soak(mut world: World, ticks: u64) -> World {
        let sizes = [
            (80, 24),
            (120, 40),
            (20, 6),
            (1, 1),
            (0, 0),
            (3, 3),
            (60, 18),
        ];
        for tick in 0..ticks {
            match tick % 1_000 {
                0 => {
                    world.feed();
                }
                250 => world.water_change(),
                500 => {
                    world.medicate();
                }
                750 if tick % 3_000 == 750 => {
                    world.net_dead();
                }
                _ => {}
            }
            if tick % 7_919 == 0 {
                let (w, h) = sizes[(tick / 7_919) as usize % sizes.len()];
                world.resize(w, h);
            }
            world.step();
            assert_sane(&world, tick);
        }
        world
    }

    #[test]
    fn headless_soak_with_default_config() {
        let world = soak(World::with_seed(80, 24, 42), 50_000);
        assert_eq!(world.tick, 50_000);
    }

    #[test]
    fn headless_soak_with_harsh_config() {
        // Everything cranked up so sickness, starvation and death all happen.
        let config = SimulationConfig {
            simulation_speed: 20.0,
            hunger_decay: 100.0,
            waste_growth: 100.0,
            sickness_chance: 100.0,
            ..Default::default()
        };
        let world = World::with_config_and_registry(80, 24, 43, config, ContentRegistry::builtin());
        let world = soak(world, 20_000);
        assert_eq!(world.tick, 20_000);
    }

    #[test]
    fn harsh_conditions_eventually_kill_and_net_everything() {
        let config = SimulationConfig {
            simulation_speed: 50.0,
            hunger_decay: 100.0,
            waste_growth: 100.0,
            sickness_chance: 100.0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(80, 24, 44, config, ContentRegistry::builtin());
        for tick in 0..20_000 {
            world.step();
            assert_sane(&world, tick);
            if world.fish.iter().all(|f| !f.is_alive()) {
                break;
            }
        }
        assert!(
            world.fish.iter().all(|f| !f.is_alive()),
            "starving fish in foul water should all die"
        );
        assert!(world.net_dead() > 0);
        assert!(world.fish.is_empty());
    }
}
