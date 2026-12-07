//! Core simulation state.
//!
//! The [`World`] advances on a fixed timestep (see [`DEFAULT_TICK_RATE`]) that is
//! independent of the render loop. It knows nothing about the terminal: the UI
//! tells it the size of the tank interior via [`World::resize`], and every entity
//! position is clamped to that size so a shrinking terminal can never put an
//! entity out of bounds.

pub mod behavior;
pub mod breeding;
pub mod builder;
pub mod care;
pub mod chemistry;
pub mod config;
pub mod daylight;
pub mod entities;
pub mod events;
pub mod flora;
pub mod hardscape;
pub mod inspect;
pub mod invertebrates;
pub mod nesting;
pub mod nutrition;
pub mod predation;
pub mod storage;
pub mod structures;
pub mod surface;
pub mod terrain;

use std::time::Duration;

use rand::SeedableRng;
use rand::rngs::SmallRng;

use crate::content::{ContentRegistry, FoodKind};
use crate::sim::breeding::Heart;
use crate::sim::care::{Bubble, FoodParticle, Notice, Waste};
pub use crate::sim::chemistry::{TEMP_MAX, TEMP_MIN};
use crate::sim::chemistry::{comfort_stress, is_bottom_dweller};
use crate::sim::config::SimulationConfig;
use crate::sim::entities::{Activity, ColorVariant, Fish, LifeStage, Obstacle, StepContext};
use crate::sim::events::SoundEvent;
use crate::sim::flora::Plant;
use crate::sim::hardscape::{PH_NEUTRAL, PlacedDecoration};
use crate::sim::invertebrates::{AlgaePatch, EggClutch, Invertebrate};
use crate::sim::nesting::FishNest;

/// Simulation ticks per second.
pub const DEFAULT_TICK_RATE: u32 = 10;

/// Rows of substrate at the bottom of the tank (fewer if the tank is tiny).
const SUBSTRATE_ROWS: u16 = 2;

/// Water quality lost per tick with no maintenance (100% → 0% in ~2.8 hours).
const QUALITY_DECAY_PER_TICK: f32 = 0.001;

/// The whole tank.
#[derive(Debug)]
pub struct World {
    pub tick: u64,
    pub tick_rate: u32,
    /// Tank interior width in cells.
    pub width: u16,
    /// Tank interior height in cells.
    pub height: u16,
    /// Water temperature in °C, held near [`Self::heater_setpoint_c`].
    pub temperature_c: f32,
    /// What the heater is set to, in °C (adjusted with `+` / `-`).
    pub heater_setpoint_c: f32,
    /// Water quality, 0.0..=100.0.
    pub water_quality: f32,
    /// Water pH (neutral ~7.0; driftwood tannins gently soften it).
    pub ph: f32,
    /// Dissolved ammonia (NH3) in ppm (0.0..=8.0).
    pub ammonia: f32,
    /// Dissolved nitrate (NO3) in ppm (0.0..=80.0).
    pub nitrate: f32,
    pub config: SimulationConfig,
    pub registry: ContentRegistry,
    pub fish: Vec<Fish>,
    /// Cleaner invertebrates: snails and shrimp.
    pub invertebrates: Vec<Invertebrate>,
    /// Algae patches on the glass, substrate, plants and hardscape.
    pub algae: Vec<AlgaePatch>,
    /// Snail egg clutches incubating on the glass.
    pub egg_clutches: Vec<EggClutch>,
    pub obstacles: Vec<Obstacle>,
    /// Placed hardscape & decorations driven by `DecorationDef` in `ContentRegistry`.
    pub decorations: Vec<PlacedDecoration>,
    /// Living aquatic plants driven by `PlantSpeciesDef` in `ContentRegistry`.
    pub plants: Vec<Plant>,
    /// Food flakes, sinking or settled.
    pub food: Vec<FoodParticle>,
    /// Fish waste, sinking or settled.
    pub waste: Vec<Waste>,
    /// Bubbles from the last water change.
    pub bubbles: Vec<Bubble>,
    /// `<3` hearts floating up from courting pairs.
    pub hearts: Vec<Heart>,
    /// Fish egg clutches (and then fry) guarded by their parents.
    pub nests: Vec<FishNest>,
    /// A slow running average of the water temperature, so sudden swings
    /// stand out (see [`World::temperature_swing`]).
    pub temp_baseline_c: f32,
    /// Seconds into the tank lights' 24-hour day (see [`daylight`]).
    pub clock_secs: f32,
    /// Set by a water change; skittish fish react on the next tick.
    pub startle_pending: bool,
    /// Seconds left of the surface ripple from the last water change.
    pub ripple_secs: f32,
    /// Ticks until medicine can be given again.
    pub medicine_cooldown_ticks: u64,
    notice: Option<Notice>,
    /// Sound cues waiting for the front end (see [`events`]).
    sound_events: Vec<SoundEvent>,
    /// Next unique entity id.
    next_fish_id: u64,
    /// Next unique invertebrate id.
    next_invertebrate_id: u64,
    /// Next unique plant id.
    next_plant_id: u64,
    /// Next unique placed decoration id.
    next_decor_id: u64,
    /// Tank Points earned passively and spent in the shop.
    pub tank_points: f64,
    /// The food `f` drops, chosen with `1`–`4` or the feed selector.
    pub active_food: FoodKind,
    /// Column up to which starter flora has been seeded.
    flora_seeded_to: u16,
    /// Seed for the static substrate pattern.
    substrate_seed: u64,
    /// Extra rows of substrate piled on each column (see [`terrain`]). May be
    /// longer than the tank so a narrow window does not forget the far side.
    terrain: Vec<u8>,
    rng: SmallRng,
}

