//! Egg clutches and parental care for egg-laying fish, driven by each
//! species' `[species.breeding]` traits.
//!
//! Where a pair lays depends on its `reproduction_mode` (see
//! [`World::spawn_site`]): egg scatterers among the plants, leaf-or-slate
//! spawners on a free broad leaf (such as an Amazon Sword) or flat slate,
//! cave spawners in a free cave or hollow, bubble nesters in a bubble nest
//! at the surface. Species needing a leaf, slate or cave court beside one
//! and won't spawn without it.
//!
//! The clutch is a [`FishNest`]. With `parental_care = "none"` the parents
//! swim off and the eggs hatch on their own. Otherwise both parents hover
//! over it fanning the eggs (`GuardingNest`); whenever another fish strays
//! into the territory, or a hunter goes for their fry, one parent breaks off
//! to chase it away (`Territorial`) while the other keeps fanning. The
//! territory is wider the more `territorial_aggression` the species has.
//! The eggs hatch after [`NEST_HATCH_SECS`]; `guard_eggs_and_fry` parents
//! then keep guarding the fry for [`FRY_GUARD_SECS`].
//!
//! A first-time pair under stress may eat its own first clutch, with the
//! species' `inexperienced_clutch_eat_chance` over the incubation; later
//! clutches are safe from that.

use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::content::{FishSpeciesDef, ParentalCare, PlantPlacement, ReproductionMode};
use crate::sim::World;
use crate::sim::entities::{Activity, ColorVariant, LifeStage};
use crate::sim::events::SoundEvent;
use crate::sim::inspect::creature_name;

/// Sim seconds from laying to hatching.
pub const NEST_HATCH_SECS: f32 = 600.0;
/// Sim seconds the parents guard their fry after hatching.
pub const FRY_GUARD_SECS: f32 = 900.0;
/// Radius, in cells, of the territory around a nest, for a species of
/// middling aggression (see [`nest_territory_radius`]).
pub const TERRITORY_RADIUS: f32 = 7.0;
/// A chase is dropped after this long, or once the intruder is this far out
/// (as a multiple of the territory radius).
const CHASE_SECS: f32 = 6.0;
const CHASE_GIVE_UP_FACTOR: f32 = 1.6;
/// A parent this close to an intruder drives it off.
const REPEL_REACH: f32 = 2.5;
/// Sim seconds a driven-off hunter won't hunt again.
const REPELLED_HUNT_REST: f32 = 45.0;
/// Fry wandering further than this from the nest are herded back.
const FRY_LEASH: f32 = 6.0;
/// Two nests can't share a surface closer than this.
const SURFACE_TAKEN_RADIUS: f32 = 4.0;
/// A first-time pair whose mean stress is above this may eat its clutch,
/// with the species' `inexperienced_clutch_eat_chance` over the incubation.
pub const EGG_EATING_STRESS: f32 = 30.0;
/// An egg scatterer drops its eggs in plants within this range of the pair.
const SCATTER_RANGE: f32 = 25.0;

/// How far nesting parents of `def` defend: wider the more aggressive the
/// species.
pub fn nest_territory_radius(def: &FishSpeciesDef) -> f32 {
    TERRITORY_RADIUS * (0.8 + 0.6 * def.social.territorial_aggression.clamp(0.0, 1.0))
}

/// A clutch of eggs (and later, its fry) guarded by a bonded pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FishNest {
    pub species_id: String,
    /// Where the eggs sit on the leaf or slate.
    pub x: f32,
    pub y: f32,
    pub parents: [u64; 2],
    /// Eggs still to hatch (`0` once hatched).
    pub eggs: u16,
    pub incubate_secs: f32,
    /// Sim seconds of fry-guarding left, once hatched.
    pub guard_left: Option<f32>,
    /// The pair had never laid before: stress may make them eat it.
    pub first_clutch: bool,
    pub variants: [ColorVariant; 2],
    pub generation: u32,
}

impl FishNest {
    pub fn hatched(&self) -> bool {
        self.guard_left.is_some()
    }

    /// Incubation progress, `0.0..=1.0`.
    pub fn progress(&self) -> f32 {
        (self.incubate_secs / NEST_HATCH_SECS).clamp(0.0, 1.0)
    }
}

/// The point in `spots` nearest `(x, y)`.
fn nearest(spots: impl IntoIterator<Item = (f32, f32)>, x: f32, y: f32) -> Option<(f32, f32)> {
    spots.into_iter().min_by(|a, b| {
        (a.0 - x)
            .hypot(a.1 - y)
            .total_cmp(&(b.0 - x).hypot(b.1 - y))
    })
}

