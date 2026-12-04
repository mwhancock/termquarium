//! Player-tunable simulation settings.
//!
//! Every rate is a multiplier on the built-in behaviour: `1.0` is normal, `0.0`
//! turns that process off, `2.0` doubles it. Every field falls back to its
//! default when missing, so a partial or older config file always loads.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::sim::chemistry::{HEATER_DEFAULT_C, HEATER_MAX_C, HEATER_MIN_C};

/// File name of the config inside termquarium's data directory.
const CONFIG_FILE_NAME: &str = "config.toml";

/// How the tank lights are driven.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LightingMode {
    /// Follow the tank's own 24-hour clock.
    #[default]
    Auto,
    /// Hold the lights fully on.
    Day,
    /// Hold the lights at a dim dawn/dusk.
    Dusk,
    /// Hold the lights off.
    Night,
}

impl LightingMode {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Day, Self::Dusk, Self::Night];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Day => "Day",
            Self::Dusk => "Dusk",
            Self::Night => "Night",
        }
    }

    /// The next (or previous) mode, wrapping around.
    pub fn cycle(self, forward: bool) -> Self {
        let i = Self::ALL.iter().position(|&m| m == self).unwrap_or(0) as i32;
        let n = Self::ALL.len() as i32;
        Self::ALL[(i + if forward { 1 } else { -1 }).rem_euclid(n) as usize]
    }
}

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
    /// Scales how much room schooling fish give each other (every species'
    /// separation radius). `0` lets them overlap freely.
    pub separation_scale: f32,
    /// Whether predator species hunt smaller fish.
    pub predation_enabled: bool,
    /// Most time simulated on start-up to catch up on time spent closed.
    /// `0` disables catch-up.
    pub offline_catchup_cap_hours: u64,
    /// What the heater holds the water at, in °C.
    pub target_temperature_c: f32,
    /// Follow the tank clock, or pin the lights to one phase.
    pub lighting_mode: LightingMode,
    /// Sandbox: the builder places and spawns without spending Tank Points.
    pub free_build: bool,
    /// Master switch for all sound. Off mutes both the effects and the radio
    /// (`m` in the radio tuner).
    pub audio_enabled: bool,
    /// Procedural sound effects for feeding, water changes and the like.
    pub sfx_enabled: bool,
    /// The soft bubble pops from aerators (needs `sfx_enabled` too).
    pub bubbler_sfx_enabled: bool,
    /// The radio is switched on: it resumes `last_radio_station_id` at start-up.
    pub radio_enabled: bool,
    /// Loudness of the sound effects, `0.0..=1.0`.
    pub sfx_volume: f32,
    /// Loudness of the radio, `0.0..=1.0`.
    pub radio_volume: f32,
    /// The station the radio dial was last tuned to and played.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_radio_station_id: Option<String>,
    /// Keep a compact tuner in the bottom panel (`d` in the radio tuner).
    #[serde(default)]
    pub tuner_docked: bool,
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
            separation_scale: 1.0,
            predation_enabled: true,
            offline_catchup_cap_hours: 24,
            target_temperature_c: HEATER_DEFAULT_C,
            lighting_mode: LightingMode::Auto,
            free_build: false,
            audio_enabled: true,
            sfx_enabled: true,
            bubbler_sfx_enabled: true,
            radio_enabled: false,
            sfx_volume: 0.6,
            radio_volume: 0.7,
            last_radio_station_id: None,
            tuner_docked: false,
        }
    }
}

/// Step between volume settings (ten steps from silent to full).
pub const VOLUME_STEP: f32 = 0.1;

/// `volume` nudged one [`VOLUME_STEP`] up or down, snapped to the step grid
/// and kept within `0.0..=1.0`.
pub fn step_volume(volume: f32, up: bool) -> f32 {
    let steps = (volume.clamp(0.0, 1.0) / VOLUME_STEP).round();
    let next = if up { steps + 1.0 } else { steps - 1.0 };
    (next * VOLUME_STEP).clamp(0.0, 1.0)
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
        let volume = |v: f32, default: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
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
            separation_scale: fix(self.separation_scale, d.separation_scale),
            target_temperature_c: if self.target_temperature_c.is_finite() {
                self.target_temperature_c.clamp(HEATER_MIN_C, HEATER_MAX_C)
            } else {
                d.target_temperature_c
            },
            sfx_volume: volume(self.sfx_volume, d.sfx_volume),
            radio_volume: volume(self.radio_volume, d.radio_volume),
            ..self
        }
    }

    /// [`Self::offline_catchup_cap_hours`] as a duration.
    pub fn offline_catchup_cap(&self) -> Duration {
        Duration::from_secs(self.offline_catchup_cap_hours.saturating_mul(3600))
    }

    /// Read the config at `path`. `Ok(None)` when there isn't one yet.
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        match fs::read_to_string(path) {
            Ok(text) => Self::from_toml_str(&text)
                .map(Some)
                .map_err(|err| format!("{}: {}", path.display(), err.message())),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("{}: {err}", path.display())),
        }
    }

    /// Write the config to `path`, via a temporary file so a failed write
    /// never leaves a half-written config behind.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        let text = format!(
            "# termquarium settings. Edited live from the builder (b → Parameters)\n\
             # and the radio tuner (r).\n\
             # Missing keys fall back to their defaults.\n{}",
            self.to_toml_string()
        );
        let written = fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, path));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
    }
}

