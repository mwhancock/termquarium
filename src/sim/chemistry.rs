//! Water chemistry as the creatures feel it: the heater, and how far the
//! tank's temperature, pH, ammonia and nitrate sit from what each species
//! prefers.
//!
//! The tank-wide values themselves live on [`World`]: `temperature_c` (held
//! near the heater's setpoint), `ph` (see `sim::hardscape`), and `ammonia` and
//! `nitrate` (see `sim::care` and `sim::flora`). Each tick the world takes a
//! [`Chemistry`] snapshot, and every creature scores its own discomfort
//! against its species' preferred ranges (see [`comfort_stress`]). A
//! creature's `stress` then drifts toward that score, so a short excursion
//! does little harm while a lasting one slowly wears it down.

use rand::RngExt;

use crate::content::{MovementDef, SpeciesStats};
use crate::sim::World;

/// Coldest heater setting, in °C.
pub const HEATER_MIN_C: f32 = 20.0;
/// Warmest heater setting, in °C.
pub const HEATER_MAX_C: f32 = 30.0;
/// Heater setting for a new tank, in °C.
pub const HEATER_DEFAULT_C: f32 = 25.0;
/// How much one press of `+` or `-` changes the setting, in °C.
pub const HEATER_STEP_C: f32 = 0.5;
/// How fast the heater brings the water to its setting, in °C per sim hour.
pub const HEATER_RATE_C_PER_HOUR: f32 = 30.0;
/// Coldest and warmest the water can get.
pub const TEMP_MIN: f32 = 18.0;
pub const TEMP_MAX: f32 = 32.0;
/// Random wobble in the water temperature per tick, in °C.
const TEMP_JITTER: f32 = 0.01;

/// Degrees outside a species' range at which temperature stress maxes out.
const TEMP_TOLERANCE_C: f32 = 3.0;
/// pH units outside a species' range at which pH stress maxes out.
const PH_TOLERANCE: f32 = 0.8;
/// Effective ammonia (ppm) a creature shrugs off.
const AMMONIA_HARMLESS_PPM: f32 = 0.25;
/// Effective ammonia (ppm) above harmless at which ammonia stress maxes out.
const AMMONIA_TOXIC_SPAN_PPM: f32 = 1.5;
/// Nitrate (ppm) at which nitrate starts to stress.
const NITRATE_STRESS_PPM: f32 = 40.0;
/// Ammonia-equivalent (ppm) a fully fouled substrate means to a bottom-dweller.
const FOULING_AMMONIA_EQUIV: f32 = 0.5;
/// Settled particles per column of tank width that count as a fully fouled
/// substrate.
const FOULING_PER_COLUMN: f32 = 0.5;

/// Stress points (0–100) each stressor can contribute at its worst.
const TEMP_STRESS_MAX: f32 = 70.0;
const PH_STRESS_MAX: f32 = 70.0;
const AMMONIA_STRESS_MAX: f32 = 80.0;
const NITRATE_STRESS_MAX: f32 = 25.0;
/// Stress from a poor diet at its worst (fish only).
const DIET_STRESS_MAX: f32 = 20.0;

/// Hours for stress to close about two-thirds of the gap when rising...
const STRESS_RISE_HOURS: f32 = 0.25;
/// ...and when easing off.
const STRESS_EASE_HOURS: f32 = 0.5;
/// Above this stress (0–100) a creature loses health and fish risk illness.
pub const STRESS_HARMFUL: f32 = 50.0;
/// Health lost per hour at full stress.
pub const STRESS_DRAIN_PER_HOUR: f32 = 4.0;
/// Fish only court below this stress.
pub const STRESS_MAX_TO_BREED: f32 = 40.0;

/// The water as creatures feel it this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chemistry {
    pub temperature_c: f32,
    pub ph: f32,
    /// Dissolved ammonia, ppm.
    pub ammonia: f32,
    /// Dissolved nitrate, ppm.
    pub nitrate: f32,
    /// How fouled the substrate is with settled waste and rotting food,
    /// `0.0..=1.0`.
    pub substrate_fouling: f32,
}

impl Default for Chemistry {
    /// Clean, neutral water at the default heater setting.
    fn default() -> Self {
        Self {
            temperature_c: HEATER_DEFAULT_C,
            ph: 7.0,
            ammonia: 0.0,
            nitrate: 5.0,
            substrate_fouling: 0.0,
        }
    }
}

/// The worst thing about the water for a species, for the inspector.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Concern {
    TooCold { min: f32 },
    TooWarm { max: f32 },
    TooAcidic { min: f32 },
    TooAlkaline { max: f32 },
    Ammonia,
    DirtySubstrate,
    Nitrate,
}

