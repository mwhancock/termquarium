//! Player-tunable simulation settings.
//!
//! Every rate is a multiplier on the built-in behaviour: `1.0` is normal, `0.0`
//! turns that process off, `2.0` doubles it. Every field falls back to its
//! default when missing, so a partial or older config file always loads.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Largest accepted multiplier. Anything above is clamped by [`SimulationConfig::sanitized`].
pub const MAX_MULTIPLIER: f32 = 100.0;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct SimulationConfig {
    /// How fast simulated time passes relative to real time.
    pub simulation_speed: f32,
    /// How quickly fish get hungry.
    pub hunger_decay: f32,
    /// How quickly uneaten food and fish waste foul the water.
    pub waste_growth: f32,
    /// How quickly algae spreads over glass and decorations.
    pub algae_growth: f32,
    /// How likely a stressed fish is to fall sick.
    pub sickness_chance: f32,
    /// How often mature pairs breed.
    pub breeding_rate: f32,
    /// Whether predator species hunt smaller fish.
    pub predation_enabled: bool,
    /// Most time simulated on start-up to catch up on time spent closed.
    /// `0` disables catch-up.
    pub offline_catchup_cap_hours: u64,
}

impl Default for SimulationConfig {
    fn default() -> Self {
        Self {
            simulation_speed: 1.0,
            hunger_decay: 1.0,
            waste_growth: 1.0,
            algae_growth: 1.0,
            sickness_chance: 1.0,
            breeding_rate: 1.0,
            predation_enabled: true,
            offline_catchup_cap_hours: 24,
        }
    }
}

impl SimulationConfig {
    /// Parse a config file. Missing fields take their defaults and
    /// out-of-range multipliers are clamped (see [`Self::sanitized`]).
    pub fn from_toml_str(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str::<Self>(text).map(Self::sanitized)
    }

    pub fn to_toml_string(&self) -> String {
        toml::to_string(self).expect("SimulationConfig contains only plain scalars")
    }

    /// Clamp every multiplier into `0.0..=MAX_MULTIPLIER`. A NaN or infinite
    /// value (possible in TOML as `nan`/`inf`) reverts to the default.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let fix = |v: f32, default: f32| {
            if v.is_finite() {
                v.clamp(0.0, MAX_MULTIPLIER)
            } else {
                default
            }
        };
        Self {
            simulation_speed: fix(self.simulation_speed, d.simulation_speed),
            hunger_decay: fix(self.hunger_decay, d.hunger_decay),
            waste_growth: fix(self.waste_growth, d.waste_growth),
            algae_growth: fix(self.algae_growth, d.algae_growth),
            sickness_chance: fix(self.sickness_chance, d.sickness_chance),
            breeding_rate: fix(self.breeding_rate, d.breeding_rate),
            ..self
        }
    }

    /// [`Self::offline_catchup_cap_hours`] as a duration.
    pub fn offline_catchup_cap(&self) -> Duration {
        Duration::from_secs(self.offline_catchup_cap_hours.saturating_mul(3600))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let config = SimulationConfig {
            simulation_speed: 2.5,
            hunger_decay: 0.5,
            waste_growth: 1.25,
            algae_growth: 0.0,
            sickness_chance: 0.1,
            breeding_rate: 3.0,
            predation_enabled: false,
            offline_catchup_cap_hours: 72,
        };
        let text = config.to_toml_string();
        assert!(
            text.contains("simulation_speed = 2.5"),
            "unexpected output:\n{text}"
        );
        assert_eq!(SimulationConfig::from_toml_str(&text).unwrap(), config);
    }

    #[test]
    fn default_round_trips() {
        let text = SimulationConfig::default().to_toml_string();
        assert_eq!(
            SimulationConfig::from_toml_str(&text).unwrap(),
            SimulationConfig::default()
        );
    }

    #[test]
    fn empty_file_is_default() {
        assert_eq!(
            SimulationConfig::from_toml_str("").unwrap(),
            SimulationConfig::default()
        );
    }

    #[test]
    fn partial_and_older_files_load() {
        // An older file: only some fields, plus one this version dropped.
        let text = "simulation_speed = 4.0\npredation_enabled = false\nlegacy_option = true\n";
        let config = SimulationConfig::from_toml_str(text).unwrap();
        assert_eq!(config.simulation_speed, 4.0);
        assert!(!config.predation_enabled);
        assert_eq!(config.breeding_rate, 1.0);
        assert_eq!(config.offline_catchup_cap_hours, 24);
    }

    #[test]
    fn wrong_types_are_errors() {
        let err = SimulationConfig::from_toml_str("simulation_speed = \"fast\"").unwrap_err();
        assert!(err.to_string().contains("simulation_speed"), "{err}");
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let text =
            "simulation_speed = -3.0\nhunger_decay = 1e9\nwaste_growth = nan\nalgae_growth = inf\n";
        let config = SimulationConfig::from_toml_str(text).unwrap();
        assert_eq!(config.simulation_speed, 0.0);
        assert_eq!(config.hunger_decay, MAX_MULTIPLIER);
        assert_eq!(config.waste_growth, 1.0);
        assert_eq!(config.algae_growth, 1.0);
    }

    #[test]
    fn catchup_cap_saturates() {
        let config = SimulationConfig {
            offline_catchup_cap_hours: u64::MAX,
            ..Default::default()
        };
        assert_eq!(config.offline_catchup_cap(), Duration::from_secs(u64::MAX));
        assert_eq!(
            SimulationConfig::default().offline_catchup_cap(),
            Duration::from_secs(24 * 3600)
        );
    }
}
