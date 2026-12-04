//! Diet and nutrition: what each fish has been eating lately, and what that
//! does to it.
//!
//! Every meal is sorted by how well it suits the species (see
//! [`FishSpeciesDef::food_fit`]) and logged in a [`DietLog`] whose counts fade
//! over [`DIET_MEMORY_HOURS`]. From that log each fish earns a
//! *nutrition variety* score (0–100): highest for a diet of mostly staples
//! with the odd supplement, middling for staples alone, and low for a fish
//! living on food it only tolerates, or on nothing but treats.
//!
//! Variety feeds back into the fish: a well-fed fish keeps its colours bright
//! and breeds readily, while a poorly fed one fades, grows more slowly and
//! loses health. Protein treats (bloodworms) also *condition* a fish for
//! breeding for a few hours.

use serde::{Deserialize, Serialize};

use crate::content::{FishSpeciesDef, FoodFit, FoodKind};
use crate::sim::entities::Fish;

/// Hours over which recent meals fade from a fish's diet log.
pub const DIET_MEMORY_HOURS: f32 = 8.0;
/// Nutrition variety a newly bought or hatched fish starts with.
pub const DEFAULT_VARIETY: f32 = 70.0;
/// Fewer recent meals than this are too few to judge a diet by.
const MIN_MEALS_TO_JUDGE: f32 = 0.5;
/// How fast nutrition variety moves toward what the recent diet earns, in
/// points per hour.
const VARIETY_ADJUST_PER_HOUR: f32 = 40.0;
/// Share of supplements in a balanced diet.
const SUPPLEMENT_SHARE: std::ops::RangeInclusive<f32> = 0.08..=0.4;
/// Breeding conditioning gained per protein treat (0–100 scale).
const CONDITIONING_PER_TREAT: f32 = 20.0;
/// Breeding conditioning lost per hour.
const CONDITIONING_FADE_PER_HOUR: f32 = 8.0;
/// Below this variety a fish loses health instead of recovering it.
pub const POOR_DIET_VARIETY: f32 = 40.0;
/// Health lost per hour by a fish on the worst possible diet.
const POOR_DIET_DRAIN_PER_HOUR: f32 = 1.5;
/// Hunger relief from a tolerated food, as a fraction of the food's value.
const TOLERATED_NUTRITION: f32 = 0.6;

/// A fish's recent meals, by how well they suited it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DietLog {
    /// Recent staple meals, fading over [`DIET_MEMORY_HOURS`].
    pub staple: f32,
    /// Recent supplement meals.
    pub supplement: f32,
    /// Recent meals of food it only tolerates.
    pub tolerated: f32,
    /// Breeding condition from protein treats, `0.0..=100.0`.
    pub conditioning: f32,
}

impl DietLog {
    /// Log one meal of `kind`, which suits the fish as `fit`.
    pub fn record(&mut self, kind: FoodKind, fit: FoodFit) {
        match fit {
            FoodFit::Staple => self.staple += 1.0,
            FoodFit::Supplement => self.supplement += 1.0,
            FoodFit::Tolerated => self.tolerated += 1.0,
        }
        if kind.is_protein() {
            self.conditioning = (self.conditioning + CONDITIONING_PER_TREAT).min(100.0);
        }
    }

    /// Log grazing `amount` units of tank algae (one unit is a full patch),
    /// which suits the fish as `fit`.
    pub fn record_grazing(&mut self, fit: FoodFit, amount: f32) {
        let meals = amount.max(0.0);
        match fit {
            FoodFit::Staple => self.staple += meals,
            FoodFit::Supplement => self.supplement += meals,
            FoodFit::Tolerated => self.tolerated += meals,
        }
    }

    /// Fade the log by `hours`.
    pub fn fade(&mut self, hours: f32) {
        if hours <= 0.0 || !hours.is_finite() {
            return;
        }
        let keep = (-hours / DIET_MEMORY_HOURS).exp();
        self.staple *= keep;
        self.supplement *= keep;
        self.tolerated *= keep;
        self.conditioning = (self.conditioning - CONDITIONING_FADE_PER_HOUR * hours).max(0.0);
    }