impl Concern {
    pub fn describe(self) -> String {
        match self {
            Self::TooCold { min } => format!("too cold (likes {min:.0}°C+)"),
            Self::TooWarm { max } => format!("too warm (likes ≤{max:.0}°C)"),
            Self::TooAcidic { min } => format!("pH too low (likes {min:.1}+)"),
            Self::TooAlkaline { max } => format!("pH too high (likes ≤{max:.1})"),
            Self::Ammonia => "ammonia".to_string(),
            Self::DirtySubstrate => "dirty gravel".to_string(),
            Self::Nitrate => "high nitrate".to_string(),
        }
    }
}

/// How much `stats`' preferred ranges are being missed, as a target stress
/// (0–100) plus the single worst cause, if any.
///
/// `bottom_dweller` creatures also feel waste fouling the substrate, scaled
/// by their `ammonia_sensitivity`.
pub fn comfort_stress(
    stats: &SpeciesStats,
    bottom_dweller: bool,
    chem: &Chemistry,
) -> (f32, Option<Concern>) {
    let outside = |v: f32, min: f32, max: f32| (min - v).max(0.0) + (v - max).max(0.0);
    let score = |excess: f32, tolerance: f32, max: f32| {
        if excess.is_finite() {
            (excess / tolerance).clamp(0.0, 1.0) * max
        } else {
            0.0
        }
    };

    let temp = stats.temperature;
    let temp_stress = score(
        outside(chem.temperature_c, temp.min, temp.max),
        TEMP_TOLERANCE_C,
        TEMP_STRESS_MAX,
    );
    let temp_concern = if chem.temperature_c < temp.min {
        Concern::TooCold { min: temp.min }
    } else {
        Concern::TooWarm { max: temp.max }
    };

    let ph = stats.ph;
    let ph_stress = score(
        outside(chem.ph, ph.min, ph.max),
        PH_TOLERANCE,
        PH_STRESS_MAX,
    );
    let ph_concern = if chem.ph < ph.min {
        Concern::TooAcidic { min: ph.min }
    } else {
        Concern::TooAlkaline { max: ph.max }
    };

    let sensitivity = stats.ammonia_sensitivity.max(0.0);
    let dissolved = chem.ammonia.max(0.0) * sensitivity;
    let fouling = if bottom_dweller {
        chem.substrate_fouling.clamp(0.0, 1.0) * FOULING_AMMONIA_EQUIV * sensitivity
    } else {
        0.0
    };
    let ammonia_stress = score(
        dissolved + fouling - AMMONIA_HARMLESS_PPM,
        AMMONIA_TOXIC_SPAN_PPM,
        AMMONIA_STRESS_MAX,
    );
    let ammonia_concern = if fouling > dissolved {
        Concern::DirtySubstrate
    } else {
        Concern::Ammonia
    };

    let nitrate_stress = score(
        chem.nitrate - NITRATE_STRESS_PPM,
        NITRATE_STRESS_PPM,
        NITRATE_STRESS_MAX,
    );

    let parts = [
        (temp_stress, temp_concern),
        (ph_stress, ph_concern),
        (ammonia_stress, ammonia_concern),
        (nitrate_stress, Concern::Nitrate),
    ];
    let total: f32 = parts.iter().map(|p| p.0).sum();
    // Small wobbles around the edge of a range aren't worth mentioning.
    let worst = parts
        .iter()
        .filter(|p| p.0 >= 5.0)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|p| p.1);
    (total.clamp(0.0, 100.0), worst)
}

/// Extra stress (0–[`DIET_STRESS_MAX`]) from a nutrition variety below
/// [`crate::sim::nutrition::POOR_DIET_VARIETY`].
pub fn diet_stress(nutrition_variety: f32) -> f32 {
    let poor = crate::sim::nutrition::POOR_DIET_VARIETY;
    ((poor - nutrition_variety).max(0.0) / poor * DIET_STRESS_MAX).clamp(0.0, DIET_STRESS_MAX)
}

/// Whether a species with these movement traits lives on the bottom.
pub fn is_bottom_dweller(movement: &MovementDef) -> bool {
    movement.is_bottom_dweller()
}

/// `current` stress moved toward `target` over `hours`: quickly when rising,
/// more slowly when easing off.
pub fn relax_stress(current: f32, target: f32, hours: f32) -> f32 {
    if hours <= 0.0 || !hours.is_finite() || !target.is_finite() {
        return current;
    }
    let tau = if target > current {
        STRESS_RISE_HOURS
    } else {
        STRESS_EASE_HOURS
    };
    let alpha = 1.0 - (-hours / tau).exp();
    (current + (target - current) * alpha).clamp(0.0, 100.0)
}

