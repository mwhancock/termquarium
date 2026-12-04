//! The tank lights' daily cycle, which sets when each species is awake (see
//! [`ActivityCycle`]).
//!
//! The tank keeps its own 24-hour clock in simulation time. The lights come
//! on at [`LIGHTS_ON_HOUR`] and go off at [`LIGHTS_OFF_HOUR`], with a dim
//! [`LightPhase::Dusk`] for [`TWILIGHT_HOURS`] either side; the rest of the
//! time it is dark.

use crate::content::ActivityCycle;
use crate::sim::World;
use crate::sim::config::LightingMode;

/// Seconds in a day.
pub const DAY_SECS: f32 = 24.0 * 3600.0;
/// Hour (0–24) the lights come fully on...
pub const LIGHTS_ON_HOUR: f32 = 8.0;
/// ...and go off.
pub const LIGHTS_OFF_HOUR: f32 = 20.0;
/// Hours of dim twilight before lights-on and after lights-off.
pub const TWILIGHT_HOURS: f32 = 1.5;
/// Where a new tank's clock starts: mid-morning, lights on.
pub const START_CLOCK_SECS: f32 = 10.0 * 3600.0;

/// How bright the tank is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightPhase {
    Day,
    /// Dawn or dusk.
    Dusk,
    Night,
}

impl LightPhase {
    /// The phase at `clock_secs` into the day.
    pub fn at(clock_secs: f32) -> Self {
        let hour = clock_secs.rem_euclid(DAY_SECS) / 3600.0;
        if (LIGHTS_ON_HOUR..LIGHTS_OFF_HOUR).contains(&hour) {
            Self::Day
        } else if (LIGHTS_ON_HOUR - TWILIGHT_HOURS..LIGHTS_ON_HOUR).contains(&hour)
            || (LIGHTS_OFF_HOUR..LIGHTS_OFF_HOUR + TWILIGHT_HOURS).contains(&hour)
        {
            Self::Dusk
        } else {
            Self::Night
        }
    }
}

/// How bright the lights are at `clock_secs` into the day, from `0.0` (off)
/// to `1.0` (fully on), ramping smoothly through each twilight.
pub fn daylight_at(clock_secs: f32) -> f32 {
    let hour = clock_secs.rem_euclid(DAY_SECS) / 3600.0;
    let ramp = |from: f32| ((hour - from) / TWILIGHT_HOURS).clamp(0.0, 1.0);
    if hour < 12.0 {
        ramp(LIGHTS_ON_HOUR - TWILIGHT_HOURS)
    } else {
        1.0 - ramp(LIGHTS_OFF_HOUR)
    }
}

/// How awake (`0.0`–`1.0`) a species with this cycle is in `phase`.
pub fn activity_level(cycle: ActivityCycle, phase: LightPhase) -> f32 {
    use ActivityCycle as C;
    use LightPhase as L;
    match (cycle, phase) {
        (C::Cathemeral, _) => 1.0,
        (C::Diurnal, L::Day) => 1.0,
        (C::Diurnal, L::Dusk) => 0.6,
        (C::Diurnal, L::Night) => 0.15,
        (C::Nocturnal, L::Day) => 0.1,
        (C::Nocturnal, L::Dusk) => 0.8,
        (C::Nocturnal, L::Night) => 1.0,
        (C::Crepuscular, L::Dusk) => 1.0,
        (C::Crepuscular, _) => 0.6,
    }
}

impl World {
    /// How bright the tank is right now: the clock's phase, unless the
    /// lighting is pinned to one (see [`LightingMode`]).
    pub fn light_phase(&self) -> LightPhase {
        match self.config.lighting_mode {
            LightingMode::Auto => LightPhase::at(self.clock_secs),
            LightingMode::Day => LightPhase::Day,
            LightingMode::Dusk => LightPhase::Dusk,
            LightingMode::Night => LightPhase::Night,
        }
    }