    /// Recent meals of every kind.
    pub fn meals(&self) -> f32 {
        self.staple + self.supplement + self.tolerated
    }

    /// The nutrition variety (0–100) this recent diet earns, or `None` if
    /// the fish has eaten too little lately to judge.
    ///
    /// Mostly staples with some supplements scores 100; staples alone about
    /// 80; only tolerated food, or only treats, under 20.
    pub fn earned_variety(&self) -> Option<f32> {
        let total = self.meals();
        if total < MIN_MEALS_TO_JUDGE || !total.is_finite() {
            return None;
        }
        let staple = self.staple / total;
        let supplement = self.supplement / total;
        let staple_score = (staple / 0.6).min(1.0);
        let (lo, hi) = (*SUPPLEMENT_SHARE.start(), *SUPPLEMENT_SHARE.end());
        let supplement_score = if supplement < lo {
            0.5 + 0.5 * supplement / lo
        } else if supplement <= hi {
            1.0
        } else {
            1.0 - 0.6 * (supplement - hi) / (1.0 - hi)
        };
        Some((100.0 * (0.65 * staple_score + 0.35 * supplement_score)).clamp(0.0, 100.0))
    }
}

/// How much a fish wants `kind` at `hunger`, or `None` if it won't eat it
/// now. Food it only tolerates is eaten once it is properly hungry.
pub fn appetite(def: &FishSpeciesDef, kind: FoodKind, hunger: f32) -> Option<FoodFit> {
    match def.food_fit(kind)? {
        FoodFit::Tolerated if hunger <= TOLERATE_HUNGER => None,
        fit => Some(fit),
    }
}

/// Above this hunger a creature eats food it only tolerates.
pub const TOLERATE_HUNGER: f32 = 55.0;

/// Hunger removed by one bite of food worth `value` that suits the eater as
/// `fit`.
pub fn meal_value(value: f32, fit: FoodFit) -> f32 {
    match fit {
        FoodFit::Staple | FoodFit::Supplement => value,
        FoodFit::Tolerated => value * TOLERATED_NUTRITION,
    }
}

impl Fish {
    /// Eat one bite of `kind`, worth `hunger_relief`, which suits this fish
    /// as `fit`.
    pub fn eat(&mut self, kind: FoodKind, fit: FoodFit, hunger_relief: f32) {
        self.hunger = (self.hunger - hunger_relief.max(0.0)).max(0.0);
        self.starving_secs = 0.0;
        self.forage_target = None;
        self.diet.record(kind, fit);
    }

    /// Fade the diet log and move nutrition variety toward what the recent
    /// diet earns, over `hours`.
    pub(super) fn digest(&mut self, hours: f32) {
        if hours <= 0.0 || !hours.is_finite() {
            return;
        }
        self.diet.fade(hours);
        if let Some(target) = self.diet.earned_variety() {
            let step = VARIETY_ADJUST_PER_HOUR * hours;
            let delta = (target - self.nutrition_variety).clamp(-step, step);
            self.nutrition_variety = (self.nutrition_variety + delta).clamp(0.0, 100.0);
        }
    }

    /// Health lost per hour to a poor diet (`0.0` on a decent one).
    pub fn poor_diet_drain_per_hour(&self) -> f32 {
        let shortfall = (POOR_DIET_VARIETY - self.nutrition_variety).max(0.0) / POOR_DIET_VARIETY;
        POOR_DIET_DRAIN_PER_HOUR * shortfall
    }

    /// Breeding-rate multiplier: about `1.0` for a decently fed, calm fish,
    /// up to `2.5` for one conditioned on protein, and down toward `0.1` for
    /// a stressed or poorly fed one.
    pub fn fertility(&self) -> f32 {
        let fed = 0.3 + 0.7 * (self.nutrition_variety / DEFAULT_VARIETY).clamp(0.0, 1.0);
        let conditioned = 1.0 + 1.5 * (self.diet.conditioning / 100.0).clamp(0.0, 1.0);
        let calm = (1.0 - self.stress / 100.0).clamp(0.1, 1.0);
        fed * conditioned * calm
    }