/// Health lost per hour at `stress`, before resistance and shelter.
pub fn stress_drain_per_hour(stress: f32) -> f32 {
    ((stress - STRESS_HARMFUL).max(0.0) / (100.0 - STRESS_HARMFUL)) * STRESS_DRAIN_PER_HOUR
}

impl World {
    /// This tick's water as the creatures feel it.
    pub fn chemistry(&self) -> Chemistry {
        let settled = self.food.iter().filter(|f| f.is_rotting()).count()
            + self
                .waste
                .iter()
                .filter(|w| w.settled_secs.is_some())
                .count();
        let capacity = f32::from(self.width.max(1)) * FOULING_PER_COLUMN;
        Chemistry {
            temperature_c: self.temperature_c,
            ph: self.ph,
            ammonia: self.ammonia,
            nitrate: self.nitrate,
            substrate_fouling: (settled as f32 / capacity).clamp(0.0, 1.0),
        }
    }

    /// Turn the heater up (`steps > 0`) or down by [`HEATER_STEP_C`] per step.
    /// Returns the new setting.
    pub fn adjust_heater(&mut self, steps: i32) -> f32 {
        let target = self.heater_setpoint_c + steps as f32 * HEATER_STEP_C;
        self.set_heater_target(target);
        let setpoint = self.heater_setpoint_c;
        self.notify(format!(
            "Heater set to {setpoint:.1} °C (water {:.1} °C)",
            self.temperature_c
        ));
        setpoint
    }

