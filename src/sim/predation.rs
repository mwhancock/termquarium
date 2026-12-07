//! Predation and hiding, driven by each species' `[species.predation]`
//! traits.
//!
//! When [`SimulationConfig::predation_enabled`] is on, an adult or elder fish
//! hungrier than its `predation_hunger_threshold`, with no food in sight,
//! hunts within its `predation_radius`, as its `predation_style` allows:
//!
//! - `opportunistic_fry`: exposed fish fry and invertebrate hatchlings.
//! - `ambush_piscivore`: the same, plus juvenile shrimp; and, once properly
//!   hungry ([`HUNT_HUNGER`]), adult fish at least two size classes smaller.
//!   It creeps up slowly, unnoticed until it strikes from close range (see
//!   [`AMBUSH_STRIKE_RANGE`]).
//! - `snail_hunter`: fry, plus snails (shells and all) no bigger than itself
//!   and young shrimp.
//! - `none`: never hunts.
//!
//! What a hunter can swallow also depends on its `size_class` (see
//! [`bite_class`]): a tiny fish can't crack a baby snail's shell. Prey
//! sitting in plants or a decoration is protected, and fry dart for cover
//! when a hunter comes near. Parents leave their own fry alone for a grace
//! period after spawning.
//!
//! [`SimulationConfig::predation_enabled`]: crate::sim::config::SimulationConfig::predation_enabled

use rand::RngExt;

use crate::content::{FishSpeciesDef, PredationStyle, SpeciesClass};
use crate::sim::World;
use crate::sim::care::FORAGE_RADIUS;
use crate::sim::entities::{
    AMBUSH_STRIKE_RANGE, Activity, CreatureRef, Fish, LifeStage, valid_bounds,
};
use crate::sim::inspect::creature_name;
use crate::sim::invertebrates::{Invertebrate, InvertebrateKind, personal_offset};

/// Furthest a creature settles to either side of a shared cover spot.
const COVER_SPREAD: f32 = 2.0;
/// Hunger (0–100) above which an ambush piscivore goes after adult fish.
pub const HUNT_HUNGER: f32 = 70.0;
/// A hunter gives up once its hunger falls this far below its threshold.
const SATED_MARGIN: f32 = 15.0;
/// Sim seconds a hunter chases one target before giving up...
pub const HUNT_GIVE_UP_SECS: f32 = 25.0;
/// ...or stalks it, for an ambush predator.
pub const AMBUSH_GIVE_UP_SECS: f32 = 45.0;
/// A stalking predator goes unnoticed until it is this close.
const STALK_ALARM_RADIUS: f32 = 2.0;
/// Sim seconds a hunter rests after giving up before it hunts again.
pub const HUNT_REST_SECS: f32 = 60.0;
/// Hunger removed by eating a small creature.
pub const PREY_NUTRITION: f32 = 35.0;
/// A hunter catches its prey once its anchor is this close.
const CATCH_REACH: f32 = 1.3;
/// Fry flee for cover when a hunter comes this close.
pub const FRY_ALARM_RADIUS: f32 = 5.0;
/// How far, in cells, a fry flees when there is no cover to run to.
const FLEE_DISTANCE: f32 = 6.0;
/// Catches per hour for a hungry hunter with young in reach, before the
/// catch-up damping and cover.
pub const AWAY_CATCHES_PER_HOUR: f32 = 2.0;
/// Share of that left when the tank has plants or decorations to hide in.
pub const AWAY_EXPOSURE_WITH_COVER: f32 = 0.2;
/// An ambush piscivore takes adult fish at least this many size classes
/// smaller than itself.
const PISCIVORE_SIZE_GAP: u8 = 2;

/// Whether the species is a stalk-and-strike ambush hunter.
pub fn is_predator(def: &FishSpeciesDef) -> bool {
    def.predation.predation_style == PredationStyle::AmbushPiscivore
}

/// Whether the species hunts at all.
pub fn hunts(def: &FishSpeciesDef) -> bool {
    def.class == SpeciesClass::Fish && def.predation.predation_style != PredationStyle::None
}

/// How tough a hatchling or young creature this species can tackle, from 1
/// up: its size class rank (tiny 1 to large 4), plus one for an ambush
/// piscivore's big gape.
pub fn bite_class(def: &FishSpeciesDef) -> u8 {
    def.predation.size_class.rank() + u8::from(is_predator(def))
}

/// How far, in cells, a hunter of this species spots prey.
pub fn hunt_radius(def: &FishSpeciesDef) -> f32 {
    def.predation.predation_radius.max(0.0)
}