/// Where the config lives: `$XDG_DATA_HOME/termquarium/config.toml`, falling
/// back to `~/.local/share/termquarium/config.toml`.
pub fn config_path() -> Option<PathBuf> {
    crate::content::data_dir().map(|dir| dir.join(CONFIG_FILE_NAME))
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
            separation_scale: 1.5,
            predation_enabled: false,
            offline_catchup_cap_hours: 72,
            target_temperature_c: 27.5,
            lighting_mode: LightingMode::Dusk,
            free_build: true,
            audio_enabled: false,
            sfx_enabled: false,
            bubbler_sfx_enabled: false,
            radio_enabled: true,
            sfx_volume: 0.3,
            radio_volume: 0.9,
            last_radio_station_id: Some("somafm_dronezone".into()),
            tuner_docked: true,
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
    fn lighting_mode_and_target_temperature_parse_and_clamp() {
        let config = SimulationConfig::from_toml_str(
            "lighting_mode = \"night\"\ntarget_temperature_c = 99.0\nfree_build = true\n",
        )
        .unwrap();
        assert_eq!(config.lighting_mode, LightingMode::Night);
        assert_eq!(config.target_temperature_c, HEATER_MAX_C);
        assert!(config.free_build);
        assert!(SimulationConfig::from_toml_str("lighting_mode = \"noon\"").is_err());
        assert_eq!(LightingMode::Night.cycle(true), LightingMode::Auto);
        assert_eq!(LightingMode::Auto.cycle(false), LightingMode::Night);
    }

    #[test]
    fn saves_and_loads_from_disk() {
        let dir = std::env::temp_dir().join(format!(
            "termquarium-config-test-{}-{}",
            std::process::id(),
            crate::sim::storage::unix_now()
        ));
        let path = dir.join("config.toml");
        assert_eq!(SimulationConfig::load(&path).unwrap(), None);
        let config = SimulationConfig {
            simulation_speed: 4.0,
            lighting_mode: LightingMode::Day,
            ..Default::default()
        };
        config.save(&path).unwrap();
        assert_eq!(SimulationConfig::load(&path).unwrap(), Some(config));
        std::fs::write(&path, "simulation_speed = \"fast\"").unwrap();
        assert!(SimulationConfig::load(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn older_files_get_audio_defaults_and_volumes_clamp() {
        let config = SimulationConfig::from_toml_str("simulation_speed = 2.0\n").unwrap();
        assert!(config.audio_enabled && config.sfx_enabled && config.bubbler_sfx_enabled);
        assert!(!config.radio_enabled);
        assert!(!config.tuner_docked);
        assert_eq!(config.last_radio_station_id, None);
        // No station yet: the key is left out rather than written empty.
        assert!(!config.to_toml_string().contains("last_radio_station_id"));

        let config =
            SimulationConfig::from_toml_str("sfx_volume = 3.0\nradio_volume = -1.0\n").unwrap();
        assert_eq!(config.sfx_volume, 1.0);
        assert_eq!(config.radio_volume, 0.0);
        let config = SimulationConfig::from_toml_str("sfx_volume = nan\n").unwrap();
        assert_eq!(config.sfx_volume, SimulationConfig::default().sfx_volume);
    }

    #[test]
    fn volume_steps_snap_and_stop_at_the_ends() {
        assert!((step_volume(0.5, true) - 0.6).abs() < 1e-6);
        assert!((step_volume(0.5, false) - 0.4).abs() < 1e-6);
        assert!((step_volume(0.33, true) - 0.4).abs() < 1e-6);
        assert_eq!(step_volume(1.0, true), 1.0);
        assert_eq!(step_volume(0.0, false), 0.0);
        let mut v = 0.0;
        for _ in 0..10 {
            v = step_volume(v, true);
        }
        assert_eq!(v, 1.0);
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
