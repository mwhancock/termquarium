//! Opportunistic predation and hiding.
//!
//! When [`SimulationConfig::predation_enabled`] is on, a hungry adult or elder
//! fish with no flakes in sight may hunt the smallest creatures in the tank:
//! fish fry, baby snails and young shrimp. Bigger species see prey from
//! further away and can tackle tougher prey (see [`bite_class`]). Prey sitting
//! in seaweed or a decoration is protected, and fry dart for cover when a
//! hunter comes near. Parents leave their own fry alone for a grace period
//! after spawning.
//!
//! [`SimulationConfig::predation_enabled`]: crate::sim::config::SimulationConfig::predation_enabled

use crate::content::{FishSpeciesDef, Food};
use crate::sim::World;
use crate::sim::care::FORAGE_RADIUS;
use crate::sim::entities::{Activity, CreatureRef, Fish, LifeStage, valid_bounds};
use crate::sim::inspect::creature_name;
use crate::sim::invertebrates::{Invertebrate, InvertebrateKind};

/// An adult or elder fish starts hunting above this hunger (0–100).
pub const HUNT_HUNGER: f32 = 70.0;
/// A hunter gives up once its hunger falls below this.
const HUNT_SATED_HUNGER: f32 = 55.0;
/// Sim seconds a hunter chases one target before giving up.
pub const HUNT_GIVE_UP_SECS: f32 = 25.0;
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

/// A body-size score: the area of the species' adult sprite, in cells.
pub fn body_size(def: &FishSpeciesDef) -> f32 {
    (def.sprite.width() * def.sprite.height()).max(1) as f32
}

/// Whether the species is a natural hunter rather than an opportunist.
fn is_predator(def: &FishSpeciesDef) -> bool {
    def.behavior.predator || def.diet.contains(&Food::Fish)
}

/// How tough a prey this species can tackle, from 1 to 3.
///
/// Small fish (a guppy) manage only fry; mid-sized ones (a neon tetra or a
/// corydoras) can also crack a baby snail's shell; big ones and natural
/// predators also catch quick juvenile shrimp.
pub fn bite_class(def: &FishSpeciesDef) -> u8 {
    let size = body_size(def);
    let class = if size < 8.0 {
        1
    } else if size < 15.0 {
        2
    } else {
        3
    };
    if is_predator(def) {
        (class + 1).min(3)
    } else {
        class
    }
}

/// How far, in cells, a hunter of this species spots prey.
pub fn hunt_radius(def: &FishSpeciesDef) -> f32 {
    let base = (5.0 + body_size(def) * 0.5).min(16.0);
    if is_predator(def) { base * 1.5 } else { base }
}

/// How hard a creature is to eat, or `None` if it is too big to be prey.
fn fish_toughness(fish: &Fish) -> Option<u8> {
    fish.is_vulnerable().then_some(1)
}

fn invertebrate_toughness(inv: &Invertebrate) -> Option<u8> {
    if !inv.is_alive() {
        return None;
    }
    match (inv.kind, inv.life_stage) {
        (InvertebrateKind::Shrimp, LifeStage::Fry) => Some(1),
        (InvertebrateKind::Snail, LifeStage::Fry) => Some(2),
        (InvertebrateKind::Shrimp, LifeStage::Juvenile) => Some(3),
        _ => None,
    }
}

/// Whether an invertebrate is small enough to be hunted.
pub fn invertebrate_is_vulnerable(inv: &Invertebrate) -> bool {
    invertebrate_toughness(inv).is_some()
}

/// A potential meal, snapshotted for one tick.
#[derive(Debug, Clone, Copy)]
struct Prey {
    who: CreatureRef,
    x: f32,
    y: f32,
    toughness: u8,
    /// Parents still inside the kin grace period.
    protected_from: Option<[u64; 2]>,
}