/// What kind of meal a creature makes, for deciding who may eat it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreyKind {
    /// A fish fry or soft hatchling: anyone hunting will take it.
    Hatchling,
    /// A young shrimp or a shelled baby snail: needs a big enough bite.
    Young,
    /// A shelled snail past the hatchling stage: snail hunters only.
    Shell,
    /// A grown fish of size class `rank`: ambush piscivores only.
    Fish { rank: u8 },
}

fn fish_prey(fish: &Fish, def: Option<&FishSpeciesDef>) -> Option<(PreyKind, u8)> {
    if !fish.is_alive() {
        return None;
    }
    if fish.life_stage == LifeStage::Fry {
        return Some((PreyKind::Hatchling, 1));
    }
    let rank = def?.predation.size_class.rank();
    Some((PreyKind::Fish { rank }, rank + 1))
}

fn invertebrate_prey(inv: &Invertebrate, def: Option<&FishSpeciesDef>) -> Option<(PreyKind, u8)> {
    if !inv.is_alive() {
        return None;
    }
    let rank = def.map_or(1, |d| d.predation.size_class.rank());
    match (inv.kind, inv.life_stage) {
        (InvertebrateKind::Shrimp, LifeStage::Fry) => Some((PreyKind::Hatchling, 1)),
        (InvertebrateKind::Snail, LifeStage::Fry) => Some((PreyKind::Young, 2)),
        (InvertebrateKind::Shrimp, LifeStage::Juvenile) => Some((PreyKind::Young, rank + 1)),
        (InvertebrateKind::Snail, _) => Some((PreyKind::Shell, rank)),
        _ => None,
    }
}

/// Whether an invertebrate is small enough to be hunted by an ordinary
/// (non-snail-hunting) fish.
pub fn invertebrate_is_vulnerable(inv: &Invertebrate) -> bool {
    matches!(
        invertebrate_prey(inv, None),
        Some((PreyKind::Hatchling | PreyKind::Young, _))
    )
}

/// A potential meal, snapshotted for one tick.
#[derive(Debug, Clone, Copy)]
struct Prey {
    who: CreatureRef,
    x: f32,
    y: f32,
    kind: PreyKind,
    toughness: u8,
    /// Parents still inside the kin grace period.
    protected_from: Option<[u64; 2]>,
}

impl Prey {
    /// Whether `hunter`, of species `def`, may eat this.
    fn edible_by(&self, hunter: &Fish, def: &FishSpeciesDef) -> bool {
        if self.who == CreatureRef::Fish(hunter.id)
            || self
                .protected_from
                .is_some_and(|parents| parents.contains(&hunter.id))
        {
            return false;
        }
        let style = def.predation.predation_style;
        let rank = def.predation.size_class.rank();
        match self.kind {
            PreyKind::Hatchling => style != PredationStyle::None,
            PreyKind::Young => {
                matches!(
                    style,
                    PredationStyle::AmbushPiscivore | PredationStyle::SnailHunter
                ) || (style == PredationStyle::OpportunisticFry
                    && self.toughness <= bite_class(def))
            }
            PreyKind::Shell => style == PredationStyle::SnailHunter && self.toughness <= rank,
            PreyKind::Fish { rank: prey } => {
                style == PredationStyle::AmbushPiscivore
                    && prey.saturating_add(PISCIVORE_SIZE_GAP) <= rank
            }
        }
    }

    /// How hungry a hunter of `def` must be to go after this.
    fn appetite(&self, def: &FishSpeciesDef) -> f32 {
        let threshold = def.predation.predation_hunger_threshold;
        match self.kind {
            PreyKind::Fish { .. } => threshold.max(HUNT_HUNGER),
            _ => threshold,
        }
    }
}

impl World {
    /// Whether a creature at `(x, y)` is hidden in a dense plant cluster or a decoration.
    pub fn in_cover(&self, x: f32, y: f32) -> bool {
        self.in_plant_cover(x, y)
            || self.in_decoration_cover(x, y)
            || self
                .obstacles
                .iter()
                .any(|o| x >= o.x && x <= o.x + o.width && y >= o.y && y <= o.y + o.height)
    }

    /// The closest spot in tall plants or a shelter decoration such as
    /// driftwood or a cave, if the tank has any.
    pub fn nearest_tall_cover(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let plant = self.nearest_plant_cover(x, y);
        let placed = self.nearest_decoration_cover(x, y);
        plant.into_iter().chain(placed).min_by(|a, b| {
            (a.0 - x)
                .hypot(a.1 - y)
                .total_cmp(&(b.0 - x).hypot(b.1 - y))
        })
    }