    /// The heater brings the water toward its setting over `dt` sim
    /// seconds, with a little random wobble each tick.
    pub(super) fn step_temperature(&mut self, dt: f32) {
        let hours = (dt / 3600.0).max(0.0);
        let reach = HEATER_RATE_C_PER_HOUR * hours;
        let gap = self.heater_setpoint_c - self.temperature_c;
        let jitter = self.rng.random_range(-TEMP_JITTER..=TEMP_JITTER);
        let next = self.temperature_c + gap.clamp(-reach, reach) + jitter;
        if next.is_finite() {
            self.temperature_c = next.clamp(TEMP_MIN, TEMP_MAX);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{Bounds, ContentRegistry};

    fn stats_of(id: &str) -> SpeciesStats {
        ContentRegistry::builtin()
            .species
            .get(id)
            .unwrap()
            .stats
            .clone()
    }

    #[test]
    fn comfortable_water_is_stress_free() {
        let chem = Chemistry {
            temperature_c: 25.0,
            ph: 6.8,
            ..Default::default()
        };
        for id in ["neon_tetra", "angelfish", "corydoras_catfish"] {
            let (stress, concern) = comfort_stress(&stats_of(id), false, &chem);
            assert_eq!(stress, 0.0, "{id} is stressed in ideal water");
            assert_eq!(concern, None);
        }
    }

    #[test]
    fn each_species_has_its_own_comfort_zone() {
        let warm = Chemistry {
            temperature_c: 27.5,
            ph: 6.8,
            ..Default::default()
        };
        let (angel, _) = comfort_stress(&stats_of("angelfish"), false, &warm);
        let (neon, neon_why) = comfort_stress(&stats_of("neon_tetra"), false, &warm);
        let (cory, _) = comfort_stress(&stats_of("corydoras_catfish"), true, &warm);
        assert_eq!(angel, 0.0, "angelfish like it warm");
        assert!(neon > 0.0 && cory > neon, "neon {neon}, cory {cory}");
        assert_eq!(neon_why, Some(Concern::TooWarm { max: 26.0 }));

        let hard = Chemistry {
            temperature_c: 25.0,
            ph: 7.6,
            ..Default::default()
        };
        let (neon, why) = comfort_stress(&stats_of("neon_tetra"), false, &hard);
        let (cory, _) = comfort_stress(&stats_of("corydoras_catfish"), true, &hard);
        assert!(neon > 30.0, "neons want soft, acidic water: {neon}");
        assert!(cory < neon);
        assert_eq!(why, Some(Concern::TooAlkaline { max: 7.0 }));
    }

    #[test]
    fn corydoras_feel_ammonia_and_dirty_gravel_most() {
        let chem = Chemistry {
            temperature_c: 24.0,
            ph: 6.8,
            ammonia: 0.3,
            substrate_fouling: 0.8,
            ..Default::default()
        };
        let (neon, _) = comfort_stress(&stats_of("neon_tetra"), false, &chem);
        let (cory, why) = comfort_stress(&stats_of("corydoras_catfish"), true, &chem);
        assert!(cory > 2.0 * neon, "neon {neon}, cory {cory}");
        assert_eq!(why, Some(Concern::DirtySubstrate));
    }

    #[test]
    fn stress_is_bounded_and_finite() {
        let stats = SpeciesStats {
            temperature: Bounds::new(22.0, 24.0),
            ..Default::default()
        };
        let awful = Chemistry {
            temperature_c: 32.0,
            ph: 5.5,
            ammonia: 8.0,
            nitrate: 80.0,
            substrate_fouling: 1.0,
        };
        let (stress, _) = comfort_stress(&stats, true, &awful);
        assert_eq!(stress, 100.0);
        let nan = Chemistry {
            temperature_c: f32::NAN,
            ..awful
        };
        assert!(comfort_stress(&stats, true, &nan).0.is_finite());
    }

    #[test]
    fn stress_rises_faster_than_it_eases() {
        let up = relax_stress(0.0, 100.0, 0.25);
        let down = 100.0 - relax_stress(100.0, 0.0, 0.25);
        assert!(up > down, "up {up}, down {down}");
        assert_eq!(relax_stress(30.0, 80.0, 0.0), 30.0);
        assert_eq!(relax_stress(30.0, 80.0, f32::NAN), 30.0);
        assert_eq!(stress_drain_per_hour(STRESS_HARMFUL), 0.0);
        assert_eq!(stress_drain_per_hour(100.0), STRESS_DRAIN_PER_HOUR);
    }

    #[test]
    fn heater_moves_the_water_gradually_and_clamps() {
        let mut world = World::with_seed(60, 20, 2);
        let start = world.temperature_c;
        assert_eq!(world.adjust_heater(4), HEATER_DEFAULT_C + 2.0);
        world.step();
        assert!(
            world.temperature_c - start < 0.1,
            "the heater shouldn't jump the temperature"
        );
        // Ten sim minutes is plenty to warm by 2 °C.
        for _ in 0..6_000 {
            world.step();
        }
        assert!(
            (world.temperature_c - 27.0).abs() < 0.2,
            "{}",
            world.temperature_c
        );

        assert_eq!(world.adjust_heater(100), HEATER_MAX_C);
        assert_eq!(world.adjust_heater(-100), HEATER_MIN_C);
    }

    #[test]
    fn the_wrong_water_wears_down_one_species_but_not_another() {
        let config = crate::sim::config::SimulationConfig {
            simulation_speed: 10.0,
            sickness_chance: 0.0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(80, 24, 3, config, ContentRegistry::builtin());
        world.invertebrates.clear();
        world.decorations.clear();
        world.heater_setpoint_c = 28.0;
        world.temperature_c = 28.0;
        // Three sim hours of warm, hard water: angelfish heaven, neon hell.
        for _ in 0..3 * 3_600 {
            world.ph = 7.8;
            world.water_quality = 100.0;
            world.ammonia = 0.0;
            for fish in &mut world.fish {
                fish.hunger = 20.0;
            }
            world.step();
        }
        let worst = |id: &str| {
            world
                .fish
                .iter()
                .filter(|f| f.species_id == id)
                .map(|f| (f.stress, f.health))
                .fold((0.0f32, 100.0f32), |(s, h), (fs, fh)| {
                    (s.max(fs), h.min(fh))
                })
        };
        let (neon_stress, neon_health) = worst("neon_tetra");
        let (angel_stress, _) = worst("angelfish");
        assert!(neon_stress > 80.0, "neon stress {neon_stress}");
        assert!(neon_health < 100.0, "neon health {neon_health}");
        assert!(
            angel_stress < neon_stress / 2.0,
            "angel stress {angel_stress}"
        );

        // Stressed fish won't court, and run some risk of falling ill.
        let neon = world
            .fish
            .iter()
            .find(|f| f.species_id == "neon_tetra")
            .unwrap();
        let def = world.registry.species.get("neon_tetra").unwrap();
        assert!(!crate::sim::breeding::ready_to_breed(neon, def, 100.0));
        let ctx = crate::sim::entities::StepContext {
            obstacles: &[],
            stress_reduction: 0.0,
            comfort_stress: 0.0,
            flock: Default::default(),
            ..crate::sim::entities::StepContext::new(10, 80, 20, 100.0, &world.config)
        };
        assert!(neon.sickness_risk(&ctx) > 0.0);
    }
}