impl Prey {
    fn edible_by(&self, hunter: &Fish, class: u8) -> bool {
        class >= self.toughness
            && self.who != CreatureRef::Fish(hunter.id)
            && !self
                .protected_from
                .is_some_and(|parents| parents.contains(&hunter.id))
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

    /// The closest spot inside cover to `(x, y)`, if the tank has any.
    fn nearest_cover(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let plant = self.nearest_plant_cover(x, y);
        let placed = self.nearest_decoration_cover(x, y);
        let decor = self
            .obstacles
            .iter()
            .map(|o| (x.clamp(o.x, o.x + o.width), y.clamp(o.y, o.y + o.height)));
        plant
            .into_iter()
            .chain(placed)
            .chain(decor)
            .min_by(|a, b| {
                (a.0 - x)
                    .hypot(a.1 - y)
                    .total_cmp(&(b.0 - x).hypot(b.1 - y))
            })
    }

    /// Every creature small enough to be eaten and not currently in cover.
    fn exposed_prey(&self) -> Vec<Prey> {
        let fish = self.fish.iter().filter_map(|f| {
            let toughness = fish_toughness(f)?;
            Some(Prey {
                who: CreatureRef::Fish(f.id),
                x: f.x,
                y: f.y,
                toughness,
                protected_from: f.parents.filter(|_| f.kin_grace_secs > 0.0),
            })
        });
        let invertebrates = self.invertebrates.iter().filter_map(|i| {
            Some(Prey {
                who: CreatureRef::Invertebrate(i.id),
                x: i.x,
                y: i.y,
                toughness: invertebrate_toughness(i)?,
                protected_from: None,
            })
        });
        fish.chain(invertebrates)
            .filter(|p| !self.in_cover(p.x, p.y))
            .collect()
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
            let class = bite_class(def);
            let radius = hunt_radius(def);
            let fit = fish.sickness.is_none()
                && matches!(fish.life_stage, LifeStage::Adult | LifeStage::Elder);
            match fish.activity {
                Activity::Hunting { prey: target, secs } => {
                    let keen =
                        fit && fish.hunger > HUNT_SATED_HUNGER && !flakes_near(fish.x, fish.y);
                    // Prey slipping into cover or far away is lost.
                    let found = prey.iter().find(|p| {
                        p.who == target
                            && p.edible_by(fish, class)
                            && (p.x - fish.x).hypot(p.y - fish.y) <= radius * 1.5
                    });
                    let elapsed = secs + dt;
                    match found {
                        Some(p) if keen && elapsed < HUNT_GIVE_UP_SECS => {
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
                Activity::Idle => {
                    if !fit
                        || fish.hunger <= HUNT_HUNGER
                        || fish.hunt_cooldown > 0.0
                        || flakes_near(fish.x, fish.y)
                    {
                        continue;
                    }
                    let nearest = prey
                        .iter()
                        .filter(|p| p.edible_by(fish, class))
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
                Activity::Courting { .. } | Activity::Sheltering => {}
            }
        }
    }

    /// Fry with a hunter nearby swim for cover; they relax once it's gone.
    fn update_shelterers(&mut self) {
        let hunters: Vec<(f32, f32, CreatureRef)> = self
            .fish
            .iter()
            .filter_map(|f| match f.activity {
                Activity::Hunting { prey, .. } if f.is_alive() => Some((f.x, f.y, prey)),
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
                .filter(|h| h.2 == me || (h.0 - fish.x).hypot(h.1 - fish.y) <= FRY_ALARM_RADIUS)
                .min_by(|a, b| {
                    (a.0 - fish.x)
                        .hypot(a.1 - fish.y)
                        .total_cmp(&(b.0 - fish.x).hypot(b.1 - fish.y))
                });
            let Some(&(hx, hy, _)) = threat else {
                if fish.activity == Activity::Sheltering {
                    self.fish[i].idle();
                }
                continue;
            };
            let (x, y) = (fish.x, fish.y);
            let target = self.nearest_cover(x, y).unwrap_or_else(|| {
                // Nowhere to hide: swim directly away from the hunter.
                let (dx, dy) = (x - hx, y - hy);
                let len = dx.hypot(dy).max(0.001);
                (x + dx / len * FLEE_DISTANCE, y + dy / len * FLEE_DISTANCE)
            });
            let fish = &mut self.fish[i];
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
        let (species_id, kind) = match who {
            CreatureRef::Fish(id) => {
                let i = self.fish.iter().position(|f| f.id == id)?;
                (self.fish.remove(i).species_id, None)
            }
            CreatureRef::Invertebrate(id) => {
                let i = self.invertebrates.iter().position(|v| v.id == id)?;
                let inv = self.invertebrates.remove(i);
                (inv.species_id, Some(inv.kind))
            }
        };
        let name = self
            .registry
            .species
            .get(&species_id)
            .map_or_else(|| species_id.clone(), |d| d.name.to_lowercase());
        Some(match kind {
            None => format!("a {name} fry"),
            Some(InvertebrateKind::Snail) => format!("a baby {name}"),
            Some(InvertebrateKind::Shrimp) => format!("a young {name}"),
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
        world.fish.iter_mut().find(|f| f.id == calm).unwrap().hunger = 60.0;
        hungry(&mut world, young);
        hungry(&mut world, fed);
        world.feed();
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
        assert_eq!(fry.activity_target.map(|t| t.0), Some(30.0));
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
        assert_eq!(bite_class(guppy), 1);
        assert_eq!(bite_class(neon), 2);
        assert_eq!(bite_class(angel), 3);

        // A guppy can't crack a baby snail, but an angelfish can.
        let mut world = bare_tank(true);
        let snail = world
            .spawn_invertebrate_at("mystery_snail", LifeStage::Fry, 30.0, 100.0)
            .unwrap();
        let bottom = f32::from(world.water_rows() - 1);
        let gup = add_fish(&mut world, "guppy", LifeStage::Adult, 28.0, bottom - 1.0);
        hungry(&mut world, gup);
        world.update_predation(0.1);
        assert_eq!(world.fish[0].activity, Activity::Idle);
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
    fn hunters_give_up_and_rest() {
        let mut world = bare_tank(true);
        let angel = add_fish(&mut world, "angelfish", LifeStage::Adult, 10.0, 10.0);
        let fry = add_fish(&mut world, "neon_tetra", LifeStage::Fry, 16.0, 10.0);
        hungry(&mut world, angel);
        world.update_predation(0.1);
        assert!(matches!(world.fish[0].activity, Activity::Hunting { .. }));
        // Keep the fry just out of reach until the hunter tires.
        for _ in 0..((HUNT_GIVE_UP_SECS + 1.0) * 10.0) as u32 {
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
