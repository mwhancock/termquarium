//! Fish courtship, spawning and colour genetics, plus the tank-wide
//! population cap.
//!
//! Two adults of the same species that are in top condition (see
//! [`ready_to_breed`]) and swimming near each other may start courting. A
//! courting pair circles a shared point for [`COURTSHIP_SECS`], trailing
//! floating `<3` hearts, then breeds as its species' `reproduction_mode`
//! says: livebearers give birth to fry on the spot; egg layers lay a clutch
//! (see `sim::nesting`). Species with `requires_pair_bond` (or the
//! `pair_bonding` social mode) bond for life and court no other fish. Each
//! fry inherits its colour variant from one parent, with a small chance of a
//! new variant (see [`inherit_color`]), so tints spread and drift over
//! generations.

use std::ops::RangeInclusive;

use rand::RngExt;
use rand::rngs::SmallRng;

use crate::content::{FishSpeciesDef, ReproductionMode, SocialMode};
use crate::sim::World;
use crate::sim::chemistry::STRESS_MAX_TO_BREED;
use crate::sim::entities::{Activity, ColorVariant, Fish, LifeStage};
use crate::sim::events::SoundEvent;
use crate::sim::inspect::creature_name;

/// A fish needs more than this health (0–100) to start courting.
pub const BREED_MIN_HEALTH: f32 = 80.0;
/// A fish needs less than this hunger (0–100) to start courting.
pub const BREED_MAX_HUNGER: f32 = 25.0;
/// Water quality (0–100) must be above this for courting to start.
pub const BREED_MIN_WATER: f32 = 70.0;
/// How close, in cells, two ready fish must be to notice each other.
pub const COURT_RADIUS: f32 = 14.0;
/// Sim seconds a courtship lasts before the pair spawns.
pub const COURTSHIP_SECS: f32 = 30.0;
/// A courtship is abandoned if either partner gets this hungry...
const COURT_ABORT_HUNGER: f32 = 50.0;
/// ...or this unhealthy, or the water drops this far below the start threshold.
const COURT_ABORT_HEALTH: f32 = 60.0;
const COURT_ABORT_WATER_MARGIN: f32 = 10.0;
/// Radius, in cells, of the courtship circling dance.
const COURT_ORBIT: f32 = 2.0;
/// Angular speed of the dance, in radians per sim second.
const COURT_ORBIT_SPEED: f32 = 1.2;
/// Sim seconds during which parents won't eat their own fry.
pub const KIN_GRACE_SECS: f32 = 900.0;
/// Chance that a fry's colour variant is a fresh roll rather than inherited.
pub const COLOR_MUTATION_CHANCE: f64 = 0.08;

/// Sim seconds between hearts from one courting pair.
const HEART_INTERVAL_SECS: f32 = 2.5;
/// Heart rise speed, in cells per real second.
const HEART_RISE_SPEED: f32 = 0.8;
/// Real seconds a heart stays visible.
const HEART_LIFE_SECS: f32 = 2.5;
/// Most hearts on screen at once.
const MAX_HEARTS: usize = 32;

/// Water cells per creature for the tank-wide population cap.
pub const CELLS_PER_CREATURE: usize = 40;
pub const MIN_POPULATION_CAP: usize = 4;
pub const MAX_POPULATION_CAP: usize = 200;

/// A purely visual `<3` floating up from a courting pair.
#[derive(Debug, Clone, PartialEq)]
pub struct Heart {
    /// Column of the `<`; the `3` is drawn one cell to the right.
    pub x: f32,
    pub y: f32,
    pub age_secs: f32,
}

/// Whether `fish` is in good enough shape to start courting.
pub fn ready_to_breed(fish: &Fish, def: &FishSpeciesDef, water_quality: f32) -> bool {
    def.breeding.breeds()
        && !def.breeding.reproduction_mode.invertebrate_only()
        && fish.is_alive()
        && fish.life_stage == LifeStage::Adult
        && fish.sickness.is_none()
        && fish.activity.is_routine()
        && fish.health > BREED_MIN_HEALTH
        && fish.hunger < BREED_MAX_HUNGER
        && fish.stress < STRESS_MAX_TO_BREED
        && water_quality > BREED_MIN_WATER
        && fish.breed_cooldown <= 0.0
}