impl World {
    #[allow(dead_code)]
    pub fn with_seed(width: u16, height: u16, seed: u64) -> Self {
        Self::with_config_and_registry(
            width,
            height,
            seed,
            SimulationConfig::default(),
            ContentRegistry::builtin(),
        )
    }

    pub fn with_config_and_registry(
        width: u16,
        height: u16,
        seed: u64,
        config: SimulationConfig,
        registry: ContentRegistry,
    ) -> Self {
        let mut world = Self::empty(seed, config, registry);
        world.resize(width, height);
        world.spawn_starter_tank();
        world
    }

    /// A zero-sized tank with nothing in it. Callers fill it and then
    /// [`Self::resize`] it, which also seeds the starter flora.
    fn empty(seed: u64, config: SimulationConfig, registry: ContentRegistry) -> Self {
        let config = config.sanitized();
        let target_c = config.target_temperature_c;
        Self {
            tick: 0,
            tick_rate: DEFAULT_TICK_RATE,
            width: 0,
            height: 0,
            temperature_c: target_c,
            heater_setpoint_c: target_c,
            water_quality: 100.0,
            ph: PH_NEUTRAL,
            ammonia: 0.0,
            nitrate: 5.0,
            config,
            registry,
            fish: Vec::new(),
            invertebrates: Vec::new(),
            algae: Vec::new(),
            egg_clutches: Vec::new(),
            obstacles: Vec::new(),
            decorations: Vec::new(),
            plants: Vec::new(),
            food: Vec::new(),
            waste: Vec::new(),
            bubbles: Vec::new(),
            hearts: Vec::new(),
            nests: Vec::new(),
            temp_baseline_c: target_c,
            clock_secs: daylight::START_CLOCK_SECS,
            startle_pending: false,
            ripple_secs: 0.0,
            medicine_cooldown_ticks: 0,
            notice: None,
            sound_events: Vec::new(),
            next_fish_id: 1,
            next_invertebrate_id: 1,
            next_plant_id: 1,
            next_decor_id: 1,
            tank_points: 0.0,
            active_food: FoodKind::default(),
            flora_seeded_to: 0,
            substrate_seed: seed,
            terrain: Vec::new(),
            rng: SmallRng::seed_from_u64(seed),
        }
    }