    /// The closest spot inside cover to `(x, y)`, if the tank has any.
    fn nearest_cover(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let plant = self.nearest_plant_cover(x, y);
        let placed = self.nearest_decoration_cover(x, y);
        let decor = self
            .obstacles
            .iter()
            .map(|o| (x.clamp(o.x, o.x + o.width), y.clamp(o.y, o.y + o.height)));
        plant.into_iter().chain(placed).chain(decor).min_by(|a, b| {
            (a.0 - x)
                .hypot(a.1 - y)
                .total_cmp(&(b.0 - x).hypot(b.1 - y))
        })
    }

    /// Shift a shared cover `spot` sideways by the creature's own offset, as
    /// long as the new place is still in cover.
    pub(super) fn spread_in_cover(&self, spot: (f32, f32), seed: u64) -> (f32, f32) {
        let offset = personal_offset(seed) * COVER_SPREAD;
        let max_x = f32::from(self.width.saturating_sub(1));
        [offset, -offset]
            .into_iter()
            .map(|dx| (spot.0 + dx, spot.1))
            .find(|&(x, y)| x >= 0.0 && x <= max_x && self.in_cover(x, y))
            .unwrap_or(spot)
    }

    /// Every creature that might make a meal and is not currently in cover.
    fn exposed_prey(&self) -> Vec<Prey> {
        self.all_prey()
            .into_iter()
            .filter(|p| !self.in_cover(p.x, p.y))
            .collect()
    }

    /// Every creature that might make a meal, wherever it is.
    fn all_prey(&self) -> Vec<Prey> {
        let species = |id: &str| self.registry.species.get(id);
        let fish = self.fish.iter().filter_map(|f| {
            let (kind, toughness) = fish_prey(f, species(&f.species_id))?;
            Some(Prey {
                who: CreatureRef::Fish(f.id),
                x: f.x,
                y: f.y,
                kind,
                toughness,
                protected_from: f.parents.filter(|_| f.kin_grace_secs > 0.0),
            })
        });
        let invertebrates = self.invertebrates.iter().filter_map(|i| {
            let (kind, toughness) = invertebrate_prey(i, species(&i.species_id))?;
            Some(Prey {
                who: CreatureRef::Invertebrate(i.id),
                x: i.x,
                y: i.y,
                kind,
                toughness,
                protected_from: None,
            })
        });
        fish.chain(invertebrates).collect()
    }

    /// Catch-up after time away: over `dt` sim seconds, each hungry, fit
    /// hunter may pick off one fry or young invertebrate it could eat, at
    /// [`AWAY_CATCHES_PER_HOUR`] scaled by `rate`. Nothing is stalked while
    /// nobody watches, so grown fish and shelled snails are left alone, and a
    /// tank with any plant or decoration cover keeps most of its young hidden
    /// ([`AWAY_EXPOSURE_WITH_COVER`]). Returns `(hunter, meal)` descriptions.
    pub(super) fn hunt_away(&mut self, dt: f32, rate: f32) -> Vec<(String, String)> {
        let mut meals = Vec::new();
        if !self.config.predation_enabled
            || dt <= 0.0
            || !dt.is_finite()
            || !rate.is_finite()
            || rate <= 0.0
            || self.width == 0
            || self.water_rows() == 0
        {
            return meals;
        }
        let hours = dt / 3600.0;
        let has_cover = !self.obstacles.is_empty() || self.nearest_tall_cover(0.0, 0.0).is_some();
        let exposure = if has_cover {
            AWAY_EXPOSURE_WITH_COVER
        } else {
            1.0
        };
        let p_catch = f64::from(1.0 - (-AWAY_CATCHES_PER_HOUR * rate * exposure * hours).exp())
            .clamp(0.0, 1.0);
        let hunters: Vec<u64> = self
            .fish
            .iter()
            .filter(|f| {
                f.is_alive()
                    && f.sickness.is_none()
                    && f.hunt_cooldown <= 0.0
                    && matches!(f.life_stage, LifeStage::Adult | LifeStage::Elder)
                    && self.registry.species.get(&f.species_id).is_some_and(|d| {
                        hunts(d) && f.hunger > d.predation.predation_hunger_threshold
                    })
            })
            .map(|f| f.id)
            .collect();
        for hunter_id in hunters {
            if p_catch <= 0.0 || !self.rng.random_bool(p_catch) {
                continue;
            }
            let Some(hunter) = self.fish.iter().find(|f| f.id == hunter_id && f.is_alive()) else {
                continue;
            };
            let Some(def) = self.registry.species.get(&hunter.species_id) else {
                continue;
            };
            let options: Vec<CreatureRef> = self
                .all_prey()
                .into_iter()
                .filter(|p| matches!(p.kind, PreyKind::Hatchling | PreyKind::Young))
                .filter(|p| p.edible_by(hunter, def) && hunter.hunger > p.appetite(def))
                .map(|p| p.who)
                .collect();
            if options.is_empty() {
                continue;
            }
            let pick = options[self.rng.random_range(0..options.len())];
            let who = format!(
                "{} the {}",
                creature_name(hunter.seed),
                def.name.to_lowercase()
            );
            let Some(meal) = self.remove_prey(pick) else {
                continue;
            };
            if let Some(hunter) = self.fish.iter_mut().find(|f| f.id == hunter_id) {
                hunter.hunger = (hunter.hunger - PREY_NUTRITION).max(0.0);
                hunter.starving_secs = 0.0;
                hunter.hunt_cooldown = HUNT_REST_SECS;
                hunter.idle();
            }
            meals.push((who, meal));
        }
        meals
    }