impl World {
    /// Whether no nest sits at `spot` yet.
    fn site_free(&self, spot: (f32, f32)) -> bool {
        !self
            .nests
            .iter()
            .any(|n| (n.x - spot.0).hypot(n.y - spot.1) < SURFACE_TAKEN_RADIUS)
    }

    /// Egg-laying surfaces with no nest on them yet.
    pub fn free_egg_surfaces(&self) -> Vec<(f32, f32)> {
        self.egg_laying_surfaces()
            .into_iter()
            .filter(|&s| self.site_free(s))
            .collect()
    }

    /// The nearest free egg-laying surface to `(x, y)`.
    pub fn nearest_free_egg_surface(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        nearest(self.free_egg_surfaces(), x, y)
    }

    /// Caves and hollows (decorations with a `shelter` point) with no nest
    /// in them yet.
    pub fn free_caves(&self) -> Vec<(f32, f32)> {
        self.visible_decorations()
            .filter_map(|placed| {
                let def = self.registry.decor.get(&placed.decor_id)?;
                self.decoration_point(placed, def, "shelter")
            })
            .filter(|&s| self.site_free(s))
            .collect()
    }

    /// Where a pair of `def` near `(x, y)` would lay its eggs, or `None` if
    /// the tank has nowhere suitable (or the species doesn't lay eggs).
    pub fn spawn_site(&self, def: &FishSpeciesDef, x: f32, y: f32) -> Option<(f32, f32)> {
        match def.breeding.reproduction_mode {
            ReproductionMode::EggScatterer => {
                let plants = self
                    .nearest_plant_cover(x, y)
                    .filter(|p| (p.0 - x).hypot(p.1 - y) <= SCATTER_RANGE);
                Some(plants.unwrap_or((x, y)))
            }
            ReproductionMode::BroadLeafOrSlateSpawner => self.nearest_free_egg_surface(x, y),
            ReproductionMode::CaveSpawner => nearest(self.free_caves(), x, y),
            ReproductionMode::BubbleNester => {
                // Under floating plants if there are any, else right above.
                let water_rows = self.water_rows();
                let floating = self.visible_plants().filter_map(|p| {
                    let d = self.registry.plants.get(&p.species_id)?;
                    if d.placement != PlantPlacement::Floating {
                        return None;
                    }
                    let (l, r, _, _) = p.footprint(d, water_rows)?;
                    Some((f32::from(l + r) * 0.5, 0.0))
                });
                let spot = nearest(floating, x, y)
                    .filter(|p| (p.0 - x).abs() <= SCATTER_RANGE)
                    .unwrap_or((x, 0.0));
                self.site_free(spot).then_some(spot)
            }
            ReproductionMode::None
            | ReproductionMode::Livebearer
            | ReproductionMode::InvertebrateClutch
            | ReproductionMode::BerriedCarrier => None,
        }
    }

    /// How the parents of `nest` look after it.
    fn care_of(&self, nest: &FishNest) -> ParentalCare {
        self.registry
            .species
            .get(&nest.species_id)
            .map_or(ParentalCare::None, |d| d.breeding.parental_care)
    }

    /// The nest a fish is parent to, if any.
    pub fn nest_of(&self, fish_id: u64) -> Option<&FishNest> {
        self.nests.iter().find(|n| n.parents.contains(&fish_id))
    }

