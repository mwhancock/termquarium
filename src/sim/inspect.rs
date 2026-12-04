//! Read-only views of single creatures for the inspector card: procedurally
//! generated names, a one-word behaviour status, and cycling through the
//! living creatures in the tank.

use crate::sim::World;
use crate::sim::entities::{Activity, ColorVariant, CreatureRef, Fish, LifeStage};
use crate::sim::invertebrates::Invertebrate;
use crate::sim::predation::invertebrate_is_vulnerable;

/// What a creature is doing, as shown on the inspector card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Cruising with nothing particular in mind.
    Wandering,
    /// Heading for food (or algae, or debris).
    Foraging,
    Courting,
    Hunting,
    /// A shrimp carrying eggs.
    Berried,
    /// A small creature sheltering in seaweed or a decoration.
    Hidden,
    Sick,
    Dead,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Wandering => "Wandering",
            Self::Foraging => "Foraging",
            Self::Courting => "Courting",
            Self::Hunting => "Hunting",
            Self::Berried => "Berried",
            Self::Hidden => "Hidden",
            Self::Sick => "Sick",
            Self::Dead => "Dead",
        }
    }
}

/// Everything the inspector card shows about one creature.
#[derive(Debug, Clone, PartialEq)]
pub struct CreatureInfo {
    pub who: CreatureRef,
    pub name: String,
    pub species_id: String,
    pub species_name: String,
    /// Age in real seconds at normal speed.
    pub age_secs: u64,
    pub life_stage: LifeStage,
    pub hunger: f32,
    pub health: f32,
    pub color_variant: ColorVariant,
    /// Fish only: 1 for bought fish, counting up for each bred generation.
    pub generation: Option<u32>,
    pub status: Status,
    pub x: f32,
    pub y: f32,
}

const NAME_START: &[&str] = &[
    "Bu", "Fi", "Gil", "Pip", "Mo", "Zu", "Ko", "Lu", "Bli", "Wo", "Ni", "Sa", "Ri", "To", "Pe",
    "Da", "Me", "Flo", "Squi", "Ta", "Su", "Gu", "Ju", "Ce",
];
const NAME_MIDDLE: &[&str] = &[
    "b", "bb", "l", "ll", "m", "nn", "p", "rr", "z", "g", "ck", "sh", "nk", "ff", "d",
];
const NAME_END: &[&str] = &[
    "les", "ly", "o", "ie", "y", "ster", "bert", "ina", "ette", "us", "a", "ix", "er", "um", "ins",
    "ey",
];