    /// Start, continue or abandon hunts, and send threatened fry to cover.
    pub(super) fn update_predation(&mut self, dt: f32) {
        if !self.config.predation_enabled {
            for fish in &mut self.fish {
                if matches!(
                    fish.activity,
                    Activity::Hunting { .. } | Activity::Sheltering
                ) {
                    fish.idle();
                }
            }
            return;
        }
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        self.update_hunters(dt);
        self.update_shelterers();
    }

    fn update_hunters(&mut self, dt: f32) {
        let prey = self.exposed_prey();
        let flakes: Vec<(f32, f32)> = self.food.iter().map(|f| (f.x, f.y)).collect();
        let flakes_near = |x: f32, y: f32| {
            flakes
                .iter()
                .any(|&(fx, fy)| (fx - x).hypot(fy - y) <= FORAGE_RADIUS)
        };
        let registry = &self.registry;
        for fish in &mut self.fish {
            if !fish.is_alive() {
                continue;
            }
            let Some(def) = registry.species.get(&fish.species_id) else {
                continue;
            };
            if !hunts(def) {
                if matches!(fish.activity, Activity::Hunting { .. }) {
                    fish.idle();
                }
                continue;
            }
            let radius = hunt_radius(def);
            let threshold = def.predation.predation_hunger_threshold;
            let sated = (threshold - SATED_MARGIN).max(0.0);
            let give_up = if is_predator(def) {
                AMBUSH_GIVE_UP_SECS
            } else {
                HUNT_GIVE_UP_SECS
            };
            let fit = fish.sickness.is_none()
                && matches!(fish.life_stage, LifeStage::Adult | LifeStage::Elder);
            match fish.activity {
                Activity::Hunting { prey: target, secs } => {
                    let keen = fit && fish.hunger > sated && !flakes_near(fish.x, fish.y);
                    // Prey slipping into cover or far away is lost.
                    let found = prey.iter().find(|p| {
                        p.who == target
                            && p.edible_by(fish, def)
                            && (p.x - fish.x).hypot(p.y - fish.y) <= radius * 1.5
                    });
                    let elapsed = secs + dt;
                    match found {
                        Some(p) if keen && elapsed < give_up => {
                            fish.activity = Activity::Hunting {
                                prey: target,
                                secs: elapsed,
                            };
                            fish.activity_target = Some((p.x, p.y));
                        }
                        Some(_) if keen => {
                            fish.idle();
                            fish.hunt_cooldown = HUNT_REST_SECS;
                        }
                        _ => fish.idle(),
                    }
                }
                activity if activity.is_routine() => {
                    if !fit
                        || fish.hunger <= threshold
                        || fish.hunt_cooldown > 0.0
                        || flakes_near(fish.x, fish.y)
                    {
                        continue;
                    }
                    let nearest = prey
                        .iter()
                        .filter(|p| p.edible_by(fish, def))
                        .filter(|p| fish.hunger > p.appetite(def))
                        .map(|p| (p, (p.x - fish.x).hypot(p.y - fish.y)))
                        .filter(|&(_, d)| d <= radius)
                        .min_by(|a, b| a.1.total_cmp(&b.1));
                    if let Some((p, _)) = nearest {
                        fish.forage_target = None;
                        fish.activity = Activity::Hunting {
                            prey: p.who,
                            secs: 0.0,
                        };
                        fish.activity_target = Some((p.x, p.y));
                    }
                }
                _ => {}
            }
        }
    }