    /// Spawn an initial mixed community of fish from the loaded registry.
    fn spawn_starter_tank(&mut self) {
        // Enough neons and corys to meet their `min_comfort_group_size`.
        const STARTER_STOCK: &[(&str, LifeStage, ColorVariant)] = &[
            ("neon_tetra", LifeStage::Fry, ColorVariant::Standard),
            ("neon_tetra", LifeStage::Juvenile, ColorVariant::Pastel),
            ("neon_tetra", LifeStage::Adult, ColorVariant::Standard),
            ("neon_tetra", LifeStage::Adult, ColorVariant::Standard),
            ("neon_tetra", LifeStage::Adult, ColorVariant::Standard),
            ("neon_tetra", LifeStage::Adult, ColorVariant::Standard),
            ("angelfish", LifeStage::Adult, ColorVariant::Gold),
            ("angelfish", LifeStage::Elder, ColorVariant::Albino),
            (
                "corydoras_catfish",
                LifeStage::Juvenile,
                ColorVariant::Standard,
            ),
            ("corydoras_catfish", LifeStage::Adult, ColorVariant::Pastel),
            (
                "corydoras_catfish",
                LifeStage::Adult,
                ColorVariant::Standard,
            ),
        ];
        for &(species_id, stage, variant) in STARTER_STOCK {
            self.spawn_fish(species_id, stage, variant);
        }

        // A small cleanup crew so the tank has visible cleaners from the start.
        const STARTER_CLEANERS: &[(&str, LifeStage)] = &[
            ("mystery_snail", LifeStage::Adult),
            ("cherry_shrimp", LifeStage::Adult),
            ("cherry_shrimp", LifeStage::Juvenile),
        ];
        for &(species_id, stage) in STARTER_CLEANERS {
            self.spawn_invertebrate(species_id, stage);
        }

        self.seed_starter_hardscape();
    }

    /// Spawn a fish of `species_id` into the tank, returning its id if the species exists.
    pub fn spawn_fish(
        &mut self,
        species_id: &str,
        life_stage: LifeStage,
        color_variant: ColorVariant,
    ) -> Option<u64> {
        let species = self.registry.species.get(species_id)?;
        let id = self.next_fish_id;
        self.next_fish_id = self.next_fish_id.wrapping_add(1);
        let fish = Fish::spawn(
            id,
            species,
            life_stage,
            color_variant,
            self.width,
            self.water_rows(),
            self.tick_rate,
            &mut self.rng,
        );
        self.fish.push(fish);
        Some(id)
    }

    /// Wall-clock duration of one simulation tick.
    pub fn tick_duration(&self) -> Duration {
        Duration::from_secs_f64(1.0 / self.tick_rate.max(1) as f64)
    }

