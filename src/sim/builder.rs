//! What the builder overlay (`b`) does to the tank: moving and removing
//! hardscape, adjusting [`SimulationConfig`] live, and hot-reloading content.
//!
//! Placing and spawning go through [`World::acquire`], which skips the Tank
//! Point price in free-build mode.

use crate::content::ContentRegistry;
use crate::sim::World;
use crate::sim::chemistry::{HEATER_MAX_C, HEATER_MIN_C, HEATER_STEP_C};
use crate::sim::config::{SimulationConfig, step_volume};

/// Simulation speed choices, as multipliers of real time.
const SPEED_STEPS: &[f32] = &[0.0, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 100.0];
/// Choices for the per-process rate multipliers.
const RATE_STEPS: &[f32] = &[0.0, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 5.0, 10.0];
/// Choices for the offline catch-up cap, in hours.
const CATCHUP_STEPS: &[u64] = &[0, 1, 6, 12, 24, 48, 72, 168];

/// Which way to nudge a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nudge {
    Up,
    Down,
    /// Up, wrapping round to the lowest choice past the highest (`Enter`).
    Cycle,
}

/// One live-adjustable setting in the builder's Parameters tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    SimulationSpeed,
    TargetTemperature,
    HungerRate,
    WasteRate,
    AlgaeGrowth,
    SicknessChance,
    BreedingRate,
    Predation,
    CatchupCap,
    Lighting,
    /// Master sound switch.
    Sound,
    SoundEffects,
    BubblerSounds,
    EffectsVolume,
    RadioVolume,
}

impl Param {
    pub const ALL: [Self; 15] = [
        Self::SimulationSpeed,
        Self::TargetTemperature,
        Self::Lighting,
        Self::HungerRate,
        Self::WasteRate,
        Self::AlgaeGrowth,
        Self::SicknessChance,
        Self::BreedingRate,
        Self::Predation,
        Self::CatchupCap,
        Self::Sound,
        Self::SoundEffects,
        Self::BubblerSounds,
        Self::EffectsVolume,
        Self::RadioVolume,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SimulationSpeed => "Simulation speed",
            Self::TargetTemperature => "Target temperature",
            Self::HungerRate => "Hunger rate",
            Self::WasteRate => "Waste rate",
            Self::AlgaeGrowth => "Algae growth",
            Self::SicknessChance => "Sickness chance",
            Self::BreedingRate => "Breeding rate",
            Self::Predation => "Predation",
            Self::CatchupCap => "Offline catch-up cap",
            Self::Lighting => "Lighting",
            Self::Sound => "Sound (all audio)",
            Self::SoundEffects => "Sound effects",
            Self::BubblerSounds => "Air bubbler sounds",
            Self::EffectsVolume => "Effects volume",
            Self::RadioVolume => "Radio volume",
        }
    }

    /// One line on what the setting does.
    pub fn help(self) -> &'static str {
        match self {
            Self::SimulationSpeed => "How fast tank time runs. 0× pauses the tank.",
            Self::TargetTemperature => "The heater setting (same as + / -).",
            Self::HungerRate => "How quickly fish get hungry.",
            Self::WasteRate => "How quickly food and waste foul the water.",
            Self::AlgaeGrowth => "How quickly algae spreads.",
            Self::SicknessChance => "How likely stressed fish are to fall sick.",
            Self::BreedingRate => "How often mature pairs breed.",
            Self::Predation => "Whether predators hunt smaller tankmates.",
            Self::CatchupCap => "Most time simulated after the app was closed.",
            Self::Lighting => "Auto follows the tank clock; others pin the lights.",
            Self::Sound => "Master mute for effects and radio (also m in the radio, r).",
            Self::SoundEffects => "Splashes, plops, snips and chimes as you tend the tank.",
            Self::BubblerSounds => "Soft bubble pops from aerators (also b in the radio, r).",
            Self::EffectsVolume => "How loud the sound effects play.",
            Self::RadioVolume => "How loud the radio plays (also + / - in the radio, r).",
        }
    }

    /// The setting's current value, for display.
    pub fn value_text(self, config: &SimulationConfig) -> String {
        let times = |v: f32| {
            if v.fract() == 0.0 {
                format!("{v:.0}×")
            } else {
                format!("{v}×")
            }
        };
        let on_off = |on: bool| if on { "On" } else { "Off" }.to_string();
        let percent = |v: f32| format!("{:.0}%", v * 100.0);
        match self {
            Self::SimulationSpeed => times(config.simulation_speed),
            Self::TargetTemperature => format!("{:.1} °C", config.target_temperature_c),
            Self::HungerRate => times(config.hunger_decay),
            Self::WasteRate => times(config.waste_growth),
            Self::AlgaeGrowth => times(config.algae_growth),
            Self::SicknessChance => times(config.sickness_chance),
            Self::BreedingRate => times(config.breeding_rate),
            Self::Predation => if config.predation_enabled {
                "On"
            } else {
                "Off"
            }
            .into(),
            Self::CatchupCap => match config.offline_catchup_cap_hours {
                0 => "Off".into(),
                h => format!("{h} h"),
            },
            Self::Lighting => config.lighting_mode.label().into(),
            Self::Sound => on_off(config.audio_enabled),
            Self::SoundEffects => on_off(config.sfx_enabled),
            Self::BubblerSounds => on_off(config.bubbler_sfx_enabled),
            Self::EffectsVolume => percent(config.sfx_volume),
            Self::RadioVolume => percent(config.radio_volume),
        }
    }
}