/// Breeding-rate multiplier for a pair: the mean of their fertilities, so
/// one well-conditioned parent helps but can't carry a struggling one.
pub fn pair_fertility(a: &Fish, b: &Fish) -> f32 {
    let f = 0.5 * (a.fertility() + b.fertility());
    if f.is_finite() { f.max(0.0) } else { 1.0 }
}

/// Whether two pair-bonding fish may court: each is single or the other's
/// mate.
pub(super) fn compatible_mates(a: &Fish, b: &Fish) -> bool {
    a.mate.is_none_or(|m| m == b.id) && b.mate.is_none_or(|m| m == a.id)
}

/// Whether a courting fish is still fit to carry on.
fn still_keen(fish: &Fish) -> bool {
    fish.is_alive()
        && fish.sickness.is_none()
        && fish.hunger < COURT_ABORT_HUNGER
        && fish.health > COURT_ABORT_HEALTH
}

/// The colour variant of a fry with parents `a` and `b`.
///
/// Usually one parent's variant (so a matched pair breeds true), but with
/// [`COLOR_MUTATION_CHANCE`] it is a fresh roll weighted toward the wild type.
pub fn inherit_color(a: ColorVariant, b: ColorVariant, rng: &mut SmallRng) -> ColorVariant {
    if rng.random_bool(COLOR_MUTATION_CHANCE) {
        return random_variant(rng);
    }
    if rng.random_bool(0.5) { a } else { b }
}

/// A random colour variant: standard is the commonest and albino the rarest.
fn random_variant(rng: &mut SmallRng) -> ColorVariant {
    match rng.random_range(0..10u8) {
        0..=3 => ColorVariant::Standard,
        4..=5 => ColorVariant::Gold,
        6..=7 => ColorVariant::Pastel,
        _ => ColorVariant::Albino,
    }
}

/// How many fry a pair of `def` may spawn (`breeding.brood_size`), before
/// the tank's caps.
fn brood_range(def: &FishSpeciesDef) -> RangeInclusive<u16> {
    def.breeding.brood_min()..=def.breeding.brood_max()
}

/// Whether `def` only spawns at a particular spot (a leaf, slate, cave or
/// bubble nest) and so courts beside one.
fn needs_site(def: &FishSpeciesDef) -> bool {
    matches!(
        def.breeding.reproduction_mode,
        ReproductionMode::BroadLeafOrSlateSpawner
            | ReproductionMode::CaveSpawner
            | ReproductionMode::BubbleNester
    )
}

/// Whether `def` pairs for life.
pub fn bonds_for_life(def: &FishSpeciesDef) -> bool {
    def.breeding.requires_pair_bond || def.social.social_mode == SocialMode::PairBonding
}

impl World {
    /// Most living creatures (fish and invertebrates) the tank supports,
    /// scaled to its water area.
    pub fn population_cap(&self) -> usize {
        let cells = usize::from(self.width) * usize::from(self.water_rows());
        (cells / CELLS_PER_CREATURE).clamp(MIN_POPULATION_CAP, MAX_POPULATION_CAP)
    }

    /// Living fish and invertebrates in the tank.
    pub fn living_population(&self) -> usize {
        self.fish.iter().filter(|f| f.is_alive()).count()
            + self.invertebrates.iter().filter(|i| i.is_alive()).count()
    }

    /// How many more creatures fit under [`Self::population_cap`].
    pub fn tank_room(&self) -> usize {
        self.population_cap()
            .saturating_sub(self.living_population())
    }

    /// How many more of `def` fit under its own `max_population`.
    pub(super) fn species_room(&self, def: &FishSpeciesDef) -> usize {
        if def.max_population == 0 {
            usize::MAX
        } else {
            usize::from(def.max_population).saturating_sub(self.population(&def.id))
        }
    }

    /// Advance courtships, spawn the finished ones and pair up ready fish.
    pub(super) fn update_courtship(&mut self, dt: f32) {
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        self.forget_lost_mates();
        let completed = self.advance_courtships(dt);
        for (i, j) in completed {
            self.spawn_brood(i, j);
        }
        self.start_courtships(dt);
    }