    /// Whether protein treats have this fish in breeding condition.
    pub fn is_conditioned(&self) -> bool {
        self.diet.conditioning >= 20.0
    }

    /// How vivid its colours are: `1.0` is the species' normal colouring,
    /// lower is faded (poor diet, stress) and up to `1.25` is extra vivid
    /// (conditioned on protein).
    pub fn vibrancy(&self) -> f32 {
        let fed = ((self.nutrition_variety - 15.0) / 55.0).clamp(0.0, 1.0);
        let stress = (self.stress - 30.0).max(0.0) / 70.0 * 0.6;
        let glow = 0.25 * (self.diet.conditioning / 100.0).clamp(0.0, 1.0);
        let base = (fed - stress).clamp(0.0, 1.0);
        // The glow only shows on a fish that's otherwise in good shape.
        if base >= 0.95 {
            (base + glow).min(1.25)
        } else {
            base
        }
    }

    /// Fraction (`0.4..=1.0`) of the normal rate at which a growing fish
    /// matures on its current diet.
    pub fn growth_rate(&self) -> f32 {
        (0.4 + 0.6 * self.nutrition_variety / 55.0).clamp(0.4, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::World;
    use crate::sim::entities::LifeStage;

    fn log(staple: f32, supplement: f32, tolerated: f32) -> DietLog {
        DietLog {
            staple,
            supplement,
            tolerated,
            conditioning: 0.0,
        }
    }

    #[test]
    fn balanced_diet_beats_staples_alone_beats_junk() {
        let balanced = log(8.0, 2.0, 0.0).earned_variety().unwrap();
        let staples = log(10.0, 0.0, 0.0).earned_variety().unwrap();
        let tolerated = log(0.0, 0.0, 10.0).earned_variety().unwrap();
        let treats = log(0.0, 10.0, 0.0).earned_variety().unwrap();
        assert!(balanced >= 99.0, "balanced = {balanced}");
        assert!((75.0..90.0).contains(&staples), "staples only = {staples}");
        assert!(tolerated < 25.0, "tolerated only = {tolerated}");
        assert!(treats < 25.0, "treats only = {treats}");
        assert_eq!(log(0.2, 0.1, 0.0).earned_variety(), None);
    }

    #[test]
    fn diet_fades_and_protein_conditions() {
        let mut diet = DietLog::default();
        diet.record(FoodKind::Bloodworms, FoodFit::Supplement);
        diet.record(FoodKind::Bloodworms, FoodFit::Supplement);
        assert_eq!(diet.conditioning, 2.0 * CONDITIONING_PER_TREAT);
        diet.fade(DIET_MEMORY_HOURS);
        assert!((diet.supplement - 2.0 / std::f32::consts::E).abs() < 1e-4);
        diet.fade(100.0);
        assert_eq!(diet.conditioning, 0.0);
        diet.fade(f32::NAN);
        assert!(diet.meals().is_finite());
    }

    #[test]
    fn tolerated_food_waits_for_real_hunger() {
        let reg = ContentRegistry::builtin();
        let neon = reg.species.get("neon_tetra").unwrap();
        let cory = reg.species.get("corydoras_catfish").unwrap();
        assert_eq!(
            appetite(neon, FoodKind::Flakes, 35.0),
            Some(FoodFit::Staple)
        );
        assert_eq!(appetite(neon, FoodKind::Wafers, 35.0), None);
        assert_eq!(
            appetite(neon, FoodKind::Wafers, 80.0),
            Some(FoodFit::Tolerated)
        );
        assert_eq!(
            appetite(cory, FoodKind::Wafers, 35.0),
            Some(FoodFit::Staple)
        );
        assert_eq!(
            appetite(cory, FoodKind::Bloodworms, 35.0),
            Some(FoodFit::Supplement)
        );
        assert!(meal_value(10.0, FoodFit::Tolerated) < meal_value(10.0, FoodFit::Staple));
    }

    /// One adult (or fry) of `species` alone in a tank, kept hungry enough
    /// to eat whatever it's given.
    fn solo(species: &str, stage: LifeStage) -> World {
        let mut world = World::with_seed(80, 24, 50);
        world.fish.clear();
        world.invertebrates.clear();
        world.spawn_fish(species, stage, Default::default());
        world
    }

    /// Feed fish 0 one bite of `kind` every sim hour for `hours`, keeping
    /// the water clean so only the diet matters.
    fn feed_hourly(world: &mut World, kinds: &[FoodKind], hours: u32) {
        let def = world
            .registry
            .species
            .get(&world.fish[0].species_id)
            .unwrap()
            .clone();
        for h in 0..hours {
            let kind = kinds[h as usize % kinds.len()];
            let fish = &mut world.fish[0];
            fish.hunger = 90.0;
            let fit = def.food_fit(kind).expect("it eats this");
            fish.eat(kind, fit, meal_value(10.0, fit));
            fish.hunger = 30.0;
            for _ in 0..36_000 / 10 {
                world.step();
            }
            world.water_quality = 100.0;
            world.ammonia = 0.0;
            world.fish[0].hunger = world.fish[0].hunger.min(40.0);
        }
    }

    #[test]
    fn a_varied_diet_brightens_and_conditions_a_fish() {
        let mut world = solo("angelfish", LifeStage::Adult);
        world.config.simulation_speed = 10.0;
        let menu = [
            FoodKind::Flakes,
            FoodKind::Flakes,
            FoodKind::Flakes,
            FoodKind::Bloodworms,
        ];
        feed_hourly(&mut world, &menu, 16);
        let fish = &mut world.fish[0];
        assert!(
            fish.nutrition_variety > 90.0,
            "variety {}",
            fish.nutrition_variety
        );
        assert!(fish.vibrancy() >= 1.0, "vibrancy {}", fish.vibrancy());
        // Fresh from a treat, it's in breeding condition and glowing.
        fish.hunger = 60.0;
        fish.eat(FoodKind::Bloodworms, FoodFit::Supplement, 10.0);
        assert!(fish.is_conditioned());
        assert!(fish.vibrancy() > 1.0, "vibrancy {}", fish.vibrancy());
        assert!(fish.fertility() > 1.2, "fertility {}", fish.fertility());
    }

    #[test]
    fn living_on_tolerated_food_fades_weakens_and_stunts() {
        let mut world = solo("neon_tetra", LifeStage::Adult);
        world.config.simulation_speed = 10.0;
        feed_hourly(&mut world, &[FoodKind::Wafers], 16);
        let fish = &world.fish[0];
        assert!(
            fish.nutrition_variety < 30.0,
            "variety {}",
            fish.nutrition_variety
        );
        assert!(fish.vibrancy() < 0.5, "vibrancy {}", fish.vibrancy());
        assert!(fish.fertility() < 0.8, "fertility {}", fish.fertility());
        assert!(fish.health < 95.0, "health {}", fish.health);
        assert!(fish.poor_diet_drain_per_hour() > 0.0);

        // A poorly fed fry falls behind a well-fed one of the same age.
        let mut fed = solo("neon_tetra", LifeStage::Fry);
        let mut starved = solo("neon_tetra", LifeStage::Fry);
        fed.fish[0].nutrition_variety = 100.0;
        starved.fish[0].nutrition_variety = 0.0;
        assert!(starved.fish[0].growth_rate() < fed.fish[0].growth_rate());
        let def = fed.registry.species.get("neon_tetra").unwrap().clone();
        let ticks = 3_600 * 10 * 12;
        fed.fish[0].grow_older(ticks, 10, &def);
        starved.fish[0].grow_older(ticks, 10, &def);
        assert_eq!(fed.fish[0].life_stage, LifeStage::Juvenile);
        assert_eq!(starved.fish[0].life_stage, LifeStage::Fry);
        assert!(starved.fish[0].growth_lag_ticks > 0.0);
        assert_eq!(fed.fish[0].growth_lag_ticks, 0.0);
    }
}