/// The next choice from `steps` after `value` in direction `nudge`.
fn step_f32(value: f32, steps: &[f32], nudge: Nudge) -> f32 {
    const EPS: f32 = 1e-4;
    match nudge {
        Nudge::Up | Nudge::Cycle => match steps.iter().find(|&&s| s > value + EPS) {
            Some(&next) => next,
            None if nudge == Nudge::Cycle => steps[0],
            None => steps[steps.len() - 1],
        },
        Nudge::Down => steps
            .iter()
            .rev()
            .find(|&&s| s < value - EPS)
            .copied()
            .unwrap_or(steps[0]),
    }
}

/// A volume nudged one step; `Cycle` wraps from full back to silent.
fn nudge_volume(volume: f32, nudge: Nudge) -> f32 {
    match nudge {
        Nudge::Cycle if volume >= 1.0 - 1e-4 => 0.0,
        Nudge::Down => step_volume(volume, false),
        Nudge::Up | Nudge::Cycle => step_volume(volume, true),
    }
}

fn step_u64(value: u64, steps: &[u64], nudge: Nudge) -> u64 {
    match nudge {
        Nudge::Up | Nudge::Cycle => match steps.iter().find(|&&s| s > value) {
            Some(&next) => next,
            None if nudge == Nudge::Cycle => steps[0],
            None => steps[steps.len() - 1],
        },
        Nudge::Down => steps
            .iter()
            .rev()
            .find(|&&s| s < value)
            .copied()
            .unwrap_or(steps[0]),
    }
}

impl World {
    /// Nudge one setting, applying it to the running tank at once.
    pub fn adjust_param(&mut self, param: Param, nudge: Nudge) {
        let c = &mut self.config;
        match param {
            Param::SimulationSpeed => {
                c.simulation_speed = step_f32(c.simulation_speed, SPEED_STEPS, nudge);
            }
            Param::TargetTemperature => {
                let mut t = c.target_temperature_c
                    + if nudge == Nudge::Down {
                        -HEATER_STEP_C
                    } else {
                        HEATER_STEP_C
                    };
                if t > HEATER_MAX_C + 1e-3 {
                    t = if nudge == Nudge::Cycle {
                        HEATER_MIN_C
                    } else {
                        HEATER_MAX_C
                    };
                }
                self.set_heater_target(t);
            }
            Param::HungerRate => c.hunger_decay = step_f32(c.hunger_decay, RATE_STEPS, nudge),
            Param::WasteRate => c.waste_growth = step_f32(c.waste_growth, RATE_STEPS, nudge),
            Param::AlgaeGrowth => c.algae_growth = step_f32(c.algae_growth, RATE_STEPS, nudge),
            Param::SicknessChance => {
                c.sickness_chance = step_f32(c.sickness_chance, RATE_STEPS, nudge);
            }
            Param::BreedingRate => c.breeding_rate = step_f32(c.breeding_rate, RATE_STEPS, nudge),
            Param::Predation => c.predation_enabled = !c.predation_enabled,
            Param::CatchupCap => {
                c.offline_catchup_cap_hours =
                    step_u64(c.offline_catchup_cap_hours, CATCHUP_STEPS, nudge);
            }
            Param::Lighting => c.lighting_mode = c.lighting_mode.cycle(nudge != Nudge::Down),
            Param::Sound => c.audio_enabled = !c.audio_enabled,
            Param::SoundEffects => c.sfx_enabled = !c.sfx_enabled,
            Param::BubblerSounds => c.bubbler_sfx_enabled = !c.bubbler_sfx_enabled,
            Param::EffectsVolume => c.sfx_volume = nudge_volume(c.sfx_volume, nudge),
            Param::RadioVolume => c.radio_volume = nudge_volume(c.radio_volume, nudge),
        }
    }