    /// Advance the simulation by exactly one tick.
    pub fn step(&mut self) {
        self.tick = self.tick.wrapping_add(1);

        self.water_quality = (self.water_quality - QUALITY_DECAY_PER_TICK).clamp(0.0, 100.0);

        let real_dt = 1.0 / self.tick_rate.max(1) as f32;
        let sim_dt = real_dt * self.config.simulation_speed;
        self.step_temperature(sim_dt);
        self.track_temperature(sim_dt);
        self.advance_clock(sim_dt);

        self.assign_forage_targets();
        self.update_courtship(sim_dt);
        self.update_predation(sim_dt);
        self.update_nests(sim_dt);
        let flocks = self.flocks();
        self.update_behaviors(sim_dt, &flocks);

        let mut step_obstacles = self.obstacles.clone();
        step_obstacles.extend(self.overgrowth_obstacles());
        let stress_reductions: Vec<f32> = self
            .fish
            .iter()
            .map(|f| self.shelter_stress_reduction_at(f.x, f.y))
            .collect();
        let chemistry = self.chemistry();
        let shelter_targets: Vec<Option<(f32, f32)>> = self
            .fish
            .iter()
            .map(|f| {
                let def = self.registry.species.get(&f.species_id)?;
                if f.is_alive()
                    && f.activity == Activity::Idle
                    && f.forage_target.is_none()
                    && def.movement.shyness > 0.0
                    && self.water_quality < def.stats.min_water_quality
                {
                    self.nearest_decoration_cover(f.x, f.y)
                        .map(|c| self.spread_in_cover(c, f.seed))
                } else {
                    None
                }
            })
            .collect();
        let social_stress: Vec<f32> = self
            .fish
            .iter()
            .map(|f| {
                self.registry
                    .species
                    .get(&f.species_id)
                    .map_or(0.0, |d| self.social_stress(f, d))
            })
            .collect();
        let hardscape_spots = self.hardscape_spots();
        let phase = self.light_phase();

        let water_rows = self.water_rows();
        let mut deaths = Vec::new();
        for (idx, fish) in self.fish.iter_mut().enumerate() {
            if let Some(species) = self.registry.species.get(&fish.species_id) {
                // Shy fish seek out rock caves/hollows when water quality stresses them.
                if let Some((sx, sy)) = shelter_targets[idx] {
                    fish.set_wander_target(sx, sy, 4.0);
                }

                let ctx = StepContext {
                    obstacles: &step_obstacles,
                    stress_reduction: stress_reductions[idx],
                    comfort_stress: comfort_stress(
                        &species.stats,
                        is_bottom_dweller(&species.movement),
                        &chemistry,
                    )
                    .0,
                    flock: flocks.get(idx).copied().unwrap_or_default(),
                    social_stress: social_stress[idx],
                    activity_level: daylight::activity_level(
                        species.movement.activity_cycle,
                        phase,
                    ),
                    hardscape_spots: &hardscape_spots,
                    ..StepContext::new(
                        self.tick_rate,
                        self.width,
                        water_rows,
                        self.water_quality,
                        &self.config,
                    )
                };
                let was_alive = fish.is_alive();
                fish.step(&ctx, species, &mut self.rng);
                if let (true, Some(cause)) = (was_alive, fish.death) {
                    deaths.push(format!(
                        "A {} died of {}",
                        species.name.to_lowercase(),
                        cause.describe()
                    ));
                }
            }
        }
        if let Some(text) = deaths.pop() {
            let more = if deaths.is_empty() {
                String::new()
            } else {
                format!(" (+{} more)", deaths.len())
            };
            self.notify(format!("{text}{more} — press c to net it out"));
        }

        self.eat_food();
        self.resolve_catches();

        self.step_care(sim_dt, real_dt);
        self.step_decorations(sim_dt, real_dt);
        self.step_flora(sim_dt);
        self.step_invertebrates(sim_dt, real_dt);
        self.step_hearts(real_dt);
        self.ground_creatures();
    }

    /// Update the tank interior size and clamp every entity into it.
    ///
    /// Safe to call with any size, including zero.
    pub fn resize(&mut self, width: u16, height: u16) {
        self.width = width;
        self.height = height;
        self.seed_flora();
        self.clamp_entities();
    }

    /// Rows of substrate that fit in the current tank.
    pub fn substrate_rows(&self) -> u16 {
        // Always leave at least one row of water when there is room for it.
        SUBSTRATE_ROWS.min(self.height.saturating_sub(1))
    }

    /// Rows available above the substrate.
    pub fn water_rows(&self) -> u16 {
        self.height - self.substrate_rows()
    }

    /// The static glyph for a substrate cell. `row` 0 is the top substrate row.
    ///
    /// Derived from position and seed rather than stored, so the floor never
    /// needs regenerating on resize and stays identical for a given column.
    pub fn substrate_glyph(&self, x: u16, row: u16) -> char {
        const TOP: &[char] = &['.', ',', '.', '_', '\'', '.', 'o', ','];
        const BOTTOM: &[char] = &['.', ':', '.', 'o', '°', ':', '.', '0'];
        let h = hash(self.substrate_seed ^ ((x as u64) << 16) ^ row as u64);
        let set = if row == 0 { TOP } else { BOTTOM };
        set[(h % set.len() as u64) as usize]
    }