    /// How bright the lights are, `0.0` (off) to `1.0` (fully on). Follows
    /// the clock smoothly in [`LightingMode::Auto`].
    pub fn daylight(&self) -> f32 {
        match self.config.lighting_mode {
            LightingMode::Auto => daylight_at(self.clock_secs),
            LightingMode::Day => 1.0,
            LightingMode::Dusk => 0.5,
            LightingMode::Night => 0.0,
        }
    }

    /// The tank clock as `(hour, minute)`.
    pub fn clock_hm(&self) -> (u32, u32) {
        let secs = self.clock_secs.rem_euclid(DAY_SECS) as u32;
        (secs / 3600, secs / 60 % 60)
    }

    /// Run the tank clock forward by `dt` sim seconds.
    pub(super) fn advance_clock(&mut self, dt: f32) {
        if dt.is_finite() && dt > 0.0 {
            self.clock_secs = (self.clock_secs + dt).rem_euclid(DAY_SECS);
        }
        if !self.clock_secs.is_finite() {
            self.clock_secs = START_CLOCK_SECS;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases_follow_the_clock() {
        let at = |h: f32| LightPhase::at(h * 3600.0);
        assert_eq!(at(12.0), LightPhase::Day);
        assert_eq!(at(7.0), LightPhase::Dusk);
        assert_eq!(at(21.0), LightPhase::Dusk);
        assert_eq!(at(23.0), LightPhase::Night);
        assert_eq!(at(3.0), LightPhase::Night);
        assert_eq!(at(36.0), LightPhase::Day, "wraps around midnight");
        assert_eq!(LightPhase::at(START_CLOCK_SECS), LightPhase::Day);
    }

    #[test]
    fn nocturnal_and_diurnal_species_swap_shifts() {
        use ActivityCycle::*;
        assert!(activity_level(Nocturnal, LightPhase::Day) < 0.3);
        assert!(activity_level(Nocturnal, LightPhase::Night) > 0.9);
        assert!(activity_level(Diurnal, LightPhase::Night) < 0.3);
        assert!(
            activity_level(Crepuscular, LightPhase::Dusk)
                > activity_level(Crepuscular, LightPhase::Day)
        );
        assert_eq!(activity_level(Cathemeral, LightPhase::Night), 1.0);
    }

    #[test]
    fn daylight_ramps_through_twilight() {
        let at = |h: f32| daylight_at(h * 3600.0);
        assert_eq!(at(12.0), 1.0);
        assert_eq!(at(2.0), 0.0);
        assert_eq!(at(23.0), 0.0);
        let dawn = at(LIGHTS_ON_HOUR - TWILIGHT_HOURS / 2.0);
        assert!(dawn > 0.3 && dawn < 0.7, "dawn={dawn}");
        let dusk = at(LIGHTS_OFF_HOUR + TWILIGHT_HOURS / 2.0);
        assert!(dusk > 0.3 && dusk < 0.7, "dusk={dusk}");
    }

    #[test]
    fn manual_lighting_overrides_the_clock() {
        let mut world = World::with_seed(40, 12, 2);
        world.clock_secs = 12.0 * 3600.0;
        assert_eq!(world.light_phase(), LightPhase::Day);
        world.config.lighting_mode = LightingMode::Night;
        assert_eq!(world.light_phase(), LightPhase::Night);
        assert_eq!(world.daylight(), 0.0);
        world.config.lighting_mode = LightingMode::Dusk;
        assert_eq!(world.light_phase(), LightPhase::Dusk);
        world.config.lighting_mode = LightingMode::Auto;
        world.clock_secs = 2.0 * 3600.0;
        assert_eq!(world.light_phase(), LightPhase::Night);
    }

    #[test]
    fn the_clock_wraps_and_survives_garbage() {
        let mut world = World::with_seed(40, 12, 1);
        world.clock_secs = DAY_SECS - 10.0;
        world.advance_clock(20.0);
        assert!((world.clock_secs - 10.0).abs() < 0.01);
        world.clock_secs = f32::NAN;
        world.advance_clock(1.0);
        assert_eq!(world.clock_secs, START_CLOCK_SECS);
    }
}