    /// Set the heater, keeping the config's target in step with it.
    pub fn set_heater_target(&mut self, celsius: f32) {
        if celsius.is_finite() {
            self.heater_setpoint_c = celsius.clamp(HEATER_MIN_C, HEATER_MAX_C);
        }
        self.config.target_temperature_c = self.heater_setpoint_c;
    }

    /// After loading, make the heater and the config agree: the config file
    /// wins when there was one, otherwise the saved tank's heater does.
    pub fn sync_heater(&mut self, prefer_config: bool) {
        if prefer_config {
            self.set_heater_target(self.config.target_temperature_c);
        } else {
            self.config.target_temperature_c = self.heater_setpoint_c;
        }
    }

    /// Take out a placed decoration, returning its name.
    pub fn remove_decoration(&mut self, placed_id: u64) -> Option<String> {
        let idx = self.decorations.iter().position(|d| d.id == placed_id)?;
        let placed = self.decorations.remove(idx);
        let name = self
            .registry
            .decor
            .get(&placed.decor_id)
            .map_or(placed.decor_id.clone(), |d| d.name.clone());
        self.notify(format!("Removed the {name}"));
        Some(name)
    }

    /// Slide a placed decoration `dx` columns along the floor, returning its
    /// new column.
    pub fn move_decoration(&mut self, placed_id: u64, dx: i32) -> Option<u16> {
        let max_x = i32::from(self.width.saturating_sub(1));
        let placed = self.decorations.iter_mut().find(|d| d.id == placed_id)?;
        // Keep the whole sprite behind the glass when the tank is wide enough.
        let (lo, hi) = match self.registry.decor.get(&placed.decor_id) {
            Some(def) => {
                let w = def.sprite.width().max(1) as i32;
                let ax = i32::from(def.sprite.anchor.x).min(w - 1);
                let (lo, hi) = (ax, max_x - (w - 1 - ax));
                if lo <= hi { (lo, hi) } else { (0, max_x) }
            }
            None => (0, max_x),
        };
        let x = (i32::from(placed.x) + dx).clamp(lo, hi) as u16;
        placed.home_x = x;
        placed.x = x;
        Some(x)
    }