    /// The courting pair at `i` and `j` lays its eggs at its species' spawn
    /// site (see [`Self::spawn_site`]). Returns `false` (doing nothing) if
    /// there is none.
    pub(super) fn lay_clutch(&mut self, i: usize, j: usize, brood: u16) -> bool {
        let (a, b) = (&self.fish[i], &self.fish[j]);
        let mid = ((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
        let Some(def) = self.registry.species.get(&a.species_id) else {
            return false;
        };
        let Some((sx, sy)) = self.spawn_site(def, mid.0, mid.1) else {
            return false;
        };
        let cooldown = def.breeding.cooldown_hours.max(0.0) * 3600.0;
        let guards = def.breeding.parental_care != ParentalCare::None;
        let place = match def.breeding.reproduction_mode {
            ReproductionMode::EggScatterer => "scattered {first}eggs among the plants",
            ReproductionMode::CaveSpawner => "laid {first}eggs in a cave",
            ReproductionMode::BubbleNester => "blew a bubble nest and laid {first}eggs in it",
            _ => "laid {first}eggs on a leaf",
        };
        let nest = FishNest {
            species_id: a.species_id.clone(),
            x: sx,
            y: sy,
            parents: [a.id, b.id],
            eggs: brood.max(1),
            incubate_secs: 0.0,
            guard_left: None,
            first_clutch: a.clutches_laid == 0 && b.clutches_laid == 0,
            variants: [a.color_variant, b.color_variant],
            generation: a.generation.max(b.generation).saturating_add(1),
        };
        let names = (creature_name(a.seed), creature_name(b.seed));
        let first = if nest.first_clutch {
            "their first "
        } else {
            ""
        };
        for k in [i, j] {
            let fish = &mut self.fish[k];
            if guards {
                fish.activity = Activity::GuardingNest;
                fish.activity_target = Some((sx, sy));
            } else {
                fish.idle();
            }
            fish.breed_cooldown = cooldown;
            fish.clutches_laid = fish.clutches_laid.saturating_add(1);
        }
        self.nests.push(nest);
        let what = place.replace("{first}", first);
        let then = if guards {
            " — they're guarding the nest"
        } else {
            ""
        };
        self.notify(format!("{} & {} {what}{then}", names.0, names.1));
        self.emit_sound(SoundEvent::Breeding);
        true
    }

    /// Incubate, hatch and guard every nest; run the parents' fanning and
    /// territorial chases.
    pub(super) fn update_nests(&mut self, dt: f32) {
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        let mut k = 0;
        while k < self.nests.len() {
            if self.advance_nest(k, dt) {
                k += 1;
            } else {
                let nest = self.nests.remove(k);
                self.release_parents(&nest);
            }
        }
    }

    /// Catch-up after time away: eggs hatch and guarding ends on schedule,
    /// with no chases and no egg eating.
    pub(super) fn nests_away(&mut self, dt: f32) {
        let mut k = 0;
        while k < self.nests.len() {
            let keep = {
                let guarded = self.care_of(&self.nests[k]) != ParentalCare::None;
                let parents_alive = !guarded || self.living_parents(k).next().is_some();
                let nest = &mut self.nests[k];
                if !parents_alive {
                    false
                } else if let Some(left) = &mut nest.guard_left {
                    *left -= dt;
                    *left > 0.0
                } else {
                    nest.incubate_secs += dt;
                    true
                }
            };
            let keep = if keep
                && !self.nests[k].hatched()
                && self.nests[k].incubate_secs >= NEST_HATCH_SECS
            {
                self.hatch_nest(k)
            } else {
                keep
            };
            if keep {
                k += 1;
            } else {
                let nest = self.nests.remove(k);
                self.release_parents(&nest);
            }
        }
    }

    fn living_parents(&self, k: usize) -> impl Iterator<Item = usize> + '_ {
        let parents = self.nests[k].parents;
        self.fish
            .iter()
            .enumerate()
            .filter(move |(_, f)| f.is_alive() && parents.contains(&f.id))
            .map(|(i, _)| i)
    }

    /// Parents go back to everyday life when their nest is gone.
    fn release_parents(&mut self, nest: &crate::sim::nesting::FishNest) {
        for fish in &mut self.fish {
            if nest.parents.contains(&fish.id) && fish.activity.is_parenting() {
                fish.idle();
            }
        }
    }

    /// One tick of nest `k`. Returns `false` when the nest is finished.
    fn advance_nest(&mut self, k: usize, dt: f32) -> bool {
        // Unguarded eggs just incubate and hatch.
        if self.care_of(&self.nests[k]) == ParentalCare::None {
            self.nests[k].incubate_secs += dt;
            return self.nests[k].incubate_secs < NEST_HATCH_SECS || self.hatch_nest(k);
        }
        let parents: Vec<usize> = self.living_parents(k).collect();
        if parents.is_empty() {
            if !self.nests[k].hatched() {
                let name = self.species_label(&self.nests[k].species_id);
                self.notify(format!("Abandoned {name} eggs went to waste"));
            }
            return false;
        }

        if self.nests[k].hatched() {
            let left = self.nests[k].guard_left.map_or(0.0, |l| l - dt);
            self.nests[k].guard_left = Some(left);
            if left <= 0.0 {
                return false;
            }
        } else {
            self.nests[k].incubate_secs += dt;
            if self.nests[k].first_clutch && self.eats_first_clutch(&parents, dt) {
                let names: Vec<String> = parents
                    .iter()
                    .map(|&p| creature_name(self.fish[p].seed))
                    .collect();
                for &p in &parents {
                    self.fish[p].hunger = (self.fish[p].hunger - 10.0).max(0.0);
                }
                self.notify(format!(
                    "{} ate their first clutch — stressed, inexperienced parents often do",
                    names.join(" & ")
                ));
                return false;
            }
            if self.nests[k].incubate_secs >= NEST_HATCH_SECS && !self.hatch_nest(k) {
                return false;
            }
        }
        self.parent_nest(k, &parents, dt);
        true
    }

    /// Whether a stressed first-time pair gives in and eats its eggs this tick.
    fn eats_first_clutch(&mut self, parents: &[usize], dt: f32) -> bool {
        let Some(&first) = parents.first() else {
            return false;
        };
        let loss = self
            .registry
            .species
            .get(&self.fish[first].species_id)
            .map_or(0.0, |d| d.breeding.inexperienced_clutch_eat_chance)
            .clamp(0.0, 0.999);
        let stress =
            parents.iter().map(|&p| self.fish[p].stress).sum::<f32>() / parents.len().max(1) as f32;
        if loss <= 0.0 || stress <= EGG_EATING_STRESS {
            return false;
        }
        let rate = -(1.0 - loss).ln() / NEST_HATCH_SECS;
        let p = 1.0 - (-rate * dt).exp();
        p > 0.0 && self.rng.random_bool(f64::from(p).clamp(0.0, 1.0))
    }

    /// Nest `k`'s eggs hatch into fry, as many as the tank has room for.
    /// Returns whether the parents go on to guard the fry (`false` means the
    /// nest is finished).
    fn hatch_nest(&mut self, k: usize) -> bool {
        let nest = self.nests[k].clone();
        let room = match self.registry.species.get(&nest.species_id) {
            Some(def) => self.tank_room().min(self.species_room(def)),
            None => 0,
        };
        let brood = usize::from(nest.eggs).min(room);
        let hatched = self.spawn_fry(
            &nest.species_id,
            nest.parents,
            (nest.variants[0], nest.variants[1]),
            nest.generation,
            (nest.x, nest.y),
            brood,
        );
        let guards_fry = self.care_of(&nest) == ParentalCare::GuardEggsAndFry;
        let n = &mut self.nests[k];
        n.eggs = 0;
        n.guard_left = Some(FRY_GUARD_SECS);
        let name = self.species_label(&nest.species_id);
        if hatched > 0 {
            let then = if guards_fry {
                " — the parents are guarding them"
            } else {
                ""
            };
            self.notify(format!("{hatched} {name} fry hatched{then}"));
            self.emit_sound(SoundEvent::Hatch);
        } else {
            self.notify(format!("The {name} eggs didn't hatch — the tank is full"));
        }
        guards_fry && hatched > 0
    }

    /// Fanning, chasing intruders off and herding fry for nest `k`.
    fn parent_nest(&mut self, k: usize, parents: &[usize], dt: f32) {
        let nest = self.nests[k].clone();
        let radius = self
            .registry
            .species
            .get(&nest.species_id)
            .map_or(TERRITORY_RADIUS, nest_territory_radius);
        let own_fry: Vec<u64> = self
            .fish
            .iter()
            .filter(|f| f.is_alive() && f.parents == Some(nest.parents))
            .map(|f| f.id)
            .collect();
        // Tankmates in the territory, and hunters after the fry anywhere.
        let intruders: Vec<(u64, f32, f32)> = self
            .fish
            .iter()
            .filter(|f| {
                f.is_alive()
                    && !nest.parents.contains(&f.id)
                    && !own_fry.contains(&f.id)
                    && f.life_stage != LifeStage::Fry
            })
            .filter(|f| {
                (f.x - nest.x).hypot(f.y - nest.y) <= radius
                    || matches!(f.activity, Activity::Hunting { prey: crate::sim::entities::CreatureRef::Fish(id), .. } if own_fry.contains(&id))
            })
            .map(|f| (f.id, f.x, f.y))
            .collect();
        let chasing = |world: &World| {
            parents
                .iter()
                .any(|&p| matches!(world.fish[p].activity, Activity::Territorial { .. }))
        };

        let phase = nest.incubate_secs + nest.guard_left.unwrap_or(0.0);
        for (slot, &p) in parents.iter().enumerate() {
            let activity = self.fish[p].activity;
            match activity {
                Activity::Territorial { intruder, left } => {
                    let left = left - dt;
                    let at = self
                        .fish
                        .iter()
                        .find(|f| f.id == intruder && f.is_alive())
                        .map(|f| (f.x, f.y));
                    match at {
                        Some((ix, iy))
                            if left > 0.0
                                && (ix - nest.x).hypot(iy - nest.y)
                                    <= radius * CHASE_GIVE_UP_FACTOR =>
                        {
                            let fish = &mut self.fish[p];
                            fish.activity = Activity::Territorial { intruder, left };
                            fish.activity_target = Some((ix, iy));
                            if (fish.x - ix).hypot(fish.y - iy) <= REPEL_REACH {
                                self.drive_off(intruder, (nest.x, nest.y), radius);
                            }
                        }
                        _ => self.fish[p].activity = Activity::GuardingNest,
                    }
                }
                // Busy with a mate or still settling in: leave it be.
                Activity::Courting { .. } => continue,
                _ => {
                    // One parent chases at a time; a lone parent does both.
                    let free_to_chase = parents.len() == 1 || !chasing(self);
                    let nearest = intruders.iter().min_by(|a, b| {
                        let (px, py) = (self.fish[p].x, self.fish[p].y);
                        (a.1 - px)
                            .hypot(a.2 - py)
                            .total_cmp(&(b.1 - px).hypot(b.2 - py))
                    });
                    if let (true, Some(&(id, ix, iy))) = (free_to_chase, nearest) {
                        let fish = &mut self.fish[p];
                        fish.activity = Activity::Territorial {
                            intruder: id,
                            left: CHASE_SECS,
                        };
                        fish.activity_target = Some((ix, iy));
                    } else {
                        // Hover beside the clutch, fins fanning back and forth.
                        let side = if slot == 0 { -1.3 } else { 1.3 };
                        let fan = (phase * 4.0 + slot as f32).sin();
                        let fish = &mut self.fish[p];
                        fish.activity = Activity::GuardingNest;
                        fish.activity_target =
                            Some((nest.x + side + fan * 0.5, nest.y - 0.5 + fan * 0.3));
                    }
                }
            }
        }

        // Keep the fry close to home.
        if nest.hatched() {
            let mut rng_offsets = Vec::with_capacity(own_fry.len());
            for _ in &own_fry {
                rng_offsets.push((
                    self.rng.random_range(-3.0..=3.0),
                    self.rng.random_range(-1.5..=1.0),
                ));
            }
            for (fry_id, (ox, oy)) in own_fry.iter().zip(rng_offsets) {
                if let Some(fry) = self.fish.iter_mut().find(|f| f.id == *fry_id)
                    && fry.activity.is_routine()
                    && (fry.x - nest.x).hypot(fry.y - nest.y) > FRY_LEASH
                {
                    fry.set_wander_target(nest.x + ox, nest.y + oy, 4.0);
                }
            }
        }
    }

    /// A defender has caught up with an intruder: it flees the territory of
    /// `radius` around `nest`, and a hunter abandons its hunt.
    pub(super) fn drive_off(&mut self, intruder: u64, nest: (f32, f32), radius: f32) {
        let Some(fish) = self.fish.iter_mut().find(|f| f.id == intruder) else {
            return;
        };
        if matches!(fish.activity, Activity::Hunting { .. }) {
            fish.idle();
            fish.hunt_cooldown = REPELLED_HUNT_REST;
        } else if fish.activity.is_routine() {
            fish.idle();
        }
        let (dx, dy) = (fish.x - nest.0, fish.y - nest.1);
        let len = dx.hypot(dy).max(0.001);
        let flee = radius + 5.0;
        fish.set_wander_target(nest.0 + dx / len * flee, nest.1 + dy / len * flee, 6.0);
    }

    fn species_label(&self, species_id: &str) -> String {
        self.registry
            .species
            .get(species_id)
            .map_or_else(|| species_id.to_string(), |d| d.name.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::config::SimulationConfig;
    use crate::sim::entities::CreatureRef;

    fn config() -> SimulationConfig {
        SimulationConfig {
            hunger_decay: 0.0,
            ..Default::default()
        }
    }

    /// Two ready adult angelfish beside an Amazon Sword, and nothing else.
    fn angel_pair() -> World {
        let mut world =
            World::with_config_and_registry(100, 30, 23, config(), ContentRegistry::builtin());
        // Past the config file's clamp, so a pair courts within minutes.
        world.config.breeding_rate = 2_000.0;
        world.fish.clear();
        world.invertebrates.clear();
        world.plants.clear();
        world.decorations.clear();
        world.plant_at("amazon_sword", 50, Some(20.0));
        assert!(world.has_egg_laying_surface(), "the sword should be mature");
        for k in 0..2 {
            world.spawn_fish("angelfish", LifeStage::Adult, ColorVariant::Standard);
            let f = world.fish.last_mut().unwrap();
            f.x = 46.0 + k as f32 * 4.0;
            f.y = 15.0;
            f.hunger = 5.0;
            f.stress = 0.0;
        }
        world
    }

    fn calm(world: &mut World) {
        world.water_quality = 100.0;
        world.ammonia = 0.0;
        for f in &mut world.fish {
            if f.species_id == "angelfish" && f.life_stage == LifeStage::Adult {
                f.hunger = 5.0;
                f.stress = 0.0;
            }
        }
    }

    /// Step until the pair lays, returning the nest.
    fn until_laid(world: &mut World) -> FishNest {
        for _ in 0..40_000 {
            calm(world);
            world.step();
            if let Some(n) = world.nests.first() {
                return n.clone();
            }
        }
        panic!("the pair never laid");
    }

    #[test]
    fn pairs_bond_court_and_lay_eggs_on_a_leaf_then_guard_them() {
        let mut world = angel_pair();
        let ids = [world.fish[0].id, world.fish[1].id];
        let nest = until_laid(&mut world);
        assert_eq!(nest.parents, ids);
        assert!(nest.first_clutch);
        assert!(nest.eggs >= 1);
        assert_eq!(world.fish[0].mate, Some(ids[1]));
        assert_eq!(world.fish[1].mate, Some(ids[0]));
        // The eggs sit on the sword.
        let surfaces = world.egg_laying_surfaces();
        assert!(surfaces.iter().any(|s| (s.0 - nest.x).abs() < 0.01));
        assert!(world.notice().unwrap().contains("laid"));

        // The parents hover by the clutch, fanning.
        for _ in 0..300 {
            calm(&mut world);
            world.step();
        }
        for f in &world.fish[..2] {
            assert!(f.activity.is_parenting(), "{:?}", f.activity);
            assert!(
                (f.x - nest.x).hypot(f.y - nest.y) < 4.0,
                "parent strayed to ({}, {}) from nest ({}, {})",
                f.x,
                f.y,
                nest.x,
                nest.y
            );
            assert_eq!(
                world.fish_status(f),
                crate::sim::inspect::Status::GuardingNest
            );
        }
    }

    #[test]
    fn eggs_hatch_into_guarded_fry_and_parents_spare_them() {
        let mut world = angel_pair();
        until_laid(&mut world);
        world.config.breeding_rate = 0.0;
        let mut hatched = false;
        for _ in 0..((NEST_HATCH_SECS + 30.0) * 10.0) as u32 {
            calm(&mut world);
            world.step();
            hatched |= world.nests.first().is_some_and(FishNest::hatched);
        }
        assert!(hatched);
        let fry: Vec<_> = world
            .fish
            .iter()
            .filter(|f| f.life_stage == LifeStage::Fry)
            .collect();
        assert!(!fry.is_empty(), "no fry hatched");
        let nest = world.nests[0].clone();
        for f in &fry {
            assert_eq!(f.parents, Some(nest.parents));
            assert!(f.kin_grace_secs > 0.0);
        }
        assert_eq!(world.fish[0].clutches_laid, 1);
    }

    #[test]
    fn parents_chase_intruders_off_their_territory() {
        let mut world = angel_pair();
        let nest = until_laid(&mut world);
        world.config.breeding_rate = 0.0;
        world.spawn_fish("guppy", LifeStage::Adult, ColorVariant::Standard);
        let guppy = world.fish.last().unwrap().id;
        let mut chased = false;
        let mut max_dist: f32 = 0.0;
        for t in 0..1_500 {
            calm(&mut world);
            if t < 5 {
                let g = world.fish.iter_mut().find(|f| f.id == guppy).unwrap();
                g.x = nest.x + 2.0;
                g.y = nest.y;
            }
            world.step();
            chased |= world.fish.iter().any(|f| {
                matches!(f.activity, Activity::Territorial { intruder, .. } if intruder == guppy)
            });
            if chased {
                let g = world.fish.iter().find(|f| f.id == guppy).unwrap();
                max_dist = max_dist.max((g.x - nest.x).hypot(g.y - nest.y));
            }
        }
        assert!(chased, "nobody chased the guppy off the nest");
        assert!(
            max_dist > TERRITORY_RADIUS,
            "the guppy was never driven out (max {max_dist})"
        );
        // Only one parent chases at a time; the other keeps fanning.
        assert!(
            world.fish[..2]
                .iter()
                .any(|f| f.activity == Activity::GuardingNest
                    || matches!(f.activity, Activity::Territorial { .. }))
        );
    }

    #[test]
    fn guarding_parents_drive_hunters_off_their_fry() {
        let mut world = angel_pair();
        until_laid(&mut world);
        world.config.breeding_rate = 0.0;
        world.nests[0].incubate_secs = NEST_HATCH_SECS;
        world.step();
        let fry = world
            .fish
            .iter()
            .find(|f| f.life_stage == LifeStage::Fry)
            .expect("hatched")
            .id;
        world.spawn_fish("angelfish", LifeStage::Adult, ColorVariant::Gold);
        let rogue = world.fish.last().unwrap().id;
        let (nx, ny) = (world.nests[0].x, world.nests[0].y);
        let mut driven_off = false;
        for _ in 0..600 {
            calm(&mut world);
            {
                let r = world.fish.iter_mut().find(|f| f.id == rogue).unwrap();
                r.hunger = 90.0;
                if !driven_off {
                    r.activity = Activity::Hunting {
                        prey: CreatureRef::Fish(fry),
                        secs: 0.0,
                    };
                }
            }
            world.step();
            let r = world.fish.iter().find(|f| f.id == rogue).unwrap();
            if r.hunt_cooldown > 0.0 && r.activity == Activity::Idle {
                driven_off = true;
                break;
            }
            let _ = (nx, ny);
        }
        assert!(driven_off, "the parents never drove the hunter away");
    }

    #[test]
    fn stressed_first_time_parents_may_eat_their_clutch() {
        let mut eaten = 0;
        let mut experienced_eaten = 0;
        for seed in 0..12u64 {
            for experienced in [false, true] {
                let mut world = angel_pair();
                world.rng = rand::SeedableRng::seed_from_u64(seed);
                until_laid(&mut world);
                world.config.breeding_rate = 0.0;
                world.nests[0].first_clutch = !experienced;
                for _ in 0..((NEST_HATCH_SECS - 5.0) * 10.0) as u32 {
                    world.water_quality = 100.0;
                    for f in &mut world.fish[..2] {
                        f.stress = 80.0;
                        f.hunger = 5.0;
                        f.health = 100.0;
                    }
                    world.step();
                    if world.nests.is_empty() {
                        if experienced {
                            experienced_eaten += 1;
                        } else {
                            eaten += 1;
                        }
                        break;
                    }
                }
            }
        }
        assert!(eaten >= 1, "no stressed first-time pair ate its eggs");
        assert!(eaten < 12, "every first clutch was eaten");
        assert_eq!(experienced_eaten, 0, "experienced pairs keep their eggs");
    }

    #[test]
    fn calm_first_time_parents_keep_their_eggs() {
        let mut world = angel_pair();
        until_laid(&mut world);
        world.config.breeding_rate = 0.0;
        for _ in 0..((NEST_HATCH_SECS - 5.0) * 10.0) as u32 {
            calm(&mut world);
            world.step();
        }
        assert_eq!(world.nests.len(), 1, "calm parents shouldn't eat eggs");
    }

    #[test]
    fn bonded_mates_stay_faithful() {
        let mut world = angel_pair();
        until_laid(&mut world);
        let (a, b) = (world.fish[0].id, world.fish[1].id);
        world.nests.clear();
        for f in &mut world.fish {
            f.idle();
            f.breed_cooldown = 0.0;
        }
        // A third, single angelfish right beside the first.
        world.spawn_fish("angelfish", LifeStage::Adult, ColorVariant::Gold);
        let single = world.fish.last().unwrap().id;
        world.fish[2].x = world.fish[0].x + 1.0;
        world.fish[2].y = world.fish[0].y;
        world.fish[1].x = world.fish[0].x + 12.0;
        for _ in 0..20_000 {
            calm(&mut world);
            world.step();
            for f in &world.fish {
                if let Activity::Courting { partner, .. } = f.activity {
                    if f.id == a {
                        assert_eq!(partner, b, "a bonded fish courted another");
                    }
                    assert_ne!(partner, single, "the single courted a bonded fish");
                }
            }
        }
    }

    /// Two ready adults of an angelfish variant `id`, tweaked by `tweak`, in
    /// a bare tank with `decor` placed mid-tank.
    fn variant_pair(
        id: &str,
        decor: Option<&str>,
        tweak: impl FnOnce(&mut crate::content::FishSpeciesDef),
    ) -> World {
        let mut world = angel_pair();
        world.plants.clear();
        world.fish.clear();
        let mut def = world.registry.species.get("angelfish").unwrap().clone();
        def.id = id.into();
        tweak(&mut def);
        assert!(
            crate::content::Validate::problems(&def).is_empty(),
            "{:?}",
            crate::content::Validate::problems(&def)
        );
        world.registry.species.insert_for_test(def);
        if let Some(decor) = decor {
            world.place_decoration(decor, 50).expect("placed");
        }
        for k in 0..2 {
            world.spawn_fish(id, LifeStage::Adult, ColorVariant::Standard);
            let f = world.fish.last_mut().unwrap();
            f.x = 46.0 + k as f32 * 4.0;
            f.y = 15.0;
        }
        world
    }

    fn calm_all(world: &mut World) {
        world.water_quality = 100.0;
        world.ammonia = 0.0;
        for f in &mut world.fish {
            if f.life_stage == LifeStage::Adult {
                f.hunger = 5.0;
                f.stress = 0.0;
            }
        }
    }

    fn until_laid_any(world: &mut World) -> FishNest {
        for _ in 0..40_000 {
            calm_all(world);
            world.step();
            if let Some(n) = world.nests.first() {
                return n.clone();
            }
        }
        panic!("the pair never laid");
    }

    #[test]
    fn cave_spawners_need_a_cave_and_lay_in_it() {
        use crate::content::ReproductionMode;
        // No cave, no spawning.
        let mut world = variant_pair("kribensis", None, |d| {
            d.breeding.reproduction_mode = ReproductionMode::CaveSpawner;
        });
        for _ in 0..6_000 {
            calm_all(&mut world);
            world.step();
        }
        assert!(world.nests.is_empty(), "spawned with no cave");
        assert!(
            world
                .fish
                .iter()
                .all(|f| !matches!(f.activity, Activity::Courting { .. })),
            "courted with nowhere to lay"
        );

        let mut world = variant_pair("kribensis", Some("rock_cave"), |d| {
            d.breeding.reproduction_mode = ReproductionMode::CaveSpawner;
        });
        let nest = until_laid_any(&mut world);
        let caves = world.free_caves();
        assert!(caves.is_empty(), "the cave should now be taken");
        assert!(world.in_cover(nest.x, nest.y), "eggs laid inside the cave");
        assert!(world.notice().unwrap().contains("in a cave"));
    }

    #[test]
    fn bubble_nesters_build_at_the_surface() {
        let mut world = variant_pair("betta", None, |d| {
            d.breeding.reproduction_mode = crate::content::ReproductionMode::BubbleNester;
        });
        let nest = until_laid_any(&mut world);
        assert!(nest.y <= 0.5, "nest at y={}", nest.y);
        assert!(world.notice().unwrap().contains("bubble nest"));
    }

    #[test]
    fn unguarded_clutches_hatch_without_parents() {
        let mut world = variant_pair("scatter_angel", None, |d| {
            d.breeding.reproduction_mode = crate::content::ReproductionMode::EggScatterer;
            d.breeding.parental_care = crate::content::ParentalCare::None;
            d.breeding.inexperienced_clutch_eat_chance = 0.0;
        });
        until_laid_any(&mut world);
        world.config.breeding_rate = 0.0;
        assert!(
            world.fish.iter().all(|f| !f.activity.is_parenting()),
            "no parent guards scattered eggs"
        );
        // Even if both parents die, the eggs hatch.
        for f in &mut world.fish {
            f.die(crate::sim::entities::DeathCause::OldAge);
        }
        for _ in 0..((NEST_HATCH_SECS + 30.0) * 10.0) as u32 {
            world.step();
        }
        assert!(world.nests.is_empty());
        assert!(
            world
                .fish
                .iter()
                .any(|f| f.life_stage == LifeStage::Fry && f.is_alive())
        );
    }

    #[test]
    fn egg_fanners_stop_guarding_once_the_eggs_hatch() {
        let mut world = variant_pair("fanner", None, |d| {
            d.breeding.parental_care = crate::content::ParentalCare::FanAndGuardEggs;
        });
        world.plant_at("amazon_sword", 50, Some(20.0));
        until_laid_any(&mut world);
        world.config.breeding_rate = 0.0;
        assert!(world.fish[..2].iter().all(|f| f.activity.is_parenting()));
        world.nests[0].incubate_secs = NEST_HATCH_SECS;
        calm_all(&mut world);
        world.step();
        assert!(world.nests.is_empty(), "the nest is done at hatching");
        assert!(world.fish[..2].iter().all(|f| !f.activity.is_parenting()));
        assert!(world.fish.iter().any(|f| f.life_stage == LifeStage::Fry));
    }

    #[test]
    fn calm_species_never_eat_their_eggs() {
        let mut world = variant_pair("good_parent", None, |d| {
            d.breeding.inexperienced_clutch_eat_chance = 0.0;
        });
        world.plant_at("amazon_sword", 50, Some(20.0));
        until_laid_any(&mut world);
        world.config.breeding_rate = 0.0;
        for _ in 0..((NEST_HATCH_SECS - 5.0) * 10.0) as u32 {
            for f in &mut world.fish[..2] {
                f.stress = 90.0;
                f.hunger = 5.0;
                f.health = 100.0;
            }
            world.water_quality = 100.0;
            world.step();
        }
        assert_eq!(world.nests.len(), 1, "a zero eat chance keeps every clutch");
    }
}