    /// Fry with a hunter nearby swim for cover; they relax once it's gone.
    /// A stalking ambush predator goes unnoticed until it is very close or
    /// strikes.
    fn update_shelterers(&mut self) {
        let hunters: Vec<(f32, f32, CreatureRef, f32)> = self
            .fish
            .iter()
            .filter_map(|f| match f.activity {
                Activity::Hunting { prey, .. } if f.is_alive() => {
                    let stalking = self
                        .registry
                        .species
                        .get(&f.species_id)
                        .is_some_and(is_predator)
                        && self.position_of(prey).is_some_and(|(px, py)| {
                            (px - f.x).hypot(py - f.y) > AMBUSH_STRIKE_RANGE
                        });
                    let alarm = if stalking {
                        STALK_ALARM_RADIUS
                    } else {
                        FRY_ALARM_RADIUS
                    };
                    Some((f.x, f.y, prey, alarm))
                }
                _ => None,
            })
            .collect();
        for i in 0..self.fish.len() {
            let fish = &self.fish[i];
            if !fish.is_vulnerable() {
                if fish.activity == Activity::Sheltering {
                    self.fish[i].idle();
                }
                continue;
            }
            let me = CreatureRef::Fish(fish.id);
            let threat = hunters
                .iter()
                .filter(|h| {
                    let d = (h.0 - fish.x).hypot(h.1 - fish.y);
                    d <= h.3 || (h.2 == me && h.3 >= FRY_ALARM_RADIUS)
                })
                .min_by(|a, b| {
                    (a.0 - fish.x)
                        .hypot(a.1 - fish.y)
                        .total_cmp(&(b.0 - fish.x).hypot(b.1 - fish.y))
                });
            let Some(&(hx, hy, _, _)) = threat else {
                if fish.activity == Activity::Sheltering {
                    self.fish[i].idle();
                }
                continue;
            };
            let (x, y) = (fish.x, fish.y);
            let seed = fish.seed;
            let cover = self
                .nearest_cover(x, y)
                .map(|c| self.spread_in_cover(c, seed));
            let target = cover.unwrap_or_else(|| {
                // Nowhere to hide: swim directly away from the hunter.
                let (dx, dy) = (x - hx, y - hy);
                let len = dx.hypot(dy).max(0.001);
                (x + dx / len * FLEE_DISTANCE, y + dy / len * FLEE_DISTANCE)
            });
            let def = self.registry.species.get(&self.fish[i].species_id);
            let fish = &mut self.fish[i];
            // Fry bolt the moment a hunter closes in, not while they stay hidden.
            if fish.activity != Activity::Sheltering
                && let Some(def) = def
            {
                fish.spook(def);
            }
            fish.forage_target = None;
            fish.activity = Activity::Sheltering;
            fish.activity_target = Some(target);
        }
    }

    /// Hunters within reach of their prey eat it.
    pub(super) fn resolve_catches(&mut self) {
        if !self.config.predation_enabled {
            return;
        }
        let water_rows = self.water_rows();
        let mut meals: Vec<(u64, CreatureRef)> = Vec::new();
        for hunter in &self.fish {
            let Activity::Hunting { prey, .. } = hunter.activity else {
                continue;
            };
            if !hunter.is_alive() || meals.iter().any(|m| m.1 == prey) {
                continue;
            }
            let Some((px, py)) = self.position_of(prey) else {
                continue;
            };
            if self.in_cover(px, py) {
                continue;
            }
            let species = self.registry.species.get(&hunter.species_id);
            let (min_x, max_x, min_y, max_y) =
                valid_bounds(self.width, water_rows, species, hunter.life_stage);
            let (cx, cy) = (px.clamp(min_x, max_x), py.clamp(min_y, max_y));
            if (hunter.x - cx).hypot(hunter.y - cy) <= CATCH_REACH {
                meals.push((hunter.id, prey));
            }
        }

        for (hunter_id, prey) in meals {
            let Some(meal) = self.remove_prey(prey) else {
                continue;
            };
            let Some(hunter) = self.fish.iter_mut().find(|f| f.id == hunter_id) else {
                continue;
            };
            hunter.hunger = (hunter.hunger - PREY_NUTRITION).max(0.0);
            hunter.starving_secs = 0.0;
            hunter.idle();
            let name = creature_name(hunter.seed);
            let species = self
                .registry
                .species
                .get(&hunter.species_id)
                .map_or_else(|| "fish".to_string(), |d| d.name.clone());
            self.notify(format!("{name} the {species} ate {meal}"));
        }
    }

    /// Where a creature is, if it is still in the tank.
    pub fn position_of(&self, who: CreatureRef) -> Option<(f32, f32)> {
        match who {
            CreatureRef::Fish(id) => self.fish.iter().find(|f| f.id == id).map(|f| (f.x, f.y)),
            CreatureRef::Invertebrate(id) => self
                .invertebrates
                .iter()
                .find(|i| i.id == id)
                .map(|i| (i.x, i.y)),
        }
    }