    /// Swap in freshly loaded content. Creatures, plants and decorations
    /// whose definitions vanished stay in the tank but sit inert until their
    /// definition comes back, just as with an old save.
    pub fn reload_content(&mut self, registry: ContentRegistry) {
        let warnings = registry.issues().len();
        let summary = format!(
            "Reloaded content: {} species, {} plants, {} decor{}",
            registry.species.len(),
            registry.plants.len(),
            registry.decor.len(),
            match warnings {
                0 => String::new(),
                1 => " (1 warning)".into(),
                n => format!(" ({n} warnings)"),
            }
        );
        self.registry = registry;
        self.notify(summary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::config::LightingMode;

    #[test]
    fn presets_step_and_cycle() {
        assert_eq!(step_f32(1.0, SPEED_STEPS, Nudge::Up), 2.0);
        assert_eq!(step_f32(1.0, SPEED_STEPS, Nudge::Down), 0.5);
        assert_eq!(step_f32(0.0, SPEED_STEPS, Nudge::Down), 0.0);
        assert_eq!(step_f32(100.0, SPEED_STEPS, Nudge::Up), 100.0);
        assert_eq!(step_f32(100.0, SPEED_STEPS, Nudge::Cycle), 0.0);
        // An off-preset value from a hand-edited file snaps to a neighbour.
        assert_eq!(step_f32(1.3, RATE_STEPS, Nudge::Up), 1.5);
        assert_eq!(step_f32(1.3, RATE_STEPS, Nudge::Down), 1.0);
        assert_eq!(step_u64(24, CATCHUP_STEPS, Nudge::Up), 48);
        assert_eq!(step_u64(168, CATCHUP_STEPS, Nudge::Cycle), 0);
        assert_eq!(step_u64(5, CATCHUP_STEPS, Nudge::Down), 1);
    }

    #[test]
    fn params_apply_to_the_running_tank() {
        let mut world = World::with_seed(80, 24, 1);
        world.adjust_param(Param::SimulationSpeed, Nudge::Up);
        assert_eq!(world.config.simulation_speed, 2.0);
        world.adjust_param(Param::Predation, Nudge::Cycle);
        assert!(!world.config.predation_enabled);
        world.adjust_param(Param::Lighting, Nudge::Cycle);
        assert_eq!(world.config.lighting_mode, LightingMode::Day);

        let before = world.heater_setpoint_c;
        world.adjust_param(Param::TargetTemperature, Nudge::Up);
        assert_eq!(world.heater_setpoint_c, before + HEATER_STEP_C);
        assert_eq!(world.config.target_temperature_c, world.heater_setpoint_c);
        world.set_heater_target(HEATER_MAX_C);
        world.adjust_param(Param::TargetTemperature, Nudge::Cycle);
        assert_eq!(world.heater_setpoint_c, HEATER_MIN_C);
        // The heater keys keep the config in step too.
        world.adjust_heater(2);
        assert_eq!(world.config.target_temperature_c, world.heater_setpoint_c);
        for param in Param::ALL {
            assert!(!param.value_text(&world.config).is_empty());
        }

        world.adjust_param(Param::BubblerSounds, Nudge::Cycle);
        assert!(!world.config.bubbler_sfx_enabled);
        world.config.radio_volume = 0.9;
        world.adjust_param(Param::RadioVolume, Nudge::Up);
        assert_eq!(world.config.radio_volume, 1.0);
        world.adjust_param(Param::RadioVolume, Nudge::Cycle);
        assert_eq!(world.config.radio_volume, 0.0, "Enter wraps to silent");
        world.adjust_param(Param::EffectsVolume, Nudge::Down);
        assert!((world.config.sfx_volume - 0.5).abs() < 1e-6);
        assert_eq!(Param::EffectsVolume.value_text(&world.config), "50%");
    }

    #[test]
    fn heater_sync_prefers_the_config_file_when_present() {
        let mut world = World::with_seed(40, 12, 2);
        world.heater_setpoint_c = 23.0;
        world.config.target_temperature_c = 28.0;
        world.sync_heater(true);
        assert_eq!(world.heater_setpoint_c, 28.0);
        world.heater_setpoint_c = 22.0;
        world.sync_heater(false);
        assert_eq!(world.config.target_temperature_c, 22.0);
    }

    #[test]
    fn free_build_places_and_spawns_without_spending() {
        let mut world = World::with_seed(100, 30, 3);
        world.tank_points = 0.0;
        assert!(world.acquire("driftwood", true).is_err(), "can't afford it");
        let decor = world.decorations.len();
        world.acquire("driftwood", false).unwrap();
        assert_eq!(world.decorations.len(), decor + 1);
        let fish = world.fish.len();
        world.acquire("neon_tetra", false).unwrap();
        assert_eq!(world.fish.len(), fish + 1);
        let plants = world.plants.len();
        world.acquire("java_moss", false).unwrap();
        assert_eq!(world.plants.len(), plants + 1);
        assert_eq!(world.tank_points, 0.0);
    }

    #[test]
    fn hardscape_moves_and_comes_out() {
        let mut world = World::with_seed(80, 24, 4);
        world.decorations.clear();
        let id = world.place_decoration("rock", 10).unwrap();
        assert_eq!(world.move_decoration(id, 5), Some(15));
        // The 6-wide rock anchors 2 cells in, so it stops with its whole
        // sprite still behind the glass.
        assert_eq!(world.move_decoration(id, -100), Some(2));
        assert_eq!(world.move_decoration(id, 1_000), Some(76));
        assert_eq!(world.decorations[0].home_x, 76);
        assert!(world.remove_decoration(id).is_some());
        assert!(world.decorations.is_empty());
        assert_eq!(world.move_decoration(id, 1), None);
        assert_eq!(world.remove_decoration(id), None);
    }

    #[test]
    fn reloading_content_keeps_the_tank_running() {
        let mut world = World::with_seed(80, 24, 5);
        world.reload_content(ContentRegistry::default());
        for _ in 0..50 {
            world.step();
        }
        world.reload_content(ContentRegistry::builtin());
        assert!(world.notice().unwrap().starts_with("Reloaded content"));
        for _ in 0..50 {
            world.step();
        }
    }
}
