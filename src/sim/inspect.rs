//! Read-only views of single creatures for the inspector card: procedurally
//! generated names, a one-word behaviour status, and cycling through the
//! living creatures in the tank.

use crate::content::SocialMode;
use crate::sim::World;
use crate::sim::behavior::LOW_OXYGEN;
use crate::sim::chemistry::{comfort_stress, is_bottom_dweller};
use crate::sim::entities::{Activity, ColorVariant, CreatureRef, Fish, LifeStage};
use crate::sim::invertebrates::Invertebrate;
use crate::sim::nutrition::POOR_DIET_VARIETY;
use crate::sim::predation::{invertebrate_is_vulnerable, is_predator};
use crate::sim::structures::ClimbPhase;
use crate::sim::surface::Contact;

/// What a creature is doing, as shown on the inspector card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Cruising alone with nothing particular in mind.
    Wandering,
    /// Swimming in a tight school, matching its schoolmates' heading.
    Schooling,
    /// Cruising in a loose group of its own kind.
    Shoaling,
    /// Heading for food (or algae, or debris).
    Foraging,
    /// Patrolling the substrate nose-down for sunken food.
    Sifting,
    /// Settled on the floor, a rock or a low leaf.
    Resting,
    /// Darting to the surface for a gulp of air.
    AirGulp,
    /// Frantic up-and-down swimming against the glass.
    GlassSurfing,
    /// Sheltering in plants or a decoration.
    Hiding,
    /// A sudden burst of speed after a fright, or to flee a hunter.
    Dashing,
    /// A brief, harmless chase with a schoolmate.
    Sparring,
    /// Sluggish and faded from stress.
    Lethargic,
    Courting,
    /// Fanning and watching over its eggs or fry.
    GuardingNest,
    /// Chasing a tankmate off its nest or territory.
    Territorial,
    /// Rasping algae off the glass, rocks or gravel.
    Grazing,
    /// Going after a long-finned tankmate's fins.
    FinNipping,
    /// Frolicking in a bubble stream.
    Playing,
    /// An opportunist chasing small prey.
    Hunting,
    /// A natural predator stalking small prey.
    AmbushHunting,
    /// A shrimp carrying eggs.
    Berried,
    /// Making its way up or down a plant or decoration.
    Climbing,
    /// Settled on a plant or decoration.
    Perching,
    Sick,
    Dead,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Wandering => "Wandering",
            Self::Schooling => "Schooling",
            Self::Shoaling => "Shoaling",
            Self::Foraging => "Foraging",
            Self::Sifting => "Sifting",
            Self::Resting => "Resting",
            Self::AirGulp => "Air Gulp",
            Self::GlassSurfing => "Glass Surfing",
            Self::Hiding => "Hiding",
            Self::Dashing => "Dashing",
            Self::Sparring => "Sparring",
            Self::Lethargic => "Lethargic",
            Self::Courting => "Courting",
            Self::GuardingNest => "Guarding Nest",
            Self::Territorial => "Territorial",
            Self::Grazing => "Grazing",
            Self::FinNipping => "Fin Nipping",
            Self::Playing => "Playing",
            Self::Hunting => "Hunting",
            Self::AmbushHunting => "Ambush Hunting",
            Self::Berried => "Berried",
            Self::Climbing => "Climbing",
            Self::Perching => "Perching",
            Self::Sick => "Sick",
            Self::Dead => "Dead",
        }
    }

    /// What this behaviour says about the tank, for the inspector card.
    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Wandering => "Exploring the tank. Calm, everyday behaviour.",
            Self::Schooling => {
                "Swimming in a tight, aligned school: the group feels secure and healthy."
            }
            Self::Shoaling => "Cruising loosely with its own kind: relaxed and comfortable.",
            Self::Foraging => "Heading for food it has spotted.",
            Self::Sifting => {
                "Snuffling the substrate for sunken food. Healthy behaviour for a bottom-sifter; keep the gravel clean."
            }
            Self::Resting => {
                "Resting on the floor, a rock, a leaf or in cover: settling down with its group, or sleeping outside its active hours. Normal and content."
            }
            Self::AirGulp => {
                "Dashing up for a gulp of air. The odd gulp is normal; frequent ones mean low oxygen or dirty water."
            }
            Self::GlassSurfing => {
                "Frantically swimming up and down the glass: shocked by a sudden change, or stressed by poor water."
            }
            Self::Hiding => {
                "Taking cover after a fright, from stress, or wary of big fish. Constant hiding means something is wrong."
            }
            Self::Dashing => {
                "Bolting in a burst of speed: spooked by a sudden fright or fleeing a hunter. Fish dash briefly, then need a breather."
            }
            Self::Sparring => "A brief, harmless chase between schoolmates. Lively, healthy fish.",
            Self::Lethargic => {
                "Sluggish with faded colour: the water is off or it is unwell. Check the water."
            }
            Self::Courting => "Courting a mate: well fed, healthy and in good water.",
            Self::GuardingNest => {
                "Fanning its eggs and guarding the brood. Keep the tank calm, or nervous first-time parents may eat them."
            }
            Self::Territorial => {
                "Chasing tankmates off its nest or territory. Normal for territorial and breeding fish; give it space and hiding spots."
            }
            Self::Grazing => {
                "Rasping algae off the glass and rocks: a free meal that keeps the tank clean."
            }
            Self::FinNipping => {
                "Nipping a slow, long-finned tankmate. Nippers act up when bored, crowded or underfed: keep them in a group, feed well, or rehome the victim."
            }
            Self::Playing => {
                "Riding and weaving through the bubbles. A sign of a contented, lively fish."
            }
            Self::Hunting => {
                "Hungry enough to chase small creatures. Feed more, or give the young cover."
            }
            Self::AmbushHunting => {
                "Stalking exposed fry, baby snails or shrimplets. Dense plants, moss and caves keep them safe."
            }
            Self::Berried => "Carrying eggs: a sign of stable, healthy water.",
            Self::Climbing => {
                "Clambering over plants and hardscape in search of a meal. Normal, busy behaviour."
            }
            Self::Perching => "Settled on a plant or decoration, picking it over. Content.",
            Self::Sick => "Ill. Treat with medicine (m) and fix the water.",
            Self::Dead => "Net it out (c) before it fouls the water.",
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
    /// Stress, `0.0..=100.0`.
    pub stress: f32,
    /// Fish only: how well-rounded its recent diet is, `0.0..=100.0`.
    pub nutrition_variety: Option<f32>,
    /// The thing most bothering it, or a note worth knowing (such as being
    /// in breeding condition).
    pub note: Option<String>,
    pub x: f32,
    pub y: f32,
    /// The glass or substrate it is clinging to, if any.
    pub contact: Contact,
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

    /// The worst thing about the water for `species_id`, if anything.
    fn water_concern(&self, species_id: &str) -> Option<String> {
        let def = self.registry.species.get(species_id)?;
        let bottom = is_bottom_dweller(&def.movement);
        comfort_stress(&def.stats, bottom, &self.chemistry())
            .1
            .map(|c| c.describe())
    }

    /// Whether the species gulps air at the surface.
    fn breathes_air(&self, species_id: &str) -> bool {
        self.registry
            .species
            .get(species_id)
            .is_some_and(|d| d.movement.surface_air_gulper)
    }

    /// "wants a group of 5+ (has 2)" for a fish kept with too few of its kind.
    fn group_note(&self, fish: &Fish) -> Option<String> {
        let def = self.registry.species.get(&fish.species_id)?;
        (self.social_stress(fish, def) > 0.0).then(|| {
            format!(
                "wants a group of {}+ (has {})",
                def.social.min_comfort_group_size,
                self.group_size(&fish.species_id)
            )
        })
    }

    /// The living creature nearest `(x, y)` within a few cells, for picking
    /// with the mouse.
    pub fn creature_at(&self, x: f32, y: f32) -> Option<CreatureRef> {
        const PICK_RADIUS: f32 = 3.0;
        let fish = self
            .fish
            .iter()
            .filter(|f| f.is_alive())
            .map(|f| (CreatureRef::Fish(f.id), f.x, f.y));
        let inverts = self
            .invertebrates
            .iter()
            .filter(|i| i.is_alive())
            .map(|i| (CreatureRef::Invertebrate(i.id), i.x, i.y));
        fish.chain(inverts)
            // Rows are about twice as tall as columns are wide.
            .map(|(who, cx, cy)| (who, (cx - x).hypot((cy - y) * 2.0)))
            .filter(|&(_, d)| d <= PICK_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(who, _)| who)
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
            return Status::Dead;
        }
        if fish.is_sick() {
            return Status::Sick;
        }
        if fish.is_dashing() {
            return Status::Dashing;
        }
        let def = self.registry.species.get(&fish.species_id);
        let sifts = def.is_some_and(|d| d.movement.bottom_sifter);
        let mode = def.map(|d| d.social.social_mode);
        match fish.activity {
            Activity::Courting { .. } => Status::Courting,
            Activity::Hunting { .. } if def.is_some_and(is_predator) => Status::AmbushHunting,
            Activity::Hunting { .. } => Status::Hunting,
            Activity::Sheltering | Activity::Hiding { .. } => Status::Hiding,
            Activity::Resting { .. } => Status::Resting,
            Activity::Sifting { .. } => Status::Sifting,
            Activity::AirGulp { .. } => Status::AirGulp,
            Activity::GlassSurfing { .. } => Status::GlassSurfing,
            Activity::Sparring { .. } => Status::Sparring,
            Activity::GuardingNest => Status::GuardingNest,
            Activity::Territorial { .. } => Status::Territorial,
            Activity::Grazing { .. } => Status::Grazing,
            Activity::FinNipping { .. } => Status::FinNipping,
            // Food on offer wins the fish's steering, so say so.
            Activity::Playing { .. } if fish.forage_target.is_none() => Status::Playing,
            Activity::Playing { .. } => Status::Foraging,
            Activity::Idle if fish.is_vulnerable() && self.in_cover(fish.x, fish.y) => {
                Status::Hiding
            }
            Activity::Idle if fish.is_lethargic() => Status::Lethargic,
            Activity::Idle if fish.forage_target.is_some() && sifts => Status::Sifting,
            Activity::Idle if fish.forage_target.is_some() => Status::Foraging,
            Activity::Idle => {
                let company = self.flock_of(fish).neighbors;
                match (company > 0, mode) {
                    (true, Some(SocialMode::TightSchool)) => Status::Schooling,
                    (true, Some(SocialMode::LooseGroup)) => Status::Shoaling,
                    _ => Status::Wandering,
                }
            }
        }
    }

    pub fn invertebrate_status(&self, inv: &Invertebrate) -> Status {
        if !inv.is_alive() {
            Status::Dead
        } else if inv.berried {
            Status::Berried
        } else if let Some(climb) = inv.climb.filter(|c| c.is_mounted()) {
            let grazes = self
                .registry
                .species
                .get(&inv.species_id)
                .is_some_and(|d| d.diet_profile.grazes_tank_algae);
            if grazes && self.algae_within_reach(inv) {
                Status::Grazing
            } else if climb.phase == ClimbPhase::Perch {
                Status::Perching
            } else {
                Status::Climbing
            }
        } else if invertebrate_is_vulnerable(inv) && self.in_cover(inv.x, inv.y) {
            Status::Hiding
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
            stress: fish.stress,
            nutrition_variety: Some(fish.nutrition_variety),
            note: if !fish.is_alive() {
                None
            } else if let Some(concern) = self.water_concern(&fish.species_id) {
                Some(concern)
            } else if fish.fin_damage >= 10.0 {
                Some("torn fins".to_string())
            } else if let Some(note) = self.group_note(fish) {
                Some(note)
            } else if self.breathes_air(&fish.species_id) && self.oxygen_level() < LOW_OXYGEN {
                Some("low oxygen".to_string())
            } else if self.temperature_swing() > crate::sim::behavior::TEMP_SWING_C {
                Some("sudden temperature swing".to_string())
            } else if let Some(nest) = self.nest_of(fish.id) {
                Some(if nest.hatched() {
                    "guarding fry".to_string()
                } else if nest.first_clutch {
                    format!("first clutch, {:.0}% incubated", nest.progress() * 100.0)
                } else {
                    format!("eggs {:.0}% incubated", nest.progress() * 100.0)
                })
            } else if fish.nutrition_variety < POOR_DIET_VARIETY {
                Some("poor diet".to_string())
            } else if fish.is_conditioned() {
                Some("in breeding condition".to_string())
            } else {
                fish.mate
                    .and_then(|m| self.fish.iter().find(|f| f.id == m))
                    .map(|mate| format!("bonded to {}", creature_name(mate.seed)))
            },
            x: fish.x,
            y: fish.y,
            contact: fish.contact,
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
            stress: inv.stress,
            nutrition_variety: None,
            note: inv
                .is_alive()
                .then(|| {
                    self.water_concern(&inv.species_id).or_else(|| {
                        let climb = inv.climb.filter(|c| c.is_mounted())?;
                        self.structures()
                            .into_iter()
                            .find(|s| s.host == climb.host)
                            .map(|s| format!("on the {}", s.name))
                    })
                })
                .flatten(),
            x: inv.x,
            y: inv.y,
            contact: inv.contact(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::entities::Sickness;

    #[test]
    fn statuses_map_from_behaviour_with_a_tooltip_each() {
        let mut world = World::with_seed(80, 24, 7);
        let angel = world
            .fish
            .iter()
            .position(|f| f.species_id == "angelfish")
            .unwrap();
        let cases = [
            (Activity::Resting { left: 5.0 }, Status::Resting),
            (Activity::Sifting { left: 5.0 }, Status::Sifting),
            (
                Activity::AirGulp {
                    rising: true,
                    left: 5.0,
                },
                Status::AirGulp,
            ),
            (Activity::Hiding { left: 5.0 }, Status::Hiding),
            (Activity::GuardingNest, Status::GuardingNest),
            (
                Activity::Territorial {
                    intruder: 1,
                    left: 1.0,
                },
                Status::Territorial,
            ),
            (
                Activity::Hunting {
                    prey: CreatureRef::Fish(1),
                    secs: 0.0,
                },
                Status::AmbushHunting,
            ),
        ];
        for (activity, status) in cases {
            world.fish[angel].activity = activity;
            assert_eq!(world.fish_status(&world.fish[angel]), status);
            assert!(status.tooltip().len() > 20, "{status:?} needs a tooltip");
        }
        // A guppy is an opportunist, not an ambush predator.
        world.spawn_fish("guppy", LifeStage::Adult, ColorVariant::Standard);
        let guppy = world.fish.len() - 1;
        world.fish[guppy].activity = world.fish[angel].activity;
        assert_eq!(world.fish_status(&world.fish[guppy]), Status::Hunting);
        assert_eq!(Status::AirGulp.label(), "Air Gulp");
        assert_eq!(Status::GuardingNest.label(), "Guarding Nest");
    }

    #[test]
    fn clicking_picks_the_nearest_creature() {
        let mut world = World::with_seed(80, 24, 8);
        let (x, y) = (world.fish[2].x, world.fish[2].y);
        for (k, f) in world.fish.iter_mut().enumerate() {
            if k != 2 {
                f.x = 70.0;
                f.y = 2.0;
            }
        }
        for inv in &mut world.invertebrates {
            inv.x = 70.0;
            inv.y = 2.0;
        }
        world.fish[2].x = x.clamp(10.0, 50.0);
        let (x, y) = (world.fish[2].x, y);
        assert_eq!(
            world.creature_at(x + 1.0, y),
            Some(CreatureRef::Fish(world.fish[2].id))
        );
        assert_eq!(world.creature_at(x + 20.0, (y + 8.0) % 20.0), None);
    }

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
