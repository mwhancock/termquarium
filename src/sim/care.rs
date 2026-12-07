//! Tank care: feeding, waste, water chemistry, medicine and removing the dead.
//!
//! Particles (food, waste, bubbles) live in water coordinates: `x` in
//! `0..width`, `y` in `0..water_rows` with row `water_rows - 1` resting on the
//! substrate. Settled food and waste foul the water each tick; a partial water
//! change (`w`) restores quality and siphons some of it away.
//!
//! The player drops one of four foods ([`FoodKind`]), each with its own
//! physics ([`food_props`]): flakes float briefly then drift down slowly,
//! wafers drop straight to the floor and are nibbled away over several bites,
//! bloodworms wriggle down through midwater and rot fast. Each creature eats
//! only the foods its species takes (see [`crate::sim::nutrition`]).

use std::ops::RangeInclusive;

use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::content::{FoodFit, FoodKind};
use crate::sim::World;
use crate::sim::entities::{Facing, valid_bounds};
use crate::sim::events::SoundEvent;
use crate::sim::nutrition::{appetite, meal_value};

/// Fish start looking for food above this hunger (0–100).
pub const FORAGE_HUNGER: f32 = 30.0;
/// How far, in cells, a hungry fish can spot food.
pub const FORAGE_RADIUS: f32 = 16.0;
/// A fish eats food once its anchor is this close to it.
const EAT_REACH: f32 = 1.2;
/// Hunger removed by one flake.
pub const FLAKE_NUTRITION: f32 = 12.0;
/// How much further, in cells, a fish will swim for its proper food than for
/// food it only tolerates.
const TOLERATED_FOOD_DETOUR: f32 = 10.0;

/// Most food particles allowed in the tank at once, so mashing `f` stays
/// bounded.
pub const MAX_FOOD: usize = 60;

/// How one kind of food behaves in the water.
#[derive(Debug, Clone, PartialEq)]
pub struct FoodProps {
    /// Particles dropped per feeding.
    pub per_feed: RangeInclusive<usize>,
    /// Seconds a particle floats at the surface before it starts to sink.
    pub float_secs: RangeInclusive<f32>,
    /// Sinking speed, in cells per second.
    pub sink_speed: f32,
    /// Peak horizontal drift while sinking, in cells per second.
    pub drift: f32,
    /// Bites before a particle is all eaten.
    pub bites: u8,
    /// Hunger removed by one bite.
    pub nutrition: f32,
    /// Seconds a settled particle lies on the substrate before it rots.
    pub rot_delay_secs: f32,
    /// Seconds a settled particle lasts before it has fully decomposed.
    pub decompose_secs: f32,
    /// Water quality lost per hour per rotting particle.
    pub rot_load_per_hour: f32,
    /// Ammonia released per point of `rot_load_per_hour`, relative to waste.
    pub ammonia_factor: f32,
    /// Glyphs a fresh particle is drawn with, one picked at random.
    pub glyphs: &'static [char],
    /// Glyph once most of it has been eaten, for food that takes several
    /// bites.
    pub nibbled_glyph: char,
}

const FLAKES: FoodProps = FoodProps {
    per_feed: 3..=5,
    float_secs: 4.0..=9.0,
    sink_speed: 0.3,
    drift: 0.5,
    bites: 1,
    nutrition: FLAKE_NUTRITION,
    rot_delay_secs: 90.0,
    decompose_secs: 1200.0,
    rot_load_per_hour: 2.0,
    ammonia_factor: 1.0,
    glyphs: &['.', '*'],
    nibbled_glyph: '.',
};

const WAFERS: FoodProps = FoodProps {
    per_feed: 1..=2,
    float_secs: 0.0..=0.0,
    sink_speed: 1.6,
    drift: 0.0,
    bites: 4,
    nutrition: 8.0,
    // Dissolves slowly: lasts a long while before it starts to rot.
    rot_delay_secs: 360.0,
    decompose_secs: 1800.0,
    rot_load_per_hour: 1.5,
    ammonia_factor: 1.0,
    glyphs: &['='],
    nibbled_glyph: '-',
};

const BLOODWORMS: FoodProps = FoodProps {
    per_feed: 3..=4,
    float_secs: 0.0..=1.0,
    sink_speed: 0.5,
    drift: 0.9,
    bites: 1,
    nutrition: 14.0,
    // Rich, so it rots quickly and fouls the water hard.
    rot_delay_secs: 45.0,
    decompose_secs: 900.0,
    rot_load_per_hour: 4.5,
    ammonia_factor: 2.0,
    glyphs: &['~', 's'],
    nibbled_glyph: '~',
};