    /// Move every courting pair along. Returns index pairs that finished.
    fn advance_courtships(&mut self, dt: f32) -> Vec<(usize, usize)> {
        let mut completed = Vec::new();
        let min_water = BREED_MIN_WATER - COURT_ABORT_WATER_MARGIN;
        for i in 0..self.fish.len() {
            let Activity::Courting { partner, secs } = self.fish[i].activity else {
                continue;
            };
            let me = self.fish[i].id;
            let Some(j) = self.fish.iter().position(|f| f.id == partner) else {
                self.fish[i].idle();
                continue;
            };
            let mutual =
                matches!(self.fish[j].activity, Activity::Courting { partner: p, .. } if p == me);
            if !mutual {
                self.fish[i].idle();
                continue;
            }
            // The lower id drives the pair so each is handled once.
            if me > partner {
                continue;
            }
            let (a, b) = (&self.fish[i], &self.fish[j]);
            let apart = (a.x - b.x).hypot(a.y - b.y);
            if !still_keen(a)
                || !still_keen(b)
                || apart > COURT_RADIUS * 2.0
                || self.water_quality < min_water
            {
                self.fish[i].idle();
                self.fish[j].idle();
                continue;
            }

            let mid = ((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
            // Leaf, slate, cave and bubble-nest spawners court beside the
            // spot they will lay on.
            let anchor = self
                .registry
                .species
                .get(&a.species_id)
                .filter(|def| needs_site(def))
                .and_then(|def| self.spawn_site(def, mid.0, mid.1))
                .map(|(sx, sy)| ((mid.0 + sx) * 0.5, (mid.1 + sy) * 0.5))
                .unwrap_or(mid);
            let elapsed = secs + dt;
            if (secs / HEART_INTERVAL_SECS).floor() != (elapsed / HEART_INTERVAL_SECS).floor() {
                self.spawn_heart(anchor.0, anchor.1);
            }
            // Circle a shared point on opposite sides, flattened vertically.
            let angle = elapsed * COURT_ORBIT_SPEED;
            let (ox, oy) = (angle.cos() * COURT_ORBIT, angle.sin() * COURT_ORBIT * 0.5);
            for (k, sign) in [(i, 1.0), (j, -1.0)] {
                let fish = &mut self.fish[k];
                fish.forage_target = None;
                fish.activity_target = Some((anchor.0 + ox * sign, anchor.1 + oy * sign));
                if let Activity::Courting { secs, .. } = &mut fish.activity {
                    *secs = elapsed;
                }
            }
            if elapsed >= COURTSHIP_SECS {
                completed.push((i, j));
            }
        }
        completed
    }

    /// A widowed fish is free to bond again.
    pub(super) fn forget_lost_mates(&mut self) {
        let alive: Vec<u64> = self
            .fish
            .iter()
            .filter(|f| f.is_alive())
            .map(|f| f.id)
            .collect();
        for fish in &mut self.fish {
            if fish.mate.is_some_and(|m| !alive.contains(&m)) {
                fish.mate = None;
            }
        }
    }

    /// Pair up ready fish that are near each other, with a per-pair chance
    /// per hour from the species' breeding rate. Pair-bonding species only
    /// court their own mate, or another single fish; a bonded pair seeks
    /// each other out from further away.
    fn start_courtships(&mut self, dt: f32) {
        if self.config.breeding_rate <= 0.0 || self.tank_room() < 2 {
            return;
        }
        let hours = dt / 3600.0;
        let ready: Vec<bool> = self
            .fish
            .iter()
            .map(|f| {
                self.registry
                    .species
                    .get(&f.species_id)
                    .is_some_and(|def| ready_to_breed(f, def, self.water_quality))
            })
            .collect();
        let mut considered = vec![false; self.fish.len()];
        for i in 0..self.fish.len() {
            if !ready[i] || considered[i] {
                continue;
            }
            let a = &self.fish[i];
            let bonds = self
                .registry
                .species
                .get(&a.species_id)
                .is_some_and(bonds_for_life);
            let partner = (0..self.fish.len())
                .filter(|&j| j != i && ready[j] && !considered[j])
                .filter(|&j| self.fish[j].species_id == a.species_id)
                .filter(|&j| !bonds || compatible_mates(a, &self.fish[j]))
                .map(|j| (j, (self.fish[j].x - a.x).hypot(self.fish[j].y - a.y)))
                .filter(|&(j, d)| {
                    let mated = a.mate == Some(self.fish[j].id);
                    d <= if mated {
                        COURT_RADIUS * 3.0
                    } else {
                        COURT_RADIUS
                    }
                })
                .min_by(|x, y| x.1.total_cmp(&y.1))
                .map(|(j, _)| j);
            let Some(j) = partner else {
                continue;
            };
            considered[i] = true;
            considered[j] = true;

            let Some(def) = self.registry.species.get(&a.species_id) else {
                continue;
            };
            let mid = (
                (self.fish[i].x + self.fish[j].x) * 0.5,
                (self.fish[i].y + self.fish[j].y) * 0.5,
            );
            if needs_site(def) && self.spawn_site(def, mid.0, mid.1).is_none() {
                continue;
            }
            if self.species_room(def) < 2 || self.tank_room() < 2 {
                continue;
            }
            let rate = def.breeding.chance_per_hour
                * self.config.breeding_rate
                * pair_fertility(&self.fish[i], &self.fish[j]);
            let p = (1.0 - (-rate * hours).exp()).clamp(0.0, 1.0);
            if !(p > 0.0 && self.rng.random_bool(f64::from(p))) {
                continue;
            }
            let (id_a, id_b) = (self.fish[i].id, self.fish[j].id);
            if bonds_for_life(def) {
                self.fish[i].mate = Some(id_b);
                self.fish[j].mate = Some(id_a);
            }
            self.fish[i].activity = Activity::Courting {
                partner: id_b,
                secs: 0.0,
            };
            self.fish[j].activity = Activity::Courting {
                partner: id_a,
                secs: 0.0,
            };
            let (mx, my) = (
                (self.fish[i].x + self.fish[j].x) * 0.5,
                (self.fish[i].y + self.fish[j].y) * 0.5,
            );
            self.spawn_heart(mx, my);
        }
    }

    /// The pair at indices `i` and `j` breeds: egg layers lay a clutch at
    /// their spawn site (see `sim::nesting`); livebearers give birth to fry
    /// between them straight away.
    pub(super) fn spawn_brood(&mut self, i: usize, j: usize) {
        let (a, b) = (&self.fish[i], &self.fish[j]);
        let Some(def) = self.registry.species.get(&a.species_id) else {
            self.fish[i].idle();
            self.fish[j].idle();
            return;
        };
        let species_id = def.id.clone();
        let species_name = def.name.to_lowercase();
        let cooldown = def.breeding.cooldown_hours.max(0.0) * 3600.0;
        let lays_eggs = def.breeding.reproduction_mode.lays_fish_eggs();
        let pair_bonds = bonds_for_life(def);
        let room = self.tank_room().min(self.species_room(def));
        let range = brood_range(def);
        let brood = usize::from(self.rng.random_range(range)).min(room);

        let parents = [a.id, b.id];
        let variants = (a.color_variant, b.color_variant);
        let generation = a.generation.max(b.generation).saturating_add(1);
        let mid = ((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
        let names = (creature_name(a.seed), creature_name(b.seed));

        if pair_bonds {
            self.fish[i].mate = Some(parents[1]);
            self.fish[j].mate = Some(parents[0]);
        }
        if lays_eggs && brood > 0 && self.lay_clutch(i, j, brood as u16) {
            return;
        }
        for k in [i, j] {
            self.fish[k].idle();
            self.fish[k].breed_cooldown = cooldown;
        }
        let spawned = self.spawn_fry(&species_id, parents, variants, generation, mid, brood);
        if spawned > 0 {
            self.spawn_heart(mid.0, mid.1);
            self.notify(format!(
                "{} & {} spawned {spawned} {species_name} fry",
                names.0, names.1
            ));
            self.emit_sound(SoundEvent::Hatch);
        }
    }

    /// Spawn up to `brood` fry of `species_id` around `at`. Returns how many
    /// were spawned.
    pub(super) fn spawn_fry(
        &mut self,
        species_id: &str,
        parents: [u64; 2],
        variants: (ColorVariant, ColorVariant),
        generation: u32,
        at: (f32, f32),
        brood: usize,
    ) -> usize {
        let water_rows = self.water_rows();
        let mut spawned = 0;
        for _ in 0..brood {
            let variant = inherit_color(variants.0, variants.1, &mut self.rng);
            if self
                .spawn_fish(species_id, LifeStage::Fry, variant)
                .is_none()
            {
                break;
            }
            let jitter = (
                self.rng.random_range(-1.5..=1.5),
                self.rng.random_range(-0.5..=0.5),
            );
            let fry = self.fish.last_mut().expect("just spawned");
            fry.x = at.0 + jitter.0;
            fry.y = at.1 + jitter.1;
            fry.generation = generation;
            fry.parents = Some(parents);
            fry.kin_grace_secs = KIN_GRACE_SECS;
            let species = self.registry.species.get(species_id);
            fry.clamp_to_tank(self.width, water_rows, species);
            spawned += 1;
        }
        spawned
    }

    fn spawn_heart(&mut self, x: f32, y: f32) {
        if self.width < 2 || self.water_rows() == 0 || self.hearts.len() >= MAX_HEARTS {
            return;
        }
        let max_x = f32::from(self.width - 2);
        let bottom = f32::from(self.water_rows() - 1);
        self.hearts.push(Heart {
            x: (x - 0.5).clamp(0.0, max_x),
            y: (y - 1.0).clamp(0.0, bottom),
            age_secs: 0.0,
        });
    }

    /// Float hearts upward in real time and drop the expired ones.
    pub(super) fn step_hearts(&mut self, real_dt: f32) {
        for heart in &mut self.hearts {
            heart.age_secs += real_dt;
            heart.y -= HEART_RISE_SPEED * real_dt;
        }
        self.hearts
            .retain(|h| h.age_secs < HEART_LIFE_SECS && h.y >= 0.0);
    }

    pub(super) fn clamp_hearts(&mut self) {
        if self.width < 2 || self.water_rows() == 0 {
            self.hearts.clear();
            return;
        }
        let max_x = f32::from(self.width - 2);
        let bottom = f32::from(self.water_rows() - 1);
        for heart in &mut self.hearts {
            heart.x = heart.x.clamp(0.0, max_x);
            heart.y = heart.y.clamp(0.0, bottom);
        }
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;

    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::config::SimulationConfig;

    /// A tank with just two adult neon tetras side by side, in top shape.
    fn neon_pair(config: SimulationConfig) -> World {
        let mut world =
            World::with_config_and_registry(80, 24, 31, config, ContentRegistry::builtin());
        world.fish.clear();
        world.invertebrates.clear();
        for variant in [ColorVariant::Gold, ColorVariant::Gold] {
            world.spawn_fish("neon_tetra", LifeStage::Adult, variant);
        }
        for (k, fish) in world.fish.iter_mut().enumerate() {
            fish.x = 30.0 + k as f32 * 3.0;
            fish.y = 8.0;
            fish.hunger = 5.0;
        }
        world
    }

    fn eager() -> SimulationConfig {
        // Neon tetras court at 0.01/h; at 100x that and 20x speed a pair
        // that stays close courts within a few hundred ticks.
        SimulationConfig {
            breeding_rate: 100.0,
            simulation_speed: 20.0,
            hunger_decay: 0.0,
            ..Default::default()
        }
    }

    #[test]
    fn ready_adults_court_with_hearts_then_spawn_fry() {
        let mut world = neon_pair(eager());
        let mut saw_courting = false;
        let mut saw_heart = false;
        for _ in 0..20_000 {
            world.step();
            saw_courting |= world
                .fish
                .iter()
                .any(|f| matches!(f.activity, Activity::Courting { .. }));
            saw_heart |= !world.hearts.is_empty();
            if world.fish.len() > 2 {
                break;
            }
        }
        assert!(saw_courting, "the pair never courted");
        assert!(saw_heart, "courting should float a <3");
        let fry: Vec<&Fish> = world
            .fish
            .iter()
            .filter(|f| f.life_stage == LifeStage::Fry)
            .collect();
        assert!((2..=4).contains(&fry.len()), "spawned {} fry", fry.len());
        let parents = [world.fish[0].id, world.fish[1].id];
        for f in &fry {
            assert_eq!(f.parents, Some(parents));
            assert_eq!(f.generation, 2);
            assert!(f.kin_grace_secs > 0.0);
        }
        assert!(world.fish[..2].iter().all(|f| f.breed_cooldown > 0.0));
        assert!(world.fish[..2].iter().all(|f| f.activity == Activity::Idle));
        // Neons scatter eggs that hatch on their own.
        assert!(world.notice().unwrap().contains("fry hatched"));
        assert!(
            world.nests.is_empty(),
            "an unguarded clutch is done once hatched"
        );
    }

    #[test]
    fn livebearers_give_birth_on_the_spot() {
        let mut world = neon_pair(eager());
        world.fish.clear();
        for _ in 0..2 {
            world.spawn_fish("guppy", LifeStage::Adult, ColorVariant::Standard);
        }
        for (k, fish) in world.fish.iter_mut().enumerate() {
            fish.x = 30.0 + k as f32 * 3.0;
            fish.y = 8.0;
            fish.hunger = 5.0;
        }
        for _ in 0..20_000 {
            world.step();
            if world.fish.len() > 2 {
                break;
            }
        }
        assert!(world.fish.len() > 2, "the guppies never bred");
        assert!(world.nests.is_empty(), "livebearers lay no eggs");
        assert!(world.notice().unwrap().contains("spawned"));
    }

    #[test]
    fn readiness_thresholds_are_enforced() {
        let world = neon_pair(eager());
        let def = world.registry.species.get("neon_tetra").unwrap();
        let base = world.fish[0].clone();
        assert!(ready_to_breed(&base, def, 100.0));

        assert!(!ready_to_breed(&base, def, 70.0), "water must be above 70%");
        let with = |change: fn(&mut Fish)| {
            let mut f = base.clone();
            change(&mut f);
            ready_to_breed(&f, def, 100.0)
        };
        assert!(!with(|f| f.health = 80.0));
        assert!(!with(|f| f.hunger = 25.0));
        assert!(!with(|f| f.life_stage = LifeStage::Elder));
        assert!(!with(|f| f.life_stage = LifeStage::Juvenile));
        assert!(!with(|f| f.breed_cooldown = 1.0));
        assert!(!with(|f| f.activity = Activity::Sheltering));
    }

    #[test]
    fn poor_conditions_or_distance_prevent_courting() {
        let mut dirty = neon_pair(eager());
        let mut far = neon_pair(eager());
        far.fish[1].x = far.fish[0].x + COURT_RADIUS + 20.0;
        for _ in 0..3_000 {
            dirty.water_quality = 60.0;
            dirty.step();
            far.step();
            far.fish[0].x = 10.0;
            far.fish[1].x = 70.0;
        }
        assert_eq!(dirty.fish.len(), 2, "no spawning in poor water");
        assert_eq!(far.fish.len(), 2, "no spawning across the tank");
    }

    #[test]
    fn population_cap_scales_with_tank_and_blocks_breeding() {
        let small = World::with_seed(20, 8, 1);
        let large = World::with_seed(200, 60, 1);
        assert!(small.population_cap() < large.population_cap());
        assert_eq!(small.population_cap(), MIN_POPULATION_CAP);
        assert!(large.population_cap() <= MAX_POPULATION_CAP);

        let mut world = neon_pair(eager());
        // Fill the tank to its cap with non-breeding elders.
        while world.tank_room() > 0 {
            world.spawn_fish("guppy", LifeStage::Elder, ColorVariant::Standard);
        }
        for _ in 0..5_000 {
            world.step();
        }
        assert!(world.living_population() <= world.population_cap());
        assert!(
            !world
                .fish
                .iter()
                .any(|f| f.life_stage == LifeStage::Fry && f.species_id == "neon_tetra")
        );
    }

    #[test]
    fn color_inheritance_breeds_true_with_occasional_variation() {
        let mut rng = SmallRng::seed_from_u64(9);
        let n = 10_000;
        let gold = (0..n)
            .filter(|_| {
                inherit_color(ColorVariant::Gold, ColorVariant::Gold, &mut rng)
                    == ColorVariant::Gold
            })
            .count();
        assert!(gold > n * 85 / 100 && gold < n, "gold x gold gave {gold}");

        let mixed: Vec<ColorVariant> = (0..n)
            .map(|_| inherit_color(ColorVariant::Albino, ColorVariant::Pastel, &mut rng))
            .collect();
        let count = |v| mixed.iter().filter(|&&c| c == v).count();
        assert!(count(ColorVariant::Albino) > n * 4 / 10);
        assert!(count(ColorVariant::Pastel) > n * 4 / 10);
        assert!(count(ColorVariant::Standard) > 0, "mutation should appear");
        assert!(count(ColorVariant::Gold) > 0, "mutation should appear");
    }

    #[test]
    fn fry_grow_up_and_eventually_die_of_old_age() {
        let config = SimulationConfig {
            hunger_decay: 0.0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(40, 12, 3, config, ContentRegistry::builtin());
        world.fish.clear();
        world.invertebrates.clear();
        world.spawn_fish("guppy", LifeStage::Fry, ColorVariant::Standard);
        let def = world.registry.species.get("guppy").unwrap().stats.clone();
        let tick_rate = world.tick_rate;
        let mut seen = vec![LifeStage::Fry];
        // Jump age forward a stage at a time rather than simulating weeks.
        for stage in [LifeStage::Juvenile, LifeStage::Adult, LifeStage::Elder] {
            world.fish[0].age_ticks = stage.initial_age_ticks(tick_rate, &def);
            world.step();
            seen.push(world.fish[0].life_stage);
        }
        assert_eq!(
            seen,
            [
                LifeStage::Fry,
                LifeStage::Juvenile,
                LifeStage::Adult,
                LifeStage::Elder
            ]
        );
        world.fish[0].age_ticks = (def.lifespan_hours * tick_rate as f32 * 3600.0) as u64;
        world.step();
        assert_eq!(
            world.fish[0].death,
            Some(crate::sim::entities::DeathCause::OldAge)
        );
    }

    #[test]
    fn hearts_rise_and_fade() {
        let mut world = neon_pair(eager());
        world.spawn_heart(40.0, 10.0);
        let y0 = world.hearts[0].y;
        world.step_hearts(1.0);
        assert!(world.hearts[0].y < y0);
        world.step_hearts(HEART_LIFE_SECS);
        assert!(world.hearts.is_empty());
    }
}

#[cfg(test)]
mod soak {
    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::config::SimulationConfig;
    use crate::sim::entities::Activity;

    /// A busy tank with fast breeding and predation: the population must
    /// stay under the cap, generations must advance, and every creature
    /// must stay sane, across resizes.
    #[test]
    fn breeding_and_predation_soak_respects_cap() {
        let config = SimulationConfig {
            breeding_rate: 100.0,
            simulation_speed: 10.0,
            hunger_decay: 4.0,
            ..Default::default()
        };
        let mut world =
            World::with_config_and_registry(100, 30, 77, config, ContentRegistry::builtin());
        for _ in 0..6 {
            world.spawn_fish("guppy", LifeStage::Adult, ColorVariant::Standard);
        }
        let (mut max_gen, mut saw_hunt, mut saw_court) = (1, false, false);
        let mut population = world.living_population();
        for tick in 0..40_000u32 {
            // Well fed at first so pairs court; then lean so hunters hunt.
            if tick < 25_000 && tick % 200 == 0 {
                world.feed(crate::content::FoodKind::Flakes);
                // Keep the water perfect: this test is about breeding and
                // hunting, not about overfeeding fouling the tank.
                world.water_quality = 100.0;
                world.ammonia = 0.0;
            }
            if tick % 9_000 == 4_500 {
                world.net_dead();
            }
            if tick == 20_000 {
                world.resize(60, 20);
            }
            world.step();
            // A shrinking tank can leave it over the cap, but births never do.
            let now = world.living_population();
            assert!(
                now <= population || now <= world.population_cap(),
                "births pushed population to {now} over cap {} at tick {tick}",
                world.population_cap()
            );
            population = now;
            for f in &world.fish {
                assert!(f.x.is_finite() && f.y.is_finite());
                max_gen = max_gen.max(f.generation);
                saw_hunt |= matches!(f.activity, Activity::Hunting { .. });
                saw_court |= matches!(f.activity, Activity::Courting { .. });
                if let Activity::Courting { partner, .. } = f.activity {
                    assert!(world.fish.iter().any(|p| p.id == partner));
                }
            }
        }
        assert!(saw_court, "no courtship in a fast-breeding tank");
        assert!(max_gen >= 2, "no fish was bred");
        assert!(saw_hunt, "no hunting once food ran short");
        eprintln!(
            "soak: pop {}/{} max gen {max_gen} hunted {saw_hunt}",
            world.living_population(),
            world.population_cap()
        );
    }
}