    fn clamp_entities(&mut self) {
        let water = self.water_rows();
        self.clamp_decorations();
        self.clamp_plants();
        for fish in &mut self.fish {
            let species = self.registry.species.get(&fish.species_id);
            fish.clamp_to_tank(self.width, water, species);
        }
        self.clamp_invertebrates();
        self.clamp_particles();
        self.clamp_hearts();
        // Last, so it sees everything else already inside the tank.
        self.settle_on_terrain();
    }
}

/// SplitMix64 finalizer: a cheap, well-mixed hash for procedural detail.
fn hash(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_in_bounds(world: &World) {
        for p in &world.plants {
            assert!(
                world.width == 0 || p.x < world.width,
                "x {} >= width {}",
                p.x,
                world.width
            );
            if let Some(def) = world.registry.plants.get(&p.species_id) {
                assert!(p.rendered_height(def, world.water_rows()) <= world.water_rows());
            }
        }
        for f in &world.fish {
            if world.width == 0 || world.water_rows() == 0 {
                assert_eq!(f.x, 0.0);
                assert_eq!(f.y, 0.0);
            } else {
                assert!(
                    f.x >= 0.0 && f.x <= (world.width - 1) as f32,
                    "fish x={} outside 0..{}",
                    f.x,
                    world.width
                );
                assert!(
                    f.y >= 0.0 && f.y <= (world.water_rows() - 1) as f32,
                    "fish y={} outside 0..{}",
                    f.y,
                    world.water_rows()
                );
            }
        }
        assert!(world.substrate_rows() <= world.height);
    }

    #[test]
    fn resize_clamps_entities_at_any_size() {
        let mut world = World::with_seed(120, 40, 7);
        assert!(!world.plants.is_empty());
        for (w, h) in [(0, 0), (1, 1), (3, 2), (0, 30), (30, 0), (200, 60), (5, 5)] {
            world.resize(w, h);
            assert_in_bounds(&world);
        }
    }

    #[test]
    fn plants_survive_shrink_and_regrow() {
        let mut world = World::with_seed(80, 30, 3);
        let original = world.plants.clone();
        world.resize(10, 4);
        assert!(world.visible_plants().all(|p| p.x < 10));
        world.resize(80, 30);
        assert_eq!(original, world.plants);
    }

    #[test]
    fn widening_seeds_new_plants() {
        let mut world = World::with_seed(20, 30, 5);
        let before = world.plants.len();
        world.resize(200, 30);
        assert!(world.plants.len() > before);
        assert!(world.plants.iter().all(|p| p.x < 200));
    }

    #[test]
    fn step_keeps_stats_in_range() {
        let mut world = World::with_seed(40, 20, 1);
        for _ in 0..100_000 {
            world.step();
        }
        assert_eq!(world.tick, 100_000);
        assert!((TEMP_MIN..=TEMP_MAX).contains(&world.temperature_c));
        assert!((0.0..=100.0).contains(&world.water_quality));
    }

    #[test]
    fn tiny_world_is_safe() {
        let mut world = World::with_seed(0, 0, 9);
        world.step();
        assert_eq!(world.water_rows(), 0);
        assert!(world.plants.is_empty());
        assert_in_bounds(&world);
    }

    #[test]
    fn starter_tank_has_mixed_species_and_swims_in_bounds() {
        let mut world = World::with_seed(80, 24, 13);
        assert!(world.fish.len() >= 6);
        let species_set: std::collections::HashSet<&str> =
            world.fish.iter().map(|f| f.species_id.as_str()).collect();
        assert!(species_set.contains("neon_tetra"));
        assert!(species_set.contains("angelfish"));
        assert!(species_set.contains("corydoras_catfish"));

        let initial_positions: Vec<(f32, f32)> = world.fish.iter().map(|f| (f.x, f.y)).collect();
        for _ in 0..200 {
            world.step();
            assert_in_bounds(&world);
        }
        let moved = world
            .fish
            .iter()
            .zip(initial_positions)
            .filter(|(f, (ix, iy))| (f.x - ix).abs() > 0.5 || (f.y - iy).abs() > 0.2)
            .count();
        assert_eq!(
            moved,
            world.fish.len(),
            "every starter fish should swim smoothly"
        );
    }
}