const VEGGIE: FoodProps = FoodProps {
    per_feed: 1..=1,
    float_secs: 0.0..=0.0,
    sink_speed: 1.0,
    drift: 0.1,
    bites: 4,
    nutrition: 7.0,
    rot_delay_secs: 240.0,
    decompose_secs: 1500.0,
    rot_load_per_hour: 1.5,
    ammonia_factor: 0.8,
    glyphs: &['%'],
    nibbled_glyph: ',',
};

/// How `kind` behaves in the water.
pub fn food_props(kind: FoodKind) -> &'static FoodProps {
    match kind {
        FoodKind::Flakes => &FLAKES,
        FoodKind::Wafers => &WAFERS,
        FoodKind::Bloodworms => &BLOODWORMS,
        FoodKind::Veggie => &VEGGIE,
    }
}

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
/// Extra ammonia (ppm per hour) released by each uncollected corpse.
const CORPSE_AMMONIA_PER_HOUR: f32 = 0.5;
/// Ammonia (ppm) released per water-quality point of debris load.
const AMMONIA_PER_LOAD: f32 = 0.025;
/// Fraction of dissolved ammonia the biofilter bacteria convert to nitrate
/// per hour.
const BIOFILTER_PER_HOUR: f32 = 0.6;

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

/// A piece of food, floating, sinking or settled on the substrate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoodParticle {
    pub x: f32,
    pub y: f32,
    /// What it is. Saves from before food types were all flakes.
    #[serde(default)]
    pub kind: FoodKind,
    pub glyph: char,
    pub(crate) drift_phase: f32,
    /// Seconds left floating at the surface before it starts to sink.
    #[serde(default)]
    pub float_secs: f32,
    /// Bites left before it's all eaten.
    #[serde(default = "one_bite")]
    pub bites: u8,
    /// Seconds since it came to rest, or `None` while still sinking.
    pub settled_secs: Option<f32>,
}

fn one_bite() -> u8 {
    1
}

impl FoodParticle {
    /// A fresh particle of `kind` at `(x, y)`.
    pub fn new(kind: FoodKind, x: f32, y: f32, rng: &mut rand::rngs::SmallRng) -> Self {
        let props = food_props(kind);
        let glyph = props.glyphs[rng.random_range(0..props.glyphs.len())];
        let (lo, hi) = (*props.float_secs.start(), *props.float_secs.end());
        Self {
            x,
            y,
            kind,
            glyph,
            drift_phase: rng.random_range(0.0..std::f32::consts::TAU),
            float_secs: if hi > lo {
                rng.random_range(lo..=hi)
            } else {
                lo
            },
            bites: props.bites.max(1),
            settled_secs: None,
        }
    }