    /// Take an eaten creature out of the tank, describing it ("a neon tetra fry").
    fn remove_prey(&mut self, who: CreatureRef) -> Option<String> {
        let (species_id, kind, stage) = match who {
            CreatureRef::Fish(id) => {
                let i = self.fish.iter().position(|f| f.id == id)?;
                let fish = self.fish.remove(i);
                (fish.species_id, None, fish.life_stage)
            }
            CreatureRef::Invertebrate(id) => {
                let i = self.invertebrates.iter().position(|v| v.id == id)?;
                let inv = self.invertebrates.remove(i);
                (inv.species_id, Some(inv.kind), inv.life_stage)
            }
        };
        let name = self
            .registry
            .species
            .get(&species_id)
            .map_or_else(|| species_id.clone(), |d| d.name.to_lowercase());
        Some(match kind {
            None if stage == LifeStage::Fry => format!("a {name} fry"),
            None => format!("a {name}"),
            Some(_) if stage == LifeStage::Fry => format!("a baby {name}"),
            Some(_) if stage == LifeStage::Juvenile => format!("a young {name}"),
            Some(_) => format!("a {name}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::config::SimulationConfig;
    use crate::sim::entities::ColorVariant;

    fn config(predation_enabled: bool) -> SimulationConfig {
        SimulationConfig {
            predation_enabled,
            hunger_decay: 0.0,
            breeding_rate: 0.0,
            ..Default::default()
        }
    }

    /// An empty tank with no plants, so nothing can hide.
    fn bare_tank(predation_enabled: bool) -> World {
        let mut world = World::with_config_and_registry(
            80,
            24,
            17,
            config(predation_enabled),
            ContentRegistry::builtin(),
        );
        world.fish.clear();
        world.invertebrates.clear();
        world.plants.clear();
        world.decorations.clear();
        world
    }

    fn add_fish(world: &mut World, species: &str, stage: LifeStage, x: f32, y: f32) -> u64 {
        let id = world
            .spawn_fish(species, stage, ColorVariant::Standard)
            .unwrap();
        let f = world.fish.last_mut().unwrap();
        f.x = x;
        f.y = y;
        id
    }

    fn hungry(world: &mut World, id: u64) {
        world.fish.iter_mut().find(|f| f.id == id).unwrap().hunger = 90.0;
    }

    fn run_until_eaten(world: &mut World, prey: CreatureRef, ticks: u32) -> bool {
        for _ in 0..ticks {
            world.step();
            if world.position_of(prey).is_none() {
                return true;
            }
        }
        false
    }

    #[test]
    fn hungry_adult_hunts_and_eats_exposed_fry() {
        let mut world = bare_tank(true);
        let angel = add_fish(&mut world, "angelfish", LifeStage::Adult, 20.0, 10.0);
        let fry = add_fish(&mut world, "neon_tetra", LifeStage::Fry, 26.0, 10.0);
        hungry(&mut world, angel);
        world.step();
        assert!(matches!(
            world.fish.iter().find(|f| f.id == angel).unwrap().activity,
            Activity::Hunting { prey, .. } if prey == CreatureRef::Fish(fry)
        ));
        assert!(run_until_eaten(&mut world, CreatureRef::Fish(fry), 2_000));
        let hunter = world.fish.iter().find(|f| f.id == angel).unwrap();
        assert!(hunter.hunger < 90.0 - PREY_NUTRITION + 1.0);
        assert_eq!(hunter.activity, Activity::Idle);
        assert!(world.notice().unwrap().contains("ate a neon tetra fry"));
    }

    #[test]
    fn predation_can_be_disabled() {
        let mut world = bare_tank(false);
        let angel = add_fish(&mut world, "angelfish", LifeStage::Adult, 20.0, 10.0);
        let fry = add_fish(&mut world, "neon_tetra", LifeStage::Fry, 22.0, 10.0);
        hungry(&mut world, angel);
        assert!(!run_until_eaten(&mut world, CreatureRef::Fish(fry), 2_000));
        assert!(world.fish.iter().all(|f| f.activity == Activity::Idle));
    }

    #[test]
    fn well_fed_juveniles_and_fish_near_flakes_do_not_hunt() {
        let mut world = bare_tank(true);
        let calm = add_fish(&mut world, "angelfish", LifeStage::Adult, 20.0, 10.0);
        let young = add_fish(&mut world, "angelfish", LifeStage::Juvenile, 40.0, 10.0);
        let fed = add_fish(&mut world, "angelfish", LifeStage::Adult, 60.0, 10.0);
        add_fish(&mut world, "neon_tetra", LifeStage::Fry, 22.0, 10.0);
        add_fish(&mut world, "neon_tetra", LifeStage::Fry, 42.0, 10.0);
        add_fish(&mut world, "neon_tetra", LifeStage::Fry, 62.0, 10.0);
        // Well fed: below even an angelfish's appetite for tiny fry.
        world.fish.iter_mut().find(|f| f.id == calm).unwrap().hunger = 30.0;
        hungry(&mut world, young);
        hungry(&mut world, fed);
        world.feed(crate::content::FoodKind::Flakes);
        for flake in &mut world.food {
            flake.x = 60.0;
            flake.y = 5.0;
        }
        world.step();
        assert!(
            world
                .fish
                .iter()
                .all(|f| !matches!(f.activity, Activity::Hunting { .. })),
            "nobody here should hunt"
        );
    }

    #[test]
    fn plants_protect_fry_and_fry_flee_into_them() {
        let mut world = bare_tank(true);
        world.resize(80, 24);
        world.plant_at("vallisneria", 30, Some(8.0));
        let bottom = f32::from(world.water_rows() - 1);
        assert!(world.in_cover(30.0, bottom - 2.0));
        assert!(!world.in_cover(30.0, 1.0));
        assert!(!world.in_cover(40.0, bottom));

        // A hidden fry is not a target.
        let angel = add_fish(
            &mut world,
            "angelfish",
            LifeStage::Adult,
            24.0,
            bottom - 3.0,
        );
        let hidden = add_fish(&mut world, "neon_tetra", LifeStage::Fry, 30.0, bottom - 2.0);
        hungry(&mut world, angel);
        world.update_predation(0.1);
        assert_eq!(
            world.fish.iter().find(|f| f.id == angel).unwrap().activity,
            Activity::Idle
        );

        // An exposed fry is chased, and bolts for the plant cover.
        let exposed = add_fish(&mut world, "neon_tetra", LifeStage::Fry, 27.0, bottom - 3.0);
        world.update_predation(0.1);
        assert!(matches!(
            world.fish.iter().find(|f| f.id == angel).unwrap().activity,
            Activity::Hunting { prey, .. } if prey == CreatureRef::Fish(exposed)
        ));
        let fry = world.fish.iter().find(|f| f.id == exposed).unwrap();
        assert_eq!(fry.activity, Activity::Sheltering);
        let (tx, ty) = fry.activity_target.unwrap();
        assert!((tx - 30.0).abs() <= COVER_SPREAD && world.in_cover(tx, ty));
        assert!(world.position_of(CreatureRef::Fish(hidden)).is_some());
    }

    #[test]
    fn parents_spare_their_own_fry_during_grace() {
        let mut world = bare_tank(true);
        let parent = add_fish(&mut world, "angelfish", LifeStage::Adult, 20.0, 10.0);
        let fry = add_fish(&mut world, "angelfish", LifeStage::Fry, 23.0, 10.0);
        hungry(&mut world, parent);
        {
            let f = world.fish.iter_mut().find(|f| f.id == fry).unwrap();
            f.parents = Some([parent, 999]);
            f.kin_grace_secs = 30.0;
        }
        world.update_predation(0.1);
        assert_eq!(
            world.fish.iter().find(|f| f.id == parent).unwrap().activity,
            Activity::Idle,
            "a parent must not hunt its own fry during the grace period"
        );
        world
            .fish
            .iter_mut()
            .find(|f| f.id == fry)
            .unwrap()
            .kin_grace_secs = 0.0;
        world.update_predation(0.1);
        assert!(matches!(
            world.fish.iter().find(|f| f.id == parent).unwrap().activity,
            Activity::Hunting { .. }
        ));
    }

    #[test]
    fn bigger_species_reach_further_and_bite_harder() {
        let reg = ContentRegistry::builtin();
        let get = |id| reg.species.get(id).unwrap();
        let (guppy, neon, angel) = (get("guppy"), get("neon_tetra"), get("angelfish"));
        assert!(hunt_radius(guppy) < hunt_radius(neon));
        assert!(hunt_radius(neon) < hunt_radius(angel));
        // Bite size follows size class, plus one for an ambush predator's gape.
        assert_eq!(bite_class(neon), 1);
        assert_eq!(bite_class(guppy), 2);
        assert_eq!(bite_class(angel), 4);

        // A tiny neon can't crack a baby snail, but an angelfish can.
        let mut world = bare_tank(true);
        let snail = world
            .spawn_invertebrate_at("mystery_snail", LifeStage::Fry, 30.0, 100.0)
            .unwrap();
        let bottom = f32::from(world.water_rows() - 1);
        let gup = add_fish(
            &mut world,
            "neon_tetra",
            LifeStage::Adult,
            28.0,
            bottom - 1.0,
        );
        hungry(&mut world, gup);
        world.update_predation(0.1);
        assert_eq!(world.fish[0].activity, Activity::Idle);
        // (Out of the way: a hungry angelfish would take the adult neon too.)
        world.fish.clear();
        let angel = add_fish(
            &mut world,
            "angelfish",
            LifeStage::Adult,
            26.0,
            bottom - 2.0,
        );
        hungry(&mut world, angel);
        world.update_predation(0.1);
        assert!(matches!(
            world.fish.iter().find(|f| f.id == angel).unwrap().activity,
            Activity::Hunting { prey, .. } if prey == CreatureRef::Invertebrate(snail)
        ));
        assert!(run_until_eaten(
            &mut world,
            CreatureRef::Invertebrate(snail),
            3_000
        ));
        assert!(world.notice().unwrap().contains("baby mystery snail"));
    }

    #[test]
    fn ambush_piscivores_take_much_smaller_adults_only_when_properly_hungry() {
        let mut world = bare_tank(true);
        let angel = add_fish(&mut world, "angelfish", LifeStage::Adult, 20.0, 10.0);
        let guppy = add_fish(&mut world, "guppy", LifeStage::Adult, 23.0, 10.0);
        let neon = add_fish(&mut world, "neon_tetra", LifeStage::Adult, 26.0, 10.0);
        let hunting = |w: &World| match w.fish.iter().find(|f| f.id == angel).unwrap().activity {
            Activity::Hunting { prey, .. } => Some(prey),
            _ => None,
        };
        // Peckish: past its threshold for fry, but adults need real hunger.
        world.fish[0].hunger = 55.0;
        world.update_predation(0.1);
        assert_eq!(hunting(&world), None);
        // Hungry: the tiny neon is fair game, the small guppy never is.
        world.fish[0].hunger = 90.0;
        world.update_predation(0.1);
        assert_eq!(hunting(&world), Some(CreatureRef::Fish(neon)));
        world.fish.retain(|f| f.id != neon);
        world.fish[0].idle();
        world.update_predation(0.1);
        assert_eq!(hunting(&world), None, "a guppy is too big for an angelfish");
        assert!(world.position_of(CreatureRef::Fish(guppy)).is_some());
    }

    #[test]
    fn snail_hunters_go_for_grown_snails_and_fish_that_dont_hunt_never_do() {
        let mut world = bare_tank(true);
        let mut puffer = world.registry.species.get("guppy").unwrap().clone();
        puffer.id = "pea_puffer".into();
        puffer.predation.predation_style = crate::content::PredationStyle::SnailHunter;
        puffer.predation.size_class = crate::content::SizeClass::Medium;
        puffer.predation.predation_hunger_threshold = 35.0;
        let mut peaceful = puffer.clone();
        peaceful.id = "peaceful".into();
        peaceful.predation.predation_style = crate::content::PredationStyle::None;
        world.registry.species.insert_for_test(puffer);
        world.registry.species.insert_for_test(peaceful);

        let bottom = f32::from(world.water_rows() - 1);
        let snail = world
            .spawn_invertebrate_at("mystery_snail", LifeStage::Adult, 30.0, bottom)
            .unwrap();
        let calm = add_fish(&mut world, "peaceful", LifeStage::Adult, 28.0, bottom - 1.0);
        world.fish[0].hunger = 95.0;
        world.update_predation(0.1);
        assert_eq!(
            world.fish[0].activity,
            Activity::Idle,
            "style `none` never hunts"
        );
        world.fish.retain(|f| f.id != calm);

        // Only moderately hungry, and still it goes for a full-grown snail.
        let hunter = add_fish(
            &mut world,
            "pea_puffer",
            LifeStage::Adult,
            28.0,
            bottom - 1.0,
        );
        world.fish[0].hunger = 45.0;
        world.update_predation(0.1);
        assert!(matches!(
            world.fish[0].activity,
            Activity::Hunting { prey, .. } if prey == CreatureRef::Invertebrate(snail)
        ));
        assert!(run_until_eaten(
            &mut world,
            CreatureRef::Invertebrate(snail),
            3_000
        ));
        assert!(world.fish.iter().any(|f| f.id == hunter));
    }

    #[test]
    fn hunters_give_up_and_rest() {
        let mut world = bare_tank(true);
        let angel = add_fish(&mut world, "angelfish", LifeStage::Adult, 10.0, 10.0);
        let fry = add_fish(&mut world, "neon_tetra", LifeStage::Fry, 16.0, 10.0);
        hungry(&mut world, angel);
        world.update_predation(0.1);
        assert!(matches!(world.fish[0].activity, Activity::Hunting { .. }));
        // Keep the fry just out of reach until the hunter tires.
        for _ in 0..((AMBUSH_GIVE_UP_SECS + 1.0) * 10.0) as u32 {
            world.update_predation(0.1);
            let (x, y) = (world.fish[0].x, world.fish[0].y);
            let f = world.fish.iter_mut().find(|f| f.id == fry).unwrap();
            f.x = x + 4.0;
            f.y = y;
        }
        assert_eq!(world.fish[0].activity, Activity::Idle);
        assert!(world.fish[0].hunt_cooldown > 0.0);
    }
}