/// A short, pronounceable pet name such as "Bubbles" or "Pippins", stable
/// for a given seed.
pub fn creature_name(seed: u64) -> String {
    let h = super::hash(seed);
    let pick =
        |list: &[&'static str], shift: u32| list[((h >> shift) % list.len() as u64) as usize];
    let mut name = String::from(pick(NAME_START, 0));
    // One name in four skips the middle consonant for a softer sound.
    if !(h >> 48).is_multiple_of(4) {
        name.push_str(pick(NAME_MIDDLE, 16));
    }
    name.push_str(pick(NAME_END, 32));
    name
}

impl World {
    /// Every living creature, fish first, each group in id order.
    pub fn living_creatures(&self) -> Vec<CreatureRef> {
        let mut fish: Vec<u64> = self
            .fish
            .iter()
            .filter(|f| f.is_alive())
            .map(|f| f.id)
            .collect();
        fish.sort_unstable();
        let mut inverts: Vec<u64> = self
            .invertebrates
            .iter()
            .filter(|i| i.is_alive())
            .map(|i| i.id)
            .collect();
        inverts.sort_unstable();
        fish.into_iter()
            .map(CreatureRef::Fish)
            .chain(inverts.into_iter().map(CreatureRef::Invertebrate))
            .collect()
    }

    /// The living creature after (or before) `current`, wrapping around.
    /// Starts from the first (or last) when `current` is gone or `None`.
    pub fn cycle_creature(
        &self,
        current: Option<CreatureRef>,
        forward: bool,
    ) -> Option<CreatureRef> {
        let all = self.living_creatures();
        if all.is_empty() {
            return None;
        }
        let n = all.len();
        let next = match current.and_then(|c| all.iter().position(|&r| r == c)) {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None if forward => 0,
            None => n - 1,
        };
        Some(all[next])
    }

    /// Details for the inspector card, or `None` if the creature is gone.
    pub fn inspect(&self, who: CreatureRef) -> Option<CreatureInfo> {
        match who {
            CreatureRef::Fish(id) => self
                .fish
                .iter()
                .find(|f| f.id == id)
                .map(|f| self.fish_info(f)),
            CreatureRef::Invertebrate(id) => self
                .invertebrates
                .iter()
                .find(|i| i.id == id)
                .map(|i| self.invertebrate_info(i)),
        }
    }

    fn species_name(&self, species_id: &str) -> String {
        self.registry
            .species
            .get(species_id)
            .map_or_else(|| species_id.to_string(), |d| d.name.clone())
    }

    fn age_secs(&self, age_ticks: u64) -> u64 {
        age_ticks / u64::from(self.tick_rate.max(1))
    }

    pub fn fish_status(&self, fish: &Fish) -> Status {
        if !fish.is_alive() {
            Status::Dead
        } else if fish.is_sick() {
            Status::Sick
        } else {
            match fish.activity {
                Activity::Courting { .. } => Status::Courting,
                Activity::Hunting { .. } => Status::Hunting,
                Activity::Sheltering => Status::Hidden,
                Activity::Idle if fish.is_vulnerable() && self.in_cover(fish.x, fish.y) => {
                    Status::Hidden
                }
                Activity::Idle if fish.forage_target.is_some() => Status::Foraging,
                Activity::Idle => Status::Wandering,
            }
        }
    }

    pub fn invertebrate_status(&self, inv: &Invertebrate) -> Status {
        if !inv.is_alive() {
            Status::Dead
        } else if inv.berried {
            Status::Berried
        } else if invertebrate_is_vulnerable(inv) && self.in_cover(inv.x, inv.y) {
            Status::Hidden
        } else if inv.target.is_some() {
            Status::Foraging
        } else {
            Status::Wandering
        }
    }

    fn fish_info(&self, fish: &Fish) -> CreatureInfo {
        CreatureInfo {
            who: CreatureRef::Fish(fish.id),
            name: creature_name(fish.seed),
            species_id: fish.species_id.clone(),
            species_name: self.species_name(&fish.species_id),
            age_secs: self.age_secs(fish.age_ticks),
            life_stage: fish.life_stage,
            hunger: fish.hunger,
            health: fish.health,
            color_variant: fish.color_variant,
            generation: Some(fish.generation),
            status: self.fish_status(fish),
            x: fish.x,
            y: fish.y,
        }
    }

    fn invertebrate_info(&self, inv: &Invertebrate) -> CreatureInfo {
        CreatureInfo {
            who: CreatureRef::Invertebrate(inv.id),
            name: creature_name(inv.seed),
            species_id: inv.species_id.clone(),
            species_name: self.species_name(&inv.species_id),
            age_secs: self.age_secs(inv.age_ticks),
            life_stage: inv.life_stage,
            hunger: inv.hunger,
            health: inv.health,
            color_variant: ColorVariant::Standard,
            generation: None,
            status: self.invertebrate_status(inv),
            x: inv.x,
            y: inv.y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::entities::Sickness;

    #[test]
    fn names_are_stable_and_varied() {
        assert_eq!(creature_name(42), creature_name(42));
        let names: std::collections::HashSet<String> = (0..200).map(creature_name).collect();
        assert!(names.len() > 150, "only {} distinct names", names.len());
        for name in &names {
            assert!(name.len() >= 3 && name.chars().next().unwrap().is_uppercase());
        }
    }

    #[test]
    fn tab_cycles_through_living_creatures_and_wraps() {
        let mut world = World::with_seed(80, 24, 5);
        let all = world.living_creatures();
        assert_eq!(all.len(), world.fish.len() + world.invertebrates.len());

        let mut seen = Vec::new();
        let mut cur = None;
        for _ in 0..all.len() {
            cur = world.cycle_creature(cur, true);
            seen.push(cur.unwrap());
        }
        assert_eq!(seen, all);
        assert_eq!(world.cycle_creature(cur, true), Some(all[0]), "wraps");
        assert_eq!(
            world.cycle_creature(Some(all[0]), false),
            cur,
            "reverse wraps"
        );

        // Dead fish are skipped; a vanished selection restarts at the front.
        world.fish[0].die(crate::sim::entities::DeathCause::OldAge);
        assert!(
            !world
                .living_creatures()
                .contains(&CreatureRef::Fish(world.fish[0].id))
        );
        assert_eq!(
            world.cycle_creature(Some(CreatureRef::Fish(9_999)), true),
            world.living_creatures().first().copied()
        );
        world.fish.clear();
        world.invertebrates.clear();
        assert_eq!(world.cycle_creature(None, true), None);
    }

    #[test]
    fn inspect_reports_card_details_and_status() {
        let mut world = World::with_seed(80, 24, 6);
        let id = world.fish[0].id;
        let info = world.inspect(CreatureRef::Fish(id)).unwrap();
        assert_eq!(info.name, creature_name(world.fish[0].seed));
        assert_eq!(info.species_name, "Neon Tetra");
        assert_eq!(info.generation, Some(1));
        assert!(info.age_secs > 0);

        world.fish[0].sickness = Some(Sickness {
            severity: 0.5,
            treated: false,
        });
        assert_eq!(
            world.inspect(CreatureRef::Fish(id)).unwrap().status,
            Status::Sick
        );
        world.fish[0].sickness = None;
        world.fish[0].activity = Activity::Courting {
            partner: 2,
            secs: 0.0,
        };
        assert_eq!(world.fish_status(&world.fish[0]), Status::Courting);

        let shrimp = world
            .invertebrates
            .iter()
            .position(|i| i.species_id == "cherry_shrimp")
            .unwrap();
        world.invertebrates[shrimp].berried = true;
        let inv_id = world.invertebrates[shrimp].id;
        let info = world.inspect(CreatureRef::Invertebrate(inv_id)).unwrap();
        assert_eq!(info.status, Status::Berried);
        assert_eq!(info.generation, None);

        assert!(world.inspect(CreatureRef::Fish(9_999)).is_none());
    }
}