    pub fn props(&self) -> &'static FoodProps {
        food_props(self.kind)
    }

    pub fn is_rotting(&self) -> bool {
        self.settled_secs
            .is_some_and(|s| s >= self.props().rot_delay_secs)
    }

    /// Whether it has fully decomposed and should be removed.
    pub fn is_decomposed(&self) -> bool {
        self.settled_secs
            .is_some_and(|s| s >= self.props().decompose_secs)
    }

    /// Take one bite. Returns whether that was the last of it.
    pub fn take_bite(&mut self) -> bool {
        self.bites = self.bites.saturating_sub(1);
        let props = self.props();
        if self.bites > 0 && u16::from(self.bites) * 2 <= u16::from(props.bites) {
            self.glyph = props.nibbled_glyph;
        }
        self.bites == 0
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
    /// Drop a pinch of `kind` in at the surface. Returns how many pieces
    /// were added.
    pub fn feed(&mut self, kind: FoodKind) -> usize {
        if self.width == 0 || self.water_rows() == 0 {
            return 0;
        }
        let props = food_props(kind);
        let room = MAX_FOOD.saturating_sub(self.food.len());
        let count = self.rng.random_range(props.per_feed.clone()).min(room);
        if count == 0 {
            self.notify("Plenty of food in the tank already");
            return 0;
        }
        let max_x = (self.width - 1) as f32;
        // Food that floats lands on the surface; food that sinks at once is
        // dropped in a clump, so it lands near one spot.
        let surface_rows = (self.water_rows() as f32 * 0.15).min(1.0);
        let clump_x = self.rng.random_range(0.0..=max_x);
        for _ in 0..count {
            let x = if props.drift > 0.2 {
                self.rng.random_range(0.0..=max_x)
            } else {
                (clump_x + self.rng.random_range(-4.0..=4.0)).clamp(0.0, max_x)
            };
            let y = if *props.float_secs.end() > 0.0 {
                0.0
            } else {
                self.rng.random_range(0.0..=surface_rows)
            };
            let particle = FoodParticle::new(kind, x, y, &mut self.rng);
            self.food.push(particle);
        }
        let what = match (kind, count) {
            (FoodKind::Flakes, _) => format!("{count} pinches of flakes"),
            (FoodKind::Wafers, 1) => "a cory wafer".to_string(),
            (FoodKind::Wafers, _) => format!("{count} cory wafers"),
            (FoodKind::Bloodworms, _) => format!("{count} bloodworms"),
            (FoodKind::Veggie, 1) => "a veggie wafer".to_string(),
            (FoodKind::Veggie, _) => format!("{count} veggie wafers"),
        };
        self.notify(format!("Dropped {what}"));
        self.emit_sound(SoundEvent::FoodDrop);
        count
    }

    /// Partial water change: restore quality, dilute ammonia/nitrate, gently
    /// buffer pH back toward neutral, siphon some debris, and bubble.
    pub fn water_change(&mut self) {
        let before = self.water_quality;
        self.water_quality = (self.water_quality + WATER_CHANGE_AMOUNT).clamp(0.0, 100.0);
        self.ammonia = (self.ammonia * 0.60).clamp(0.0, 8.0);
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
        // The sudden change spooks skittish fish (see `sim::behavior`).
        self.startle_pending = true;
        let after = self.water_quality;
        self.notify(format!("Water change: quality {before:.0}% → {after:.0}%"));
        self.emit_sound(SoundEvent::WaterChange);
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
        self.emit_sound(SoundEvent::Medicine);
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
            self.emit_sound(SoundEvent::Net);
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

    /// Point each hungry fish at the food it most wants within sight: the
    /// nearest of its proper food, or food it only tolerates if that is a
    /// good deal closer.
    pub(super) fn assign_forage_targets(&mut self) {
        for fish in &mut self.fish {
            fish.forage_target = None;
            if !fish.is_alive() || fish.hunger <= FORAGE_HUNGER {
                continue;
            }
            let Some(def) = self.registry.species.get(&fish.species_id) else {
                continue;
            };
            fish.forage_target = self
                .food
                .iter()
                .filter_map(|f| {
                    let fit = appetite(def, f.kind, fish.hunger)?;
                    let d = (f.x - fish.x).hypot(f.y - fish.y);
                    let detour = if fit == FoodFit::Tolerated {
                        TOLERATED_FOOD_DETOUR
                    } else {
                        0.0
                    };
                    (d <= FORAGE_RADIUS).then_some((f, d + detour))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(f, _)| (f.x, f.y));
        }
    }

    /// Let foraging fish take a bite of any food within reach that they eat.
    pub(super) fn eat_food(&mut self) {
        let water_rows = self.water_rows();
        for fish in &mut self.fish {
            if !fish.is_alive() || fish.forage_target.is_none() {
                continue;
            }
            let Some(species) = self.registry.species.get(&fish.species_id) else {
                continue;
            };
            let (min_x, max_x, min_y, max_y) =
                valid_bounds(self.width, water_rows, Some(species), fish.life_stage);
            // The closest point the fish's anchor can reach to each piece.
            let bite = self.food.iter().enumerate().find_map(|(i, f)| {
                let cx = f.x.clamp(min_x, max_x);
                let cy = f.y.clamp(min_y, max_y);
                if (fish.x - cx).hypot(fish.y - cy) > EAT_REACH {
                    return None;
                }
                appetite(species, f.kind, fish.hunger).map(|fit| (i, fit))
            });
            if let Some((i, fit)) = bite {
                let kind = self.food[i].kind;
                let value = meal_value(self.food[i].props().nutrition, fit);
                if self.food[i].take_bite() {
                    self.food.swap_remove(i);
                }
                fish.eat(kind, fit, value);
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

        // Particles come to rest on the ground under them, not just the
        // flat floor, so they settle on mounds and in dips.
        let profile = self.terrain_profile();
        let ground =
            |x: f32| bottom - f32::from(profile.get(x.round() as usize).copied().unwrap_or(0));

        for food in &mut self.food {
            let props = food_props(food.kind);
            match &mut food.settled_secs {
                Some(secs) => *secs += dt,
                None if food.float_secs > 0.0 => {
                    // Bobbing on the surface film, spreading a little.
                    food.float_secs -= dt;
                    food.drift_phase = (food.drift_phase + dt * 0.9) % std::f32::consts::TAU;
                    food.x = (food.x + food.drift_phase.sin() * props.drift * 0.4 * dt)
                        .clamp(0.0, max_x);
                }
                None => {
                    food.drift_phase = (food.drift_phase + dt * 1.7) % std::f32::consts::TAU;
                    food.x = (food.x + food.drift_phase.sin() * props.drift * dt).clamp(0.0, max_x);
                    food.y += props.sink_speed * dt;
                    let rest = ground(food.x);
                    if food.y >= rest {
                        food.y = rest;
                        food.settled_secs = Some(0.0);
                    }
                }
            }
        }
        self.food.retain(|f| !f.is_decomposed());

        for waste in &mut self.waste {
            match &mut waste.settled_secs {
                Some(secs) => *secs += dt,
                None => {
                    waste.y += WASTE_SINK_SPEED * dt;
                    let rest = ground(waste.x);
                    if waste.y >= rest {
                        waste.y = rest;
                        waste.settled_secs = Some(0.0);
                    }
                }
            }
        }
        self.waste
            .retain(|w| w.settled_secs.is_none_or(|s| s < WASTE_DECOMPOSE_SECS));

        // Water chemistry: everything rotting on the bottom fouls the water
        // and releases ammonia; biofilter bacteria convert ammonia into nitrate.
        let hours = dt / 3600.0;
        let loss = self.debris_load_per_hour() * self.config.waste_growth * hours;
        if loss.is_finite() {
            self.water_quality = (self.water_quality - loss).clamp(0.0, 100.0);
        }
        self.cycle_nitrogen(hours, self.config.waste_growth);

        // Visual effects run in real time so they still play while paused.
        for bubble in &mut self.bubbles {
            bubble.phase += real_dt * 6.0;
            bubble.y -= BUBBLE_RISE_SPEED * real_dt;
            bubble.x = (bubble.x + bubble.phase.sin() * 0.6 * real_dt).clamp(0.0, max_x);
        }
        self.bubbles.retain(|b| b.y >= 0.0);
        self.ripple_secs = (self.ripple_secs - real_dt).max(0.0);
    }

    /// Run the nitrogen cycle for `hours`: rotting debris releases ammonia
    /// (scaled by `input`, normally `waste_growth`), and the biofilter
    /// bacteria nitrify it into nitrate. Nitrification decays exponentially,
    /// so a long catch-up step can't overshoot below zero.
    pub(super) fn cycle_nitrogen(&mut self, hours: f32, input: f32) {
        if !hours.is_finite() || hours <= 0.0 || !input.is_finite() {
            return;
        }
        let input = input.max(0.0);
        let ammonia_in = self.ammonia_load_per_hour() * input * hours;
        let nitrified = self.ammonia * (1.0 - (-BIOFILTER_PER_HOUR * hours).exp());
        let nitrate_in = nitrified * 6.0 + self.debris_load_per_hour() * 0.12 * input * hours;
        let ammonia = self.ammonia + ammonia_in - nitrified;
        let nitrate = self.nitrate + nitrate_in;
        if ammonia.is_finite() {
            self.ammonia = ammonia.clamp(0.0, 8.0);
        }
        if nitrate.is_finite() {
            self.nitrate = nitrate.clamp(0.0, 80.0);
        }
    }

    /// Water quality lost per hour (before `waste_growth`) from rotting food,
    /// settled waste and uncollected corpses.
    pub fn debris_load_per_hour(&self) -> f32 {
        let rotting_food: f32 = self
            .food
            .iter()
            .filter(|f| f.is_rotting())
            .map(|f| f.props().rot_load_per_hour)
            .sum();
        rotting_food
            + self.settled_waste_count() * WASTE_LOAD_PER_HOUR
            + self.corpse_count() * CORPSE_LOAD_PER_HOUR
    }

    /// Ammonia (ppm) released per hour (before `waste_growth`) by rotting
    /// food, settled waste and uncollected corpses. Rich food like
    /// bloodworms releases more for its load, and a corpse spikes it.
    pub fn ammonia_load_per_hour(&self) -> f32 {
        let rotting_food: f32 = self
            .food
            .iter()
            .filter(|f| f.is_rotting())
            .map(|f| f.props().rot_load_per_hour * f.props().ammonia_factor)
            .sum();
        let corpses = self.corpse_count();
        (rotting_food
            + self.settled_waste_count() * WASTE_LOAD_PER_HOUR
            + corpses * CORPSE_LOAD_PER_HOUR)
            * AMMONIA_PER_LOAD
            + corpses * CORPSE_AMMONIA_PER_HOUR
    }

    fn settled_waste_count(&self) -> f32 {
        self.waste
            .iter()
            .filter(|w| w.settled_secs.is_some())
            .count() as f32
    }

    fn corpse_count(&self) -> f32 {
        self.fish.iter().filter(|f| !f.is_alive()).count() as f32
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
        let added = world.feed(crate::content::FoodKind::Flakes);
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
        assert!(world.food.iter().all(FoodParticle::is_rotting));
    }

    /// A tank with nothing but one adult of `species`, at `hunger`.
    fn solo(species: &str, hunger: f32) -> World {
        let mut world = world(21);
        world.fish.clear();
        world.invertebrates.clear();
        world.spawn_fish(
            species,
            crate::sim::entities::LifeStage::Adult,
            Default::default(),
        );
        world.fish[0].hunger = hunger;
        world
    }

    #[test]
    fn each_food_moves_through_the_water_its_own_way() {
        let mut world = world(20);
        world.invertebrates.clear();
        satiate(&mut world);
        let bottom = (world.water_rows() - 1) as f32;

        // Flakes float at the surface for a few seconds before sinking.
        world.feed(FoodKind::Flakes);
        assert!(world.food.iter().all(|f| f.y == 0.0 && f.float_secs > 0.0));
        for _ in 0..30 {
            world.step();
        }
        assert!(world.food.iter().all(|f| f.y == 0.0), "flakes sank at once");

        // Wafers drop straight down, fast, without drifting.
        world.food.clear();
        world.feed(FoodKind::Wafers);
        let start: Vec<f32> = world.food.iter().map(|f| f.x).collect();
        assert!((1..=2).contains(&start.len()));
        let secs_to_floor = bottom / food_props(FoodKind::Wafers).sink_speed;
        for _ in 0..((secs_to_floor + 1.0) * 10.0) as u32 {
            world.step();
        }
        assert!(world.food.iter().all(|f| f.settled_secs.is_some()));
        for (f, x) in world.food.iter().zip(start) {
            assert_eq!(f.x, x, "wafers sink straight down");
            assert_eq!(f.bites, food_props(FoodKind::Wafers).bites);
        }

        // Flakes in the same time have barely left the top of the tank.
        world.food.clear();
        world.feed(FoodKind::Flakes);
        for _ in 0..((secs_to_floor + 1.0) * 10.0) as u32 {
            world.step();
        }
        assert!(world.food.iter().all(|f| f.y < bottom * 0.5));

        // Bloodworms wander sideways as they sink through midwater.
        world.food.clear();
        world.feed(FoodKind::Bloodworms);
        let start: Vec<f32> = world.food.iter().map(|f| f.x).collect();
        for _ in 0..60 {
            world.step();
        }
        assert!(
            world
                .food
                .iter()
                .zip(start)
                .any(|(f, x)| (f.x - x).abs() > 0.1)
        );
        assert!(world.food.iter().all(|f| f.y > 0.0 && f.y < bottom));
    }

    #[test]
    fn fish_go_for_their_own_food() {
        // A peckish cory heads for a wafer, not a nearer flake...
        let mut world = solo("corydoras_catfish", 40.0);
        let (x, y) = (world.fish[0].x, world.fish[0].y);
        let mut flake = FoodParticle::new(FoodKind::Flakes, x + 2.0, y, &mut world.rng);
        flake.float_secs = 0.0;
        let wafer = FoodParticle::new(FoodKind::Wafers, x + 6.0, y, &mut world.rng);
        world.food = vec![flake, wafer];
        world.assign_forage_targets();
        assert_eq!(world.fish[0].forage_target, Some((x + 6.0, y)));

        // ...and a neon ignores a wafer altogether until it's really hungry.
        let mut world = solo("neon_tetra", 40.0);
        let (x, y) = (world.fish[0].x, world.fish[0].y);
        let wafer = FoodParticle::new(FoodKind::Wafers, x + 2.0, y, &mut world.rng);
        world.food = vec![wafer];
        world.assign_forage_targets();
        assert_eq!(world.fish[0].forage_target, None);
        world.fish[0].hunger = 90.0;
        world.assign_forage_targets();
        assert!(world.fish[0].forage_target.is_some());
    }

    #[test]
    fn wafers_take_several_bites_and_tolerated_food_feeds_less() {
        let mut world = solo("corydoras_catfish", 90.0);
        let (x, y) = (world.fish[0].x, world.fish[0].y);
        world.food = vec![FoodParticle::new(FoodKind::Wafers, x, y, &mut world.rng)];
        world.assign_forage_targets();
        world.eat_food();
        assert_eq!(world.food.len(), 1, "one bite shouldn't finish a wafer");
        assert_eq!(world.food[0].bites, food_props(FoodKind::Wafers).bites - 1);
        let staple_relief = 90.0 - world.fish[0].hunger;
        assert_eq!(staple_relief, food_props(FoodKind::Wafers).nutrition);
        assert_eq!(world.fish[0].diet.staple, 1.0);

        let mut world = solo("neon_tetra", 90.0);
        let (x, y) = (world.fish[0].x, world.fish[0].y);
        world.food = vec![FoodParticle::new(FoodKind::Wafers, x, y, &mut world.rng)];
        world.assign_forage_targets();
        world.eat_food();
        let tolerated_relief = 90.0 - world.fish[0].hunger;
        assert!(tolerated_relief < staple_relief);
        assert_eq!(world.fish[0].diet.tolerated, 1.0);
    }

    #[test]
    fn bloodworms_condition_fish_but_rot_fast_and_foul_the_water() {
        let mut world = solo("angelfish", 60.0);
        let (x, y) = (world.fish[0].x, world.fish[0].y);
        world.food = vec![FoodParticle::new(
            FoodKind::Bloodworms,
            x,
            y,
            &mut world.rng,
        )];
        world.assign_forage_targets();
        world.eat_food();
        assert!(world.food.is_empty());
        assert!(world.fish[0].diet.conditioning > 0.0);
        assert_eq!(world.fish[0].diet.supplement, 1.0);

        // Left uneaten on the floor, worms rot sooner than flakes and
        // release more ammonia while they do.
        let worm = food_props(FoodKind::Bloodworms);
        let flake = food_props(FoodKind::Flakes);
        assert!(worm.rot_delay_secs < flake.rot_delay_secs);
        let rotting = |kind| {
            let mut w = solo("angelfish", 0.0);
            w.fish.clear();
            for i in 0..10 {
                let mut p = FoodParticle::new(kind, i as f32, 0.0, &mut w.rng);
                p.settled_secs = Some(10_000.0);
                p.y = (w.water_rows() - 1) as f32;
                w.food.push(p);
            }
            (w.debris_load_per_hour(), w.ammonia_load_per_hour())
        };
        let (worm_load, worm_nh3) = rotting(FoodKind::Bloodworms);
        let (flake_load, flake_nh3) = rotting(FoodKind::Flakes);
        assert!(worm_load > 2.0 * flake_load);
        assert!(worm_nh3 > 3.0 * flake_nh3);
    }

    #[test]
    fn corpses_spike_ammonia_and_water_changes_clear_it() {
        let mut world = world(22);
        world.invertebrates.clear();
        world.ammonia = 0.0;
        let before = world.ammonia_load_per_hour();
        world.fish[0].die(DeathCause::Illness);
        assert!(world.ammonia_load_per_hour() >= before + CORPSE_AMMONIA_PER_HOUR);

        world.ammonia = 2.0;
        world.water_change();
        assert!(world.ammonia < 1.25, "ammonia {}", world.ammonia);
    }

    #[test]
    fn feeding_is_capped() {
        let mut world = world(2);
        for _ in 0..100 {
            world.feed(crate::content::FoodKind::Flakes);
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
        world.feed(crate::content::FoodKind::Flakes);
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
        world.feed(crate::content::FoodKind::Flakes);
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
        finite(world.temperature_c, "temperature");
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
                    world.feed(crate::content::FoodKind::Flakes);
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
