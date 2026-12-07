//! Everyday, species-typical behaviour, composed from each species' trait
//! tables ([`MovementDef`], [`SocialDef`], [`DietProfile`]) rather than from
//! its id:
//!
//! - **Schooling / shoaling** (`social_mode`). Each tick the world gathers
//!   every fish's [`Flock`] (same-species neighbours within `school_radius`,
//!   a bonded mate) and the fish blends its group's heading and centre into
//!   its own steering: `tight_school` fish match heading tightly,
//!   `loose_group` fish keep a loose company. Fewer of its kind in the tank
//!   than `min_comfort_group_size` stresses it ([`World::social_stress`]).
//! - **Daily rhythm** (`activity_cycle`). Outside its active hours a fish
//!   rests: a nocturnal one tucked into a cave or plants under the bright
//!   lights, a diurnal one on the floor or a perch at night (see
//!   [`crate::sim::daylight`]).
//! - **Sifting and perching** (`bottom_sifter`, `perch_on_hardscape`).
//!   Sifters patrol the floor nose-down; perchers settle in loose groups on
//!   rocks, slate, driftwood or low leaves.
//! - **Grazing** (`grazes_tank_algae`). A hungry grazer rasps algae off the
//!   glass and gravel, cleaning the tank as it feeds.
//! - **Air gulps** (`surface_air_gulper`). Now and then the fish darts to
//!   the surface and back, every `air_gulp_interval_ticks` on average and
//!   far more often when the water is short of oxygen (see
//!   [`World::oxygen_level`]).
//! - **Glass surfing** (`stress_glass_surf_threshold`). A sudden water
//!   change or temperature swing, or stress past the threshold, sends a fish
//!   frantically up and down the glass.
//! - **Hiding** (`shyness`). A fright, lasting stress, or much larger fish
//!   about when its group is small sends a shy fish into tall plants or
//!   driftwood; the shyer, the more readily.
//! - **Aggression** (`territorial_aggression`). Group fish have the odd
//!   brief, harmless sparring chase with their own kind; a
//!   `territorial_solitary` fish claims a patch and chases intruders off it.
//! - **Bubble play** (`plays_with_bubbles`). A contented, wide-awake fish
//!   may weave up through a nearby aerator stream or loose bubbles for a few
//!   seconds, easing its stress and earning a trickle of Tank Points.
//! - **Fin nipping** (`fin_nipper`, `long_finned`). A bored, crowded or
//!   underfed nipper goes after slower, long-finned tankmates, tearing their
//!   fins ([`Fish::fin_damage`]).
//!
//! Lethargy needs no state: a stressed fish swims slower
//! ([`Fish::lethargy_scale`]) and its colours fade.
//!
//! Pair bonds, nests and parental care live in `sim::nesting`.
//!
//! [`MovementDef`]: crate::content::MovementDef
//! [`SocialDef`]: crate::content::SocialDef
//! [`DietProfile`]: crate::content::DietProfile

use rand::RngExt;
use rand::SeedableRng;
use rand::rngs::SmallRng;

use crate::content::{ActivityCycle, FishSpeciesDef, SocialMode, SpeciesClass};
use crate::sim::World;
use crate::sim::daylight::LightPhase;
use crate::sim::entities::{Activity, Fish, Flock, LifeStage, sprite_extent, valid_bounds};
use crate::sim::invertebrates::MAX_TANK_POINTS;
use crate::sim::nesting::TERRITORY_RADIUS;
use crate::sim::nutrition::meal_value;

/// Air gulps come this many times more often in oxygen-starved water than
/// in clean water.
const AIR_GULP_LOW_OXYGEN_FACTOR: f32 = 10.0;
/// Below this oxygen level (0–1) the inspector warns about it.
pub const LOW_OXYGEN: f32 = 0.6;

/// Degrees from the recent average temperature that count as a swing.
pub const TEMP_SWING_C: f32 = 1.5;
/// Sim seconds over which the "recent average" temperature is taken.
const TEMP_BASELINE_SECS: f32 = 1200.0;
/// Glass-surfing bouts per hour during a temperature swing, and when
/// stressed past the species' threshold.
const SURF_SWING_PER_HOUR: f32 = 30.0;
const SURF_STRESS_PER_HOUR: f32 = 4.0;
/// Chance a glass-surfer surfs right after a water change. A shy fish
/// hides with a chance equal to its shyness.
const STARTLE_SURF_CHANCE: f64 = 0.5;
/// Chance a fish bolts in a dash when the whole tank is startled.
const STARTLE_DASH_CHANCE: f64 = 0.6;

/// A fully shy fish hides this often per hour once stressed beyond
/// [`hide_stress`]...
const HIDE_STRESS_PER_HOUR: f32 = 10.0;
/// ...and almost at once when outnumbered: much bigger fish within this
/// range and too few of its own kind around.
const HIDE_OUTNUMBERED_PER_HOUR: f32 = 150.0;
const BIG_FISH_RADIUS: f32 = 8.0;
/// A group smaller than this feels exposed, unless the species asks for a
/// bigger one (`min_comfort_group_size`).
pub const SAFE_SCHOOL: u8 = 3;
/// A fish this many size classes bigger counts as a big, scary fish.
const BIG_FISH_SIZE_GAP: u8 = 2;

/// Sparring bouts per hour per point of `territorial_aggression`.
const SPARS_PER_HOUR_PER_AGGRESSION: f32 = 40.0;
const SPAR_RANGE: f32 = 6.0;
/// Territorial chases per hour per point of aggression, while an intruder
/// is in the territory.
const TERRITORY_CHASES_PER_HOUR: f32 = 1200.0;
/// A territorial fish claims a cave or hardscape spot within this range.
const TERRITORY_CLAIM_RANGE: f32 = 20.0;
const CHASE_SECS: f32 = 6.0;
/// A chaser this close to an intruder drives it off.
const REPEL_REACH: f32 = 2.5;

/// Resting bouts and sifting patrols per hour for a wide-awake percher or
/// sifter at leisure...
const RESTS_PER_HOUR: f32 = 25.0;
const SIFTS_PER_HOUR: f32 = 35.0;
/// ...and rest bouts per hour for a fish outside its active hours, scaled
/// by how sleepy it is.
const SLEEPY_RESTS_PER_HOUR: f32 = 240.0;
/// Below this activity level a fish counts as out of its active hours.
const SLEEPY: f32 = 0.5;
/// A percher only settles down to rest below this hunger.
const REST_MAX_HUNGER: f32 = 50.0;
/// A percher joins a resting groupmate within this range.
const REST_GROUP_RADIUS: f32 = 15.0;

/// A grazer goes looking for algae above this hunger...
const GRAZE_HUNGER: f32 = 15.0;
/// ...within this range...
const GRAZE_RADIUS: f32 = 25.0;
/// ...and stops once this full.
const GRAZE_SATED_HUNGER: f32 = 3.0;
const GRAZES_PER_HOUR: f32 = 600.0;
/// Algae removed per second while grazing, and how close it must be.
const FISH_GRAZE_PER_SEC: f32 = 0.12;
const GRAZE_REACH: f32 = 1.6;
/// Hunger relief per unit of algae, before diet fit.
const FISH_ALGAE_NUTRITION: f32 = 30.0;

/// Fin-nipping urges per hour: a baseline from boredom, more in a crowded
/// tank, and more again when underfed.
const NIPS_BORED_PER_HOUR: f32 = 1.5;
const NIPS_CROWDED_PER_HOUR: f32 = 6.0;
const NIPS_UNDERFED_PER_HOUR: f32 = 8.0;
const NIP_UNDERFED_HUNGER: f32 = 50.0;
/// Remaining room (share of the cap) below which a tank counts as crowded.
const CROWDED_ROOM_SHARE: f32 = 0.25;
const NIP_RANGE: f32 = 12.0;
const NIP_REACH: f32 = 1.4;
/// Fin damage (0–100) and instant stress from one nip.
pub const NIP_DAMAGE: f32 = 20.0;
const NIP_STRESS: f32 = 10.0;

/// A player notices bubbles this close.
const PLAY_NOTICE_RADIUS: f32 = 15.0;
/// `bubble_play_chance` is rolled over this many sim seconds.
const PLAY_ROLL_SECS: f32 = 10.0;
/// Only a fish this content plays.
const PLAY_MAX_HUNGER: f32 = 50.0;
const PLAY_MAX_STRESS: f32 = 30.0;
const PLAY_MIN_HEALTH: f32 = 70.0;
/// How far either side of the stream a player weaves, and how quickly
/// (radians per sim second).
const PLAY_WEAVE: f32 = 2.0;
const PLAY_WEAVE_RATE: f32 = 2.5;
/// Stress eased per sim second spent in the bubbles...
const PLAY_RELIEF_PER_SEC: f32 = 0.2;
/// ...and Tank Points earned.
const PLAY_POINTS_PER_SEC: f64 = 0.01;
/// A player this close to the bubbles is in them.
const PLAY_REACH: f32 = 3.0;

/// Target stress for a fish with none of its kind around when it wants a
/// group, scaling down as the group fills out.
pub const LONELY_STRESS_MAX: f32 = 30.0;

/// What one fish's behaviour does this tick.
enum Change {
    Keep,
    Set(Activity, Option<(f32, f32)>),
    /// Back to wandering, with a pause before the next everyday behaviour.
    End {
        cooldown: f32,
    },
}

/// Something one fish does to another this tick, applied after every
/// fish has decided.
enum Effect {
    /// Chase `fish` out of the area around `from`.
    DriveOff {
        fish: u64,
        from: (f32, f32),
        radius: f32,
    },
    /// Nip `fish`'s fins.
    Nip { nipper: u64, fish: u64 },
}

/// Per-tick facts every fish's decision may need.
struct Snapshot {
    oxygen: f32,
    temp_swing: bool,
    startled: bool,
    light: LightPhase,
    crowded: bool,
    /// Places a percher can rest: rock perches, slate and low leaves.
    rest_spots: Vec<(f32, f32)>,
    /// Algae patches, `(x, y)`.
    algae: Vec<(f32, f32)>,
    /// Aerator stream mouths and loose bubbles, `(x, y)`.
    plumes: Vec<(f32, f32)>,
    bubbles: Vec<(f32, f32)>,
}

impl Snapshot {
    /// The nearest bubbles within notice of `fish`: how far off, and the
    /// point in them to make for. A stream reaches from its mouth to the
    /// surface, so it is met level with the fish.
    fn nearest_bubbles(&self, fish: &Fish) -> Option<(f32, (f32, f32))> {
        let streams = self.plumes.iter().map(|&(x, y)| (x, fish.y.min(y)));
        streams
            .chain(self.bubbles.iter().copied())
            .map(|(x, y)| ((x - fish.x).hypot(y - fish.y), (x, y)))
            .filter(|&(d, _)| d <= PLAY_NOTICE_RADIUS)
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

/// Whether `fish` is content and free enough to play.
fn in_a_playful_mood(fish: &Fish) -> bool {
    fish.sickness.is_none()
        && fish.forage_target.is_none()
        && fish.hunger < PLAY_MAX_HUNGER
        && fish.stress < PLAY_MAX_STRESS
        && fish.health > PLAY_MIN_HEALTH
}

/// The stress above which a fish of this shyness hides.
fn hide_stress(shyness: f32) -> f32 {
    70.0 - 40.0 * shyness.clamp(0.0, 1.0)
}

/// The push on a fish offset `(nx, ny)` from a neighbour, measured in
/// separation radii: full strength on top of it, fading smoothly to nothing
/// at the edge of the ellipse. `tie` picks a side when the two coincide.
fn repulsion(nx: f32, ny: f32, tie: f32) -> (f32, f32) {
    let d = nx.hypot(ny);
    if d >= 1.0 {
        return (0.0, 0.0);
    }
    if d <= 0.001 {
        return (tie, 0.0);
    }
    let push = 1.0 - d;
    (nx / d * push, ny / d * push)
}

/// The group size below which a fish of this species feels exposed.
fn safe_group(def: &FishSpeciesDef) -> u8 {
    def.social.min_comfort_group_size.max(SAFE_SCHOOL)
}

/// How far sideways from its anchor a grazing fish's mouth reaches.
fn graze_reach_x(def: &FishSpeciesDef, stage: LifeStage) -> f32 {
    let (w, _, _, _) = crate::sim::entities::sprite_extent(Some(def), stage);
    f32::from(w) * 0.5 + 1.0
}

/// Radius of a territorial fish's claimed patch.
pub fn territory_radius(def: &FishSpeciesDef) -> f32 {
    TERRITORY_RADIUS * (0.6 + 0.8 * def.social.territorial_aggression.clamp(0.0, 1.0))
}

impl World {
    /// How well oxygenated the water is, `0.0..=1.0`. Dirty or warm water
    /// holds less; an air stone and plants add some.
    pub fn oxygen_level(&self) -> f32 {
        let warmth = ((self.temperature_c - 24.0) / 8.0).clamp(0.0, 1.0) * 0.25;
        let foul = (1.0 - self.water_quality / 100.0).clamp(0.0, 1.0) * 0.7;
        let aerated = self.visible_decorations().any(|placed| {
            self.registry
                .decor
                .get(&placed.decor_id)
                .is_some_and(|d| d.stats.bubbles_per_minute > 0.0)
        });
        let plants = (self.visible_plants().count() as f32 * 0.01).min(0.08);
        let o2 = 1.0 - warmth - foul + if aerated { 0.25 } else { 0.0 } + plants;
        if o2.is_finite() {
            o2.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// How far the water has swung from its recent average temperature, °C.
    pub fn temperature_swing(&self) -> f32 {
        (self.temperature_c - self.temp_baseline_c).abs()
    }

    /// Follow the water temperature with a slow average, so sudden swings
    /// stand out.
    pub(super) fn track_temperature(&mut self, dt: f32) {
        if dt <= 0.0 || !dt.is_finite() || !self.temp_baseline_c.is_finite() {
            self.temp_baseline_c = self.temperature_c;
            return;
        }
        let alpha = 1.0 - (-dt / TEMP_BASELINE_SECS).exp();
        self.temp_baseline_c += (self.temperature_c - self.temp_baseline_c) * alpha;
    }

    /// Every fish's [`Flock`]: same-species company for schoolers and
    /// shoalers, and a bonded mate.
    pub(super) fn flocks(&self) -> Vec<Flock> {
        self.fish.iter().map(|f| self.flock_of(f)).collect()
    }

    /// The horizontal and vertical room a fish of this species and age wants
    /// from its own kind. `(0, 0)` means none.
    fn separation_radii(&self, def: &FishSpeciesDef, stage: LifeStage) -> (f32, f32) {
        let (w, h, _, _) = sprite_extent(Some(def), stage);
        // A sprite-sized gap and a little water between neighbours.
        let (mut rx, mut ry) = (f32::from(w) + 1.0, f32::from(h) + 0.5);
        if let Some(r) = def.social.separation_radius {
            // Given for adults; smaller fry shrink in proportion.
            let (adult_w, ..) = sprite_extent(Some(def), LifeStage::Adult);
            let x = r * rx / (f32::from(adult_w) + 1.0);
            (rx, ry) = (x, ry * x / rx);
        }
        let scale = self.config.separation_scale.max(0.0);
        (rx * scale, ry * scale)
    }

    /// One fish's [`Flock`].
    pub fn flock_of(&self, fish: &Fish) -> Flock {
        let mut flock = Flock::default();
        if !fish.is_alive() {
            return flock;
        }
        flock.mate = fish.mate.and_then(|m| {
            self.fish
                .iter()
                .find(|o| o.id == m && o.is_alive())
                .map(|o| (o.x, o.y))
        });
        let Some(def) = self.registry.species.get(&fish.species_id) else {
            return flock;
        };
        if !def.social.social_mode.flocks() {
            return flock;
        }
        let radius = def.social.school_radius;
        let own = self.separation_radii(def, fish.life_stage);
        let (mut n, mut cx, mut cy, mut hx, mut hy, mut sx, mut sy) =
            (0u8, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let mut leader = fish.id;
        for other in &self.fish {
            if other.id == fish.id || !other.is_alive() || other.species_id != fish.species_id {
                continue;
            }
            let (dx, dy) = (fish.x - other.x, fish.y - other.y);
            let d = dx.hypot(dy);
            // Separation has its own reach, which may exceed the school's.
            let theirs = self.separation_radii(def, other.life_stage);
            let (rx, ry) = ((own.0 + theirs.0) * 0.5, (own.1 + theirs.1) * 0.5);
            if rx > 0.0 && ry > 0.0 {
                // Which way to part two fish on exactly the same spot.
                let tie = if fish.id < other.id { -1.0 } else { 1.0 };
                let (px, py) = repulsion(dx / rx, dy / ry, tie);
                sx += px;
                sy += py;
            }
            if d > radius {
                continue;
            }
            if other.id < leader {
                leader = other.id;
                flock.leader_right = Some(other.patrol_right());
            }
            n = n.saturating_add(1);
            cx += other.x;
            cy += other.y;
            hx += other.vx;
            hy += other.vy;
        }
        if n > 0 {
            let k = f32::from(n);
            flock.neighbors = n;
            flock.center = (cx / k, cy / k);
            flock.heading = (hx / k, hy / k);
        }
        // A crowd pushes no harder than a single fish on top of us.
        let strength = sx.hypot(sy).max(1.0);
        flock.separation = (sx / strength, sy / strength);
        if own.0 > 0.0 {
            flock.spacing = own.0;
        }
        flock
    }

    /// Living, non-fry members of `species_id` in the tank.
    pub fn group_size(&self, species_id: &str) -> usize {
        self.fish
            .iter()
            .filter(|f| {
                f.is_alive() && f.life_stage != LifeStage::Fry && f.species_id == species_id
            })
            .count()
    }

    /// Target stress for `fish` from being kept with too few of its own
    /// kind (`social.min_comfort_group_size`).
    pub fn social_stress(&self, fish: &Fish, def: &FishSpeciesDef) -> f32 {
        let min = usize::from(def.social.min_comfort_group_size);
        if min <= 1 || !fish.is_alive() || fish.life_stage == LifeStage::Fry {
            return 0.0;
        }
        let have = self.group_size(&fish.species_id).max(1);
        if have >= min {
            return 0.0;
        }
        LONELY_STRESS_MAX * (min - have) as f32 / (min - 1) as f32
    }

    /// Places a percher may rest: perches on rocks and slate, broad leaves,
    /// and the low leaves of rooted plants.
    fn rest_spots(&self) -> Vec<(f32, f32)> {
        let water_rows = self.water_rows();
        let mut spots = self.resting_perches();
        spots.extend(self.egg_laying_surfaces());
        for plant in self.visible_plants() {
            let Some(def) = self.registry.plants.get(&plant.species_id) else {
                continue;
            };
            let Some((left, right, top, bottom)) = plant.footprint(def, water_rows) else {
                continue;
            };
            // Rooted and tall enough to have a leaf above the gravel.
            if bottom + 2 >= water_rows && top + 1 < bottom {
                let cx = f32::from(left + right) * 0.5;
                spots.push((cx, f32::from(bottom) - 1.0));
            }
        }
        spots
    }

    /// Spots on hardscape (rock perches, slate, caves, plant anchors on
    /// wood) for species that like to be on it.
    pub fn hardscape_spots(&self) -> Vec<(f32, f32)> {
        self.visible_decorations()
            .flat_map(|placed| {
                let def = self.registry.decor.get(&placed.decor_id);
                ["perch", "egg_surface", "shelter", "plant"]
                    .into_iter()
                    .filter_map(move |name| self.decoration_point(placed, def?, name))
            })
            .collect()
    }

    /// Whether any much bigger fish of another species is near `fish`.
    fn big_fish_near(&self, fish: &Fish, def: &FishSpeciesDef) -> bool {
        let own = def.predation.size_class.rank();
        self.fish.iter().any(|o| {
            o.is_alive()
                && o.species_id != fish.species_id
                && o.life_stage >= LifeStage::Juvenile
                && (o.x - fish.x).hypot(o.y - fish.y) <= BIG_FISH_RADIUS
                && self.registry.species.get(&o.species_id).is_some_and(|d| {
                    d.class == SpeciesClass::Fish
                        && d.predation.size_class.rank() >= own + BIG_FISH_SIZE_GAP
                })
        })
    }

    /// Whether a shy fish has reason to stay hidden: much bigger fish close
    /// by and too few of its own kind around it.
    pub(super) fn feels_outnumbered(
        &self,
        fish: &Fish,
        def: &FishSpeciesDef,
        flock: &Flock,
    ) -> bool {
        flock.neighbors.saturating_add(1) < safe_group(def) && self.big_fish_near(fish, def)
    }

    /// Territorial fish claim a patch (a cave or hardscape spot nearby, or
    /// where they are); others, and the dead or young, hold none.
    fn claim_territories(&mut self) {
        let spots = self.hardscape_spots();
        let caves: Vec<(f32, f32)> = self
            .fish
            .iter()
            .map(|f| {
                self.nearest_decoration_cover(f.x, f.y)
                    .unwrap_or((f.x, f.y))
            })
            .collect();
        for (i, fish) in self.fish.iter_mut().enumerate() {
            let territorial = self
                .registry
                .species
                .get(&fish.species_id)
                .is_some_and(|d| {
                    d.social.social_mode == SocialMode::TerritorialSolitary
                        && d.social.territorial_aggression > 0.0
                });
            if !territorial || !fish.is_alive() || fish.life_stage < LifeStage::Adult {
                fish.territory = None;
                continue;
            }
            if fish.territory.is_some() {
                continue;
            }
            let near = |p: &(f32, f32)| (p.0 - fish.x).hypot(p.1 - fish.y);
            let cave = Some(caves[i]).filter(|c| near(c) <= TERRITORY_CLAIM_RANGE);
            let spot = spots
                .iter()
                .copied()
                .filter(|s| near(s) <= TERRITORY_CLAIM_RANGE)
                .min_by(|a, b| near(a).total_cmp(&near(b)));
            fish.territory = Some(cave.or(spot).unwrap_or((fish.x, fish.y)));
        }
    }

    /// Start, steer and end everyday behaviours for every fish.
    pub(super) fn update_behaviors(&mut self, dt: f32, flocks: &[Flock]) {
        let startled = std::mem::take(&mut self.startle_pending);
        if dt <= 0.0 || !dt.is_finite() || self.width == 0 || self.water_rows() == 0 {
            return;
        }
        self.claim_territories();
        let cap = self.population_cap().max(1) as f32;
        let snap = Snapshot {
            oxygen: self.oxygen_level(),
            temp_swing: self.temperature_swing() > TEMP_SWING_C,
            startled,
            light: self.light_phase(),
            crowded: (self.tank_room() as f32) < cap * CROWDED_ROOM_SHARE,
            rest_spots: self.rest_spots(),
            algae: self
                .algae
                .iter()
                .map(|a| (f32::from(a.x), f32::from(a.y)))
                .collect(),
            plumes: self.bubble_plumes(),
            bubbles: self.bubbles.iter().map(|b| (b.x, b.y)).collect(),
        };
        // Decisions read the whole tank, so borrow the RNG out meanwhile.
        let mut rng = std::mem::replace(&mut self.rng, SmallRng::seed_from_u64(0));
        let mut effects = Vec::new();
        for i in 0..self.fish.len() {
            let flock = flocks.get(i).copied().unwrap_or_default();
            let change = self.decide(i, &flock, &snap, dt, &mut rng, &mut effects);
            let fish = &mut self.fish[i];
            let def = self.registry.species.get(&fish.species_id);
            // A tank-wide fright sends a good share of fish bolting; so does
            // newly bolting for cover or the glass.
            let mut spooked = startled && rng.random_bool(STARTLE_DASH_CHANCE);
            match change {
                Change::Keep => {}
                Change::Set(activity, target) => {
                    spooked |= matches!(
                        (fish.activity, activity),
                        (
                            Activity::Idle | Activity::Resting { .. } | Activity::Sifting { .. },
                            Activity::Hiding { .. } | Activity::GlassSurfing { .. }
                        )
                    );
                    fish.activity = activity;
                    fish.activity_target = target;
                }
                Change::End { cooldown } => {
                    fish.idle();
                    fish.behavior_cooldown = cooldown;
                }
            }
            if spooked && let Some(def) = def {
                fish.spook(def);
            }
            // Set while playing, so that however play is cut short a
            // breather follows.
            if matches!(fish.activity, Activity::Playing { .. }) {
                fish.play_cooldown = rng.random_range(90.0..=240.0);
            }
        }
        self.rng = rng;
        for effect in effects {
            match effect {
                Effect::DriveOff { fish, from, radius } => self.drive_off(fish, from, radius),
                Effect::Nip { nipper, fish } => self.nip(nipper, fish),
            }
        }
        self.patrol_territories();
        self.graze_fish(dt);
        self.enjoy_bubbles(dt, &snap);
    }

    /// Fish playing among the bubbles unwind and earn a trickle of Tank
    /// Points.
    fn enjoy_bubbles(&mut self, dt: f32, snap: &Snapshot) {
        let mut playing_secs = 0.0;
        for fish in &mut self.fish {
            if !matches!(fish.activity, Activity::Playing { .. })
                || fish.forage_target.is_some()
                || snap
                    .nearest_bubbles(fish)
                    .is_none_or(|(d, _)| d > PLAY_REACH)
            {
                continue;
            }
            fish.stress = (fish.stress - PLAY_RELIEF_PER_SEC * dt).max(0.0);
            playing_secs += f64::from(dt);
        }
        self.tank_points =
            (self.tank_points + PLAY_POINTS_PER_SEC * playing_secs).min(MAX_TANK_POINTS);
    }

    /// An idle territorial fish that has strayed heads back to its patch.
    fn patrol_territories(&mut self) {
        for fish in &mut self.fish {
            let Some((tx, ty)) = fish.territory else {
                continue;
            };
            let Some(def) = self.registry.species.get(&fish.species_id) else {
                continue;
            };
            let radius = territory_radius(def);
            if fish.activity == Activity::Idle
                && fish.forage_target.is_none()
                && (fish.x - tx).hypot(fish.y - ty) > radius
            {
                let k = (fish.seed % 7) as f32 / 7.0 - 0.5;
                fish.set_wander_target(tx + k * radius, ty, 5.0);
            }
        }
    }

    /// `nipper` tears `victim`'s fins.
    fn nip(&mut self, nipper: u64, victim: u64) {
        let Some(v) = self
            .fish
            .iter_mut()
            .find(|f| f.id == victim && f.is_alive())
        else {
            return;
        };
        let first = v.fin_damage <= 0.0;
        v.fin_damage = (v.fin_damage + NIP_DAMAGE).min(100.0);
        v.stress = (v.stress + NIP_STRESS).min(100.0);
        let (victim_seed, victim_species) = (v.seed, v.species_id.clone());
        if first {
            let nipper = self.fish.iter().find(|f| f.id == nipper);
            let who = nipper.map(|n| self.describe_fish(n.seed, &n.species_id));
            let whom = self.describe_fish(victim_seed, &victim_species);
            if let Some(who) = who {
                self.notify(format!("{who} is nipping {whom}'s fins"));
            }
        }
    }

    /// Catch-up after time away: over `dt` sim seconds each adult fin
    /// nipper goes after a slower, long-finned tankmate at its live rate
    /// (bored, crowded, underfed) scaled by `rate`. Fish roam the whole tank
    /// over a catch-up step, so any such tankmate will do. Returns how many
    /// nips landed.
    pub(super) fn nip_away(&mut self, dt: f32, rate: f32) -> usize {
        if dt <= 0.0
            || !dt.is_finite()
            || !rate.is_finite()
            || rate <= 0.0
            || self.width == 0
            || self.water_rows() == 0
        {
            return 0;
        }
        let hours = dt / 3600.0;
        let cap = self.population_cap().max(1) as f32;
        let crowded = (self.tank_room() as f32) < cap * CROWDED_ROOM_SHARE;
        let nippers: Vec<(u64, f32, f32)> = self
            .fish
            .iter()
            .filter(|f| f.is_alive() && f.life_stage != LifeStage::Fry)
            .filter_map(|f| {
                let def = self.registry.species.get(&f.species_id)?;
                if !def.social.fin_nipper {
                    return None;
                }
                let per_hour = NIPS_BORED_PER_HOUR
                    + if crowded { NIPS_CROWDED_PER_HOUR } else { 0.0 }
                    + if f.hunger > NIP_UNDERFED_HUNGER {
                        NIPS_UNDERFED_PER_HOUR
                    } else {
                        0.0
                    };
                Some((f.id, def.movement.speed, per_hour))
            })
            .collect();
        let mut nips = 0;
        for (nipper, speed, per_hour) in nippers {
            let p = f64::from(1.0 - (-per_hour * rate * hours).exp()).clamp(0.0, 1.0);
            if !self.rng.random_bool(p) {
                continue;
            }
            let victims: Vec<u64> = self
                .fish
                .iter()
                .filter(|o| {
                    o.id != nipper
                        && o.is_alive()
                        && o.life_stage != LifeStage::Fry
                        && self.registry.species.get(&o.species_id).is_some_and(|d| {
                            d.class == SpeciesClass::Fish
                                && d.social.long_finned
                                && d.movement.speed < speed
                        })
                })
                .map(|o| o.id)
                .collect();
            if victims.is_empty() {
                continue;
            }
            let victim = victims[self.rng.random_range(0..victims.len())];
            self.nip(nipper, victim);
            nips += 1;
        }
        nips
    }

    fn describe_fish(&self, seed: u64, species_id: &str) -> String {
        let species = self
            .registry
            .species
            .get(species_id)
            .map_or_else(|| species_id.to_string(), |d| d.name.to_lowercase());
        format!("{} the {species}", crate::sim::inspect::creature_name(seed))
    }

    /// Grazing fish within reach of their algae patch rasp it away.
    fn graze_fish(&mut self, dt: f32) {
        for fish in &mut self.fish {
            let (Activity::Grazing { .. }, Some((tx, ty))) = (fish.activity, fish.activity_target)
            else {
                continue;
            };
            let Some(def) = self.registry.species.get(&fish.species_id) else {
                continue;
            };
            let Some(fit) = def.diet_profile.grazing_fit() else {
                continue;
            };
            if (fish.x - tx).hypot(fish.y - ty) > GRAZE_REACH {
                continue;
            }
            // The fish's body reaches past its anchor, which stays a little
            // way off the glass.
            let reach_x = graze_reach_x(def, fish.life_stage);
            let Some(k) = self.algae.iter().position(|a| {
                (f32::from(a.x) - tx).abs() <= reach_x && (f32::from(a.y) - ty).abs() <= 1.0
            }) else {
                continue;
            };
            let patch = &mut self.algae[k];
            let grazed = (FISH_GRAZE_PER_SEC * dt).min(patch.growth);
            patch.growth -= grazed;
            let relief = meal_value(grazed * FISH_ALGAE_NUTRITION, fit);
            fish.hunger = (fish.hunger - relief).max(0.0);
            fish.starving_secs = 0.0;
            fish.diet.record_grazing(fit, grazed);
            if patch.growth <= 1e-3 {
                self.algae.remove(k);
            }
        }
    }

    /// What fish `i` does this tick.
    fn decide(
        &self,
        i: usize,
        flock: &Flock,
        snap: &Snapshot,
        dt: f32,
        rng: &mut SmallRng,
        effects: &mut Vec<Effect>,
    ) -> Change {
        let fish = &self.fish[i];
        let Some(def) = self.registry.species.get(&fish.species_id) else {
            return Change::Keep;
        };
        // Fry have their own worries (see `sim::predation`).
        if !fish.is_alive() || fish.life_stage == LifeStage::Fry {
            return Change::Keep;
        }
        let (min_x, max_x, min_y, max_y) =
            valid_bounds(self.width, self.water_rows(), Some(def), fish.life_stage);
        let m = &def.movement;
        let social = &def.social;
        let awake = crate::sim::daylight::activity_level(m.activity_cycle, snap.light);
        let chance = |rng: &mut SmallRng, per_hour: f32| {
            let p = 1.0 - (-per_hour.max(0.0) * dt / 3600.0).exp();
            p > 0.0 && rng.random_bool(f64::from(p).clamp(0.0, 1.0))
        };
        let position_of = |id: u64| {
            self.fish
                .iter()
                .find(|f| f.id == id && f.is_alive())
                .map(|f| (f.x, f.y))
        };

        let clamp = |(x, y): (f32, f32)| (x.clamp(min_x, max_x), y.clamp(min_y, max_y));

        // Carry on with (or finish) what it is already doing.
        match fish.activity {
            Activity::AirGulp { rising, left } => {
                let left = left - dt;
                if left <= 0.0 || (!rising && fish.y >= max_y - 0.7) {
                    return Change::End {
                        cooldown: rng.random_range(60.0..=180.0),
                    };
                }
                let rising = rising && fish.y > min_y + 0.5;
                let ty = if rising { min_y } else { max_y };
                return Change::Set(
                    Activity::AirGulp { rising, left },
                    Some((fish.x + fish.vx.signum() * 1.5, ty)),
                );
            }
            Activity::GlassSurfing { left, right_wall } => {
                let left = left - dt;
                if left <= 0.0 {
                    return Change::End {
                        cooldown: rng.random_range(30.0..=90.0),
                    };
                }
                let wall = if right_wall { max_x } else { min_x };
                let going_up = fish.activity_target.is_none_or(|t| t.1 <= min_y + 0.5);
                let ty = match going_up {
                    true if fish.y <= min_y + 0.8 => max_y,
                    false if fish.y >= max_y - 0.8 => min_y,
                    true => min_y,
                    false => max_y,
                };
                return Change::Set(
                    Activity::GlassSurfing { left, right_wall },
                    Some((wall, ty)),
                );
            }
            Activity::Hiding { left } => {
                let left = left - dt;
                if left > 0.0 {
                    return Change::Set(Activity::Hiding { left }, fish.activity_target);
                }
                // Stay put while the danger lasts.
                if fish.stress > hide_stress(m.shyness) || self.feels_outnumbered(fish, def, flock)
                {
                    return Change::Set(Activity::Hiding { left: 8.0 }, fish.activity_target);
                }
                return Change::End {
                    cooldown: rng.random_range(20.0..=60.0),
                };
            }
            Activity::Sparring { rival, left } => {
                let left = left - dt;
                return match position_of(rival) {
                    Some(at) if left > 0.0 => {
                        Change::Set(Activity::Sparring { rival, left }, Some(at))
                    }
                    _ => Change::End {
                        cooldown: rng.random_range(60.0..=200.0),
                    },
                };
            }
            // A territory holder's chase; nest parents are run by `sim::nesting`.
            Activity::Territorial { intruder, left } if self.nest_of(fish.id).is_none() => {
                let left = left - dt;
                let home = fish.territory.unwrap_or((fish.x, fish.y));
                let give_up = territory_radius(def) * 1.6;
                return match position_of(intruder) {
                    Some((ix, iy)) if left > 0.0 && (ix - home.0).hypot(iy - home.1) <= give_up => {
                        if (fish.x - ix).hypot(fish.y - iy) <= REPEL_REACH {
                            effects.push(Effect::DriveOff {
                                fish: intruder,
                                from: home,
                                radius: territory_radius(def),
                            });
                        }
                        Change::Set(Activity::Territorial { intruder, left }, Some((ix, iy)))
                    }
                    _ => Change::End {
                        cooldown: rng.random_range(10.0..=30.0),
                    },
                };
            }
            Activity::FinNipping { victim, left } => {
                let left = left - dt;
                return match position_of(victim) {
                    Some((vx, vy)) if (fish.x - vx).hypot(fish.y - vy) <= NIP_REACH => {
                        effects.push(Effect::Nip {
                            nipper: fish.id,
                            fish: victim,
                        });
                        Change::End {
                            cooldown: rng.random_range(120.0..=300.0),
                        }
                    }
                    Some(at) if left > 0.0 => {
                        Change::Set(Activity::FinNipping { victim, left }, Some(at))
                    }
                    _ => Change::End {
                        cooldown: rng.random_range(60.0..=120.0),
                    },
                };
            }
            _ if !fish.activity.is_routine() => return Change::Keep,
            _ => {}
        }

        // Interruptions of routine behaviour: frights, a gasp for air, cover,
        // an intruder, an urge to nip.
        if m.glass_surfs()
            && ((snap.startled && rng.random_bool(STARTLE_SURF_CHANCE))
                || (fish.behavior_cooldown <= 0.0
                    && chance(
                        rng,
                        if snap.temp_swing {
                            SURF_SWING_PER_HOUR
                        } else {
                            0.0
                        } + if fish.stress > m.stress_glass_surf_threshold {
                            SURF_STRESS_PER_HOUR
                        } else {
                            0.0
                        },
                    )))
        {
            let right_wall = fish.x > (min_x + max_x) * 0.5;
            let wall = if right_wall { max_x } else { min_x };
            return Change::Set(
                Activity::GlassSurfing {
                    left: rng.random_range(15.0..=35.0),
                    right_wall,
                },
                Some((wall, min_y)),
            );
        }
        if m.shyness > 0.0 {
            let shy = m.shyness.clamp(0.0, 1.0);
            let startled = snap.startled && rng.random_bool(f64::from(shy));
            let stressed =
                fish.stress > hide_stress(shy) && chance(rng, HIDE_STRESS_PER_HOUR * shy);
            let outnumbered = self.feels_outnumbered(fish, def, flock)
                && chance(rng, HIDE_OUTNUMBERED_PER_HOUR * shy);
            if (startled || stressed || outnumbered)
                && let Some(cover) = self.nearest_tall_cover(fish.x, fish.y)
            {
                return Change::Set(
                    Activity::Hiding {
                        left: rng.random_range(10.0..=25.0),
                    },
                    Some(self.spread_in_cover(cover, fish.seed)),
                );
            }
        }
        if m.surface_air_gulper && fish.behavior_cooldown <= 0.0 {
            let interval_secs =
                m.air_gulp_interval_ticks.max(1) as f32 / self.tick_rate.max(1) as f32;
            let per_hour = 3600.0 / interval_secs
                * (1.0 + AIR_GULP_LOW_OXYGEN_FACTOR * (1.0 - snap.oxygen).clamp(0.0, 1.0));
            if chance(rng, per_hour) {
                return Change::Set(
                    Activity::AirGulp {
                        rising: true,
                        left: 20.0,
                    },
                    Some((fish.x, min_y)),
                );
            }
        }
        if let Some(home) = fish.territory {
            let radius = territory_radius(def);
            let intruder = self
                .fish
                .iter()
                .filter(|o| {
                    o.id != fish.id
                        && o.is_alive()
                        && o.life_stage != LifeStage::Fry
                        && Some(o.id) != fish.mate
                        && (o.x - home.0).hypot(o.y - home.1) <= radius
                })
                .min_by(|a, b| {
                    let d = |o: &Fish| (o.x - fish.x).hypot(o.y - fish.y);
                    d(a).total_cmp(&d(b))
                });
            if let Some(o) = intruder
                && chance(
                    rng,
                    TERRITORY_CHASES_PER_HOUR * social.territorial_aggression,
                )
            {
                return Change::Set(
                    Activity::Territorial {
                        intruder: o.id,
                        left: CHASE_SECS,
                    },
                    Some((o.x, o.y)),
                );
            }
        }
        if social.fin_nipper
            && fish.behavior_cooldown <= 0.0
            && fish.forage_target.is_none()
            && chance(
                rng,
                NIPS_BORED_PER_HOUR
                    + if snap.crowded {
                        NIPS_CROWDED_PER_HOUR
                    } else {
                        0.0
                    }
                    + if fish.hunger > NIP_UNDERFED_HUNGER {
                        NIPS_UNDERFED_PER_HOUR
                    } else {
                        0.0
                    },
            )
            && let Some(victim) = self.nip_target(fish, def)
        {
            return Change::Set(
                Activity::FinNipping {
                    victim: victim.id,
                    left: rng.random_range(6.0..=12.0),
                },
                Some((victim.x, victim.y)),
            );
        }

        // Routine behaviour.
        match fish.activity {
            Activity::Resting { left } => {
                let left = left - dt;
                if fish.forage_target.is_some() || fish.hunger > REST_MAX_HUNGER {
                    Change::End {
                        cooldown: rng.random_range(10.0..=40.0),
                    }
                } else if left > 0.0 {
                    Change::Set(Activity::Resting { left }, fish.activity_target)
                } else if awake < SLEEPY {
                    // Still out of its active hours: doze on.
                    Change::Set(
                        Activity::Resting {
                            left: rng.random_range(60.0..=180.0),
                        },
                        fish.activity_target,
                    )
                } else {
                    Change::End {
                        cooldown: rng.random_range(10.0..=40.0),
                    }
                }
            }
            Activity::Sifting { left } => {
                let left = left - dt;
                if left <= 0.0 {
                    return Change::End {
                        cooldown: rng.random_range(5.0..=20.0),
                    };
                }
                // Keep nosing forward along the floor, turning at the glass.
                let mut dir = if fish.vx.abs() > 0.05 {
                    fish.vx.signum()
                } else {
                    1.0
                };
                if fish.x <= min_x + 2.0 {
                    dir = 1.0;
                } else if fish.x >= max_x - 2.0 {
                    dir = -1.0;
                }
                Change::Set(
                    Activity::Sifting { left },
                    Some(((fish.x + dir * 4.0).clamp(min_x, max_x), max_y)),
                )
            }
            Activity::Playing { left } => {
                let left = left - dt;
                let bubbles = snap.nearest_bubbles(fish);
                match bubbles {
                    Some((_, (bx, by))) if left > 0.0 && in_a_playful_mood(fish) => {
                        // Weave across the stream while riding it upward,
                        // dropping back down after nearing the top.
                        let weave = (left * PLAY_WEAVE_RATE).sin() * PLAY_WEAVE;
                        let mouth = snap.plumes.iter().find(|p| p.0 == bx).map_or(by, |p| p.1);
                        let bottom = mouth.clamp(min_y, max_y);
                        let sinking = fish
                            .activity_target
                            .is_some_and(|t| t.1 >= bottom - 0.5 && fish.y < bottom - 1.5);
                        let ty = if sinking || fish.y <= min_y + 1.0 {
                            bottom
                        } else {
                            min_y
                        };
                        Change::Set(Activity::Playing { left }, Some(clamp((bx + weave, ty))))
                    }
                    _ => Change::End {
                        cooldown: rng.random_range(5.0..=20.0),
                    },
                }
            }
            Activity::Grazing { left } => {
                let left = left - dt;
                let reach_x = graze_reach_x(def, fish.life_stage);
                let patch_left = fish.activity_target.is_some_and(|(tx, ty)| {
                    snap.algae
                        .iter()
                        .any(|a| (a.0 - tx).abs() <= reach_x && (a.1 - ty).abs() <= 1.0)
                });
                if left <= 0.0 || !patch_left || fish.hunger < GRAZE_SATED_HUNGER {
                    Change::End {
                        cooldown: rng.random_range(10.0..=30.0),
                    }
                } else {
                    Change::Set(Activity::Grazing { left }, fish.activity_target)
                }
            }
            _ if fish.behavior_cooldown > 0.0 || fish.forage_target.is_some() => Change::Keep,
            _ => self.start_routine(
                fish,
                def,
                flock,
                snap,
                awake,
                (min_x, max_x, min_y, max_y),
                rng,
                &chance,
            ),
        }
    }

    /// The nearest slower, long-finned tankmate a nipper could go for.
    fn nip_target<'a>(&'a self, fish: &Fish, def: &FishSpeciesDef) -> Option<&'a Fish> {
        self.fish
            .iter()
            .filter(|o| {
                o.id != fish.id
                    && o.is_alive()
                    && o.life_stage != LifeStage::Fry
                    && (o.x - fish.x).hypot(o.y - fish.y) <= NIP_RANGE
                    && self.registry.species.get(&o.species_id).is_some_and(|d| {
                        d.class == SpeciesClass::Fish
                            && d.social.long_finned
                            && d.movement.speed < def.movement.speed
                    })
            })
            .min_by(|a, b| {
                (a.x - fish.x)
                    .hypot(a.y - fish.y)
                    .total_cmp(&(b.x - fish.x).hypot(b.y - fish.y))
            })
    }

    /// Maybe start a new everyday behaviour for an idle fish.
    #[allow(clippy::too_many_arguments)]
    fn start_routine(
        &self,
        fish: &Fish,
        def: &FishSpeciesDef,
        flock: &Flock,
        snap: &Snapshot,
        awake: f32,
        (min_x, max_x, min_y, floor): (f32, f32, f32, f32),
        rng: &mut SmallRng,
        chance: &dyn Fn(&mut SmallRng, f32) -> bool,
    ) -> Change {
        let m = &def.movement;
        let social = &def.social;
        let clamp = |(x, y): (f32, f32)| (x.clamp(min_x, max_x), y.clamp(min_y, floor));

        // Group fish with a little aggression in them spar now and then.
        if social.social_mode.flocks()
            && social.territorial_aggression > 0.0
            && fish.life_stage == LifeStage::Adult
            && fish.stress < 30.0
            && fish.health > 70.0
            && flock.neighbors > 0
            && chance(
                rng,
                SPARS_PER_HOUR_PER_AGGRESSION * social.territorial_aggression,
            )
        {
            let rival = self
                .fish
                .iter()
                .filter(|o| {
                    o.id != fish.id
                        && o.is_alive()
                        && o.species_id == fish.species_id
                        && o.life_stage >= LifeStage::Juvenile
                })
                .map(|o| (o, (o.x - fish.x).hypot(o.y - fish.y)))
                .filter(|&(_, d)| d <= SPAR_RANGE)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((rival, _)) = rival {
                return Change::Set(
                    Activity::Sparring {
                        rival: rival.id,
                        left: rng.random_range(2.0..=4.0),
                    },
                    Some((rival.x, rival.y)),
                );
            }
        }

        // A contented, wide-awake player may be drawn to nearby bubbles.
        if m.plays_with_bubbles
            && awake >= SLEEPY
            && fish.play_cooldown <= 0.0
            && in_a_playful_mood(fish)
            && let Some((_, at)) = snap.nearest_bubbles(fish)
            && chance(
                rng,
                // The per-hour rate that gives this chance per roll.
                -(1.0 - m.bubble_play_chance.clamp(0.0, 0.99)).ln() * 3600.0 / PLAY_ROLL_SECS,
            )
        {
            return Change::Set(
                Activity::Playing {
                    left: rng.random_range(6.0..=12.0),
                },
                Some(clamp(at)),
            );
        }

        // Out of its active hours: settle down somewhere safe.
        if awake < SLEEPY
            && fish.hunger < REST_MAX_HUNGER
            && chance(rng, SLEEPY_RESTS_PER_HOUR * (1.0 - awake))
        {
            let spot = self.bed_for(fish, def, snap, floor, rng);
            return Change::Set(
                Activity::Resting {
                    left: rng.random_range(90.0..=240.0),
                },
                Some(clamp(spot)),
            );
        }

        // A hungry grazer goes for the nearest algae it can reach.
        if def.diet_profile.grazes_tank_algae
            && fish.hunger > GRAZE_HUNGER
            && chance(rng, GRAZES_PER_HOUR)
            && let Some(patch) = snap
                .algae
                .iter()
                .copied()
                .map(|a| (a, (a.0 - fish.x).hypot(a.1 - fish.y)))
                .filter(|&(_, d)| d <= GRAZE_RADIUS)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(a, _)| a)
        {
            return Change::Set(
                Activity::Grazing {
                    left: rng.random_range(20.0..=50.0),
                },
                Some(clamp(patch)),
            );
        }

        if m.perch_on_hardscape
            && fish.hunger < REST_MAX_HUNGER
            && chance(rng, RESTS_PER_HOUR * awake)
        {
            // Join a resting groupmate if one is near; else a perch, a leaf,
            // or just the gravel below.
            let spot = self.groupmate_bed(fish, rng).unwrap_or_else(|| {
                let mut near: Vec<(f32, f32)> = snap
                    .rest_spots
                    .iter()
                    .copied()
                    .filter(|s| (s.0 - fish.x).abs() <= 25.0)
                    .collect();
                near.push((fish.x, floor));
                near[rng.random_range(0..near.len())]
            });
            return Change::Set(
                Activity::Resting {
                    left: rng.random_range(30.0..=80.0),
                },
                Some(clamp(spot)),
            );
        }
        if m.bottom_sifter && chance(rng, SIFTS_PER_HOUR * awake) {
            return Change::Set(
                Activity::Sifting {
                    left: rng.random_range(20.0..=45.0),
                },
                Some((fish.x, floor)),
            );
        }
        Change::Keep
    }

    /// Beside a resting groupmate of the same species, if one is near.
    fn groupmate_bed(&self, fish: &Fish, rng: &mut SmallRng) -> Option<(f32, f32)> {
        let (gx, gy) = self
            .fish
            .iter()
            .filter(|o| {
                o.id != fish.id
                    && o.species_id == fish.species_id
                    && matches!(o.activity, Activity::Resting { .. })
            })
            .filter_map(|o| o.activity_target)
            .find(|t| (t.0 - fish.x).hypot(t.1 - fish.y) <= REST_GROUP_RADIUS)?;
        let side = if rng.random_bool(0.5) { 1.0 } else { -1.0 };
        // Far enough along that the two sprites stay readable.
        let room = self
            .registry
            .species
            .get(&fish.species_id)
            .map_or(1.5, |d| {
                self.separation_radii(d, fish.life_stage).0.max(1.5)
            });
        Some((gx + side * rng.random_range(room..=room + 1.5), gy))
    }

    /// Where a fish out of its active hours sleeps: a nocturnal fish under
    /// bright lights, or a shy one, tucks into a cave or plants; a percher
    /// takes a perch or joins a resting groupmate; others settle where they
    /// are (bottom-dwellers on the gravel).
    fn bed_for(
        &self,
        fish: &Fish,
        def: &FishSpeciesDef,
        snap: &Snapshot,
        floor: f32,
        rng: &mut SmallRng,
    ) -> (f32, f32) {
        let m = &def.movement;
        let hides = m.shyness > 0.0
            || (m.activity_cycle == ActivityCycle::Nocturnal && snap.light == LightPhase::Day);
        if hides {
            let cave = self.nearest_decoration_cover(fish.x, fish.y);
            if let Some(spot) = cave.or_else(|| self.nearest_tall_cover(fish.x, fish.y)) {
                return self.spread_in_cover(spot, fish.seed);
            }
        }
        if m.perch_on_hardscape {
            if let Some(spot) = self.groupmate_bed(fish, rng) {
                return spot;
            }
            let near = snap
                .rest_spots
                .iter()
                .copied()
                .min_by(|a, b| (a.0 - fish.x).abs().total_cmp(&(b.0 - fish.x).abs()));
            if let Some(spot) = near {
                return spot;
            }
        }
        if m.is_bottom_dweller() {
            (fish.x, floor)
        } else {
            (fish.x, fish.y)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::config::SimulationConfig;
    use crate::sim::entities::ColorVariant;

    fn calm_config() -> SimulationConfig {
        SimulationConfig {
            hunger_decay: 0.0,
            breeding_rate: 0.0,
            predation_enabled: false,
            ..Default::default()
        }
    }

    /// A tank with only the given fish in it.
    fn tank(stock: &[(&str, usize)]) -> World {
        let mut world =
            World::with_config_and_registry(100, 30, 41, calm_config(), ContentRegistry::builtin());
        world.fish.clear();
        world.invertebrates.clear();
        for &(species, n) in stock {
            for _ in 0..n {
                world.spawn_fish(species, LifeStage::Adult, ColorVariant::Standard);
            }
        }
        for f in &mut world.fish {
            f.hunger = 10.0;
            f.behavior_cooldown = 0.0;
        }
        world
    }

    fn run(world: &mut World, ticks: u32, mut each: impl FnMut(&World)) {
        for _ in 0..ticks {
            world.step();
            world.water_quality = world.water_quality.max(95.0);
            each(world);
        }
    }

    #[test]
    fn neons_school_tightly_and_share_a_heading() {
        let mut world = tank(&[("neon_tetra", 8)]);
        for (k, f) in world.fish.iter_mut().enumerate() {
            f.x = 20.0 + k as f32 * 7.0;
            f.y = 8.0 + (k % 3) as f32;
        }
        run(&mut world, 1_500, |_| {});
        let flocks = world.flocks();
        let schooled = flocks.iter().filter(|f| f.neighbors >= 3).count();
        assert!(schooled >= 6, "only {schooled}/8 neons are schooling");
        // Their headings mostly agree.
        let mean_vx: f32 = world.fish.iter().map(|f| f.vx).sum::<f32>() / 8.0;
        let agree = world
            .fish
            .iter()
            .filter(|f| f.vx.signum() == mean_vx.signum())
            .count();
        assert!(agree >= 6, "only {agree}/8 neons swim the same way");
        let status = world.fish_status(&world.fish[0]);
        assert!(
            matches!(status, crate::sim::inspect::Status::Schooling),
            "status {status:?}"
        );
    }

    #[test]
    fn a_neon_school_patrols_from_side_to_side() {
        for (cols, rows, rock) in [
            (60, 20, false),
            (100, 30, false),
            (180, 45, false),
            (100, 30, true),
        ] {
            let mut world = tank(&[("neon_tetra", 8)]);
            world.resize(cols, rows);
            if rock {
                // A tall obstacle in mid-tank, across the school's depth.
                world.obstacles.push(crate::sim::entities::Obstacle {
                    x: 47.0,
                    y: 9.0,
                    width: 6.0,
                    height: 8.0,
                });
            }
            for (k, f) in world.fish.iter_mut().enumerate() {
                f.x = world.width as f32 * 0.5 + k as f32 - 4.0;
            }
            let width = world.width as f32;
            let (mut side, mut crossings, mut speed, mut spread) = (0i8, 0, 0.0, 0.0);
            run(&mut world, 6_000, |w| {
                let x = w.fish.iter().map(|f| f.x).sum::<f32>() / 8.0;
                let now = if x < width * 0.35 {
                    -1
                } else if x > width * 0.65 {
                    1
                } else {
                    side
                };
                crossings += i32::from(side != 0 && now != side);
                side = now;
                speed += w.fish.iter().map(|f| f.vx.abs()).sum::<f32>() / 8.0;
                spread += w.fish.iter().map(|f| (f.x - x).abs()).sum::<f32>() / 8.0;
            });
            let (speed, spread) = (speed / 6_000.0, spread / 6_000.0);
            println!("width {width} crossings {crossings} speed {speed:.2} spread {spread:.2}");
            assert!(crossings >= 6, "only {crossings} crossings");
            assert!(spread < width * 0.2, "school broke up: {spread}");
        }
    }

    #[test]
    fn corys_sift_rest_together_and_gulp_air() {
        let mut world = tank(&[("corydoras_catfish", 4)]);
        let (mut sifted, mut rested, mut gulped, mut group_rest) = (false, false, 0, false);
        let mut prev_gulping = [false; 4];
        run(&mut world, 60_000, |w| {
            for (k, f) in w.fish.iter().enumerate() {
                sifted |= matches!(f.activity, Activity::Sifting { .. });
                rested |= matches!(f.activity, Activity::Resting { .. });
                let g = matches!(f.activity, Activity::AirGulp { .. });
                if g && !prev_gulping[k] {
                    gulped += 1;
                }
                prev_gulping[k] = g;
            }
            let resting: Vec<_> = w
                .fish
                .iter()
                .filter(|f| matches!(f.activity, Activity::Resting { .. }))
                .collect();
            group_rest |= resting.len() >= 2
                && resting.iter().any(|a| {
                    resting
                        .iter()
                        .any(|b| a.id != b.id && (a.x - b.x).abs() < 5.0)
                });
        });
        assert!(sifted && rested, "sifted {sifted} rested {rested}");
        assert!(group_rest, "corys never rested together");
        // 100 minutes, 4 corys, ~1.2/h in clean water: a handful at most.
        assert!((1..=30).contains(&gulped), "{gulped} gulps in clean water");
    }

    #[test]
    fn poor_oxygen_means_far_more_air_gulps() {
        let count_gulps = |quality: f32| {
            let mut world = tank(&[("corydoras_catfish", 4)]);
            world.decorations.retain(|d| d.decor_id != "air_stone");
            let mut starts = 0;
            let mut prev = [false; 4];
            for _ in 0..20_000 {
                world.water_quality = quality;
                world.step();
                for (k, f) in world.fish.iter().enumerate() {
                    let g = matches!(f.activity, Activity::AirGulp { .. });
                    starts += usize::from(g && !prev[k]);
                    prev[k] = g;
                }
            }
            starts
        };
        let clean = count_gulps(100.0);
        let foul = count_gulps(25.0);
        // About 4x the rate; counts over half an hour are small, so allow noise.
        assert!(
            foul > clean * 2 && foul >= clean + 5,
            "clean {clean} vs foul {foul}"
        );
    }

    #[test]
    fn water_changes_and_temperature_swings_set_corys_glass_surfing() {
        let mut world = tank(&[("corydoras_catfish", 6)]);
        world.water_change();
        world.step();
        let surfing = |w: &World| {
            w.fish
                .iter()
                .filter(|f| matches!(f.activity, Activity::GlassSurfing { .. }))
                .count()
        };
        assert!(surfing(&world) >= 1, "nobody surfed after a water change");

        // Surfers hug the glass and swim the full height.
        let mut ys = Vec::new();
        run(&mut world, 200, |w| {
            for f in &w.fish {
                if matches!(f.activity, Activity::GlassSurfing { .. }) {
                    ys.push(f.y);
                }
            }
        });
        let span = ys.iter().cloned().fold(f32::MIN, f32::max)
            - ys.iter().cloned().fold(f32::MAX, f32::min);
        assert!(span > 8.0, "surfing only spanned {span} rows");

        // A sudden heater swing does it too.
        let mut world = tank(&[("corydoras_catfish", 6)]);
        world.temperature_c = 25.0;
        world.temp_baseline_c = 25.0;
        world.adjust_heater(8);
        let mut saw = false;
        run(&mut world, 3_000, |w| saw |= surfing(w) > 0);
        assert!(world.temperature_swing() > 0.0);
        assert!(saw, "a 4°C heater swing should send corys glass surfing");
    }

    #[test]
    fn small_neon_schools_hide_from_big_fish_and_after_frights() {
        let mut world = tank(&[("neon_tetra", 2), ("angelfish", 1)]);
        world.resize(100, 30);
        world.plant_at("vallisneria", 50, Some(12.0));
        let bottom = f32::from(world.water_rows() - 1);
        for f in &mut world.fish {
            f.x = 46.0;
            f.y = bottom - 5.0;
        }
        let (mut hid, mut reached_cover) = (false, false);
        for _ in 0..300 {
            // The angelfish shadows them, or they would simply swim past it.
            if !hid {
                (world.fish[2].x, world.fish[2].y) = (world.fish[0].x, world.fish[0].y);
            }
            run(&mut world, 1, |w| {
                for f in &w.fish {
                    if f.species_id == "neon_tetra" && matches!(f.activity, Activity::Hiding { .. })
                    {
                        hid = true;
                        reached_cover |= w.in_cover(f.x, f.y);
                    }
                }
            });
        }
        assert!(hid, "a tiny school next to an angelfish should hide");
        assert!(reached_cover, "the hiding neons never reached the plants");

        // A water change startles a big, safe school into cover too.
        let mut world = tank(&[("neon_tetra", 8)]);
        world.water_change();
        world.step();
        let hiding = world
            .fish
            .iter()
            .filter(|f| matches!(f.activity, Activity::Hiding { .. }))
            .count();
        assert!(hiding >= 4, "only {hiding}/8 neons startled into cover");
    }

    #[test]
    fn stressed_fish_are_lethargic() {
        let mut world = tank(&[("neon_tetra", 1)]);
        let calm = world.fish[0].clone();
        world.fish[0].stress = 95.0;
        assert!(world.fish[0].is_lethargic());
        assert!(world.fish[0].lethargy_scale() < 0.6);
        assert!(!calm.is_lethargic());
        assert_eq!(calm.lethargy_scale(), 1.0);
        assert_eq!(
            world.fish_status(&world.fish[0]),
            crate::sim::inspect::Status::Lethargic
        );
    }

    #[test]
    fn healthy_neons_spar_now_and_then() {
        let mut world = tank(&[("neon_tetra", 6)]);
        let mut sparred = false;
        run(&mut world, 40_000, |w| {
            sparred |= w
                .fish
                .iter()
                .any(|f| matches!(f.activity, Activity::Sparring { .. }));
        });
        assert!(sparred, "no sparring in a happy school over an hour");
    }

    /// Register a variant of built-in `base` as species `id`.
    fn custom(world: &mut World, base: &str, id: &str, tweak: impl FnOnce(&mut FishSpeciesDef)) {
        let mut def = world.registry.species.get(base).unwrap().clone();
        def.id = id.into();
        tweak(&mut def);
        assert!(
            crate::content::Validate::problems(&def).is_empty(),
            "{:?}",
            crate::content::Validate::problems(&def)
        );
        world.registry.species.insert_for_test(def);
    }

    fn spawn(world: &mut World, id: &str, n: usize) {
        for _ in 0..n {
            world.spawn_fish(id, LifeStage::Adult, ColorVariant::Standard);
            let f = world.fish.last_mut().unwrap();
            f.hunger = 10.0;
            f.behavior_cooldown = 0.0;
        }
    }

    fn resting(w: &World, id: &str) -> usize {
        w.fish
            .iter()
            .filter(|f| f.species_id == id && matches!(f.activity, Activity::Resting { .. }))
            .count()
    }

    #[test]
    fn nocturnal_fish_sleep_in_cover_by_day_and_wake_at_night() {
        let mut world = tank(&[]);
        world.plant_at("vallisneria", 30, Some(12.0));
        custom(&mut world, "guppy", "kuhli", |d| {
            d.movement.activity_cycle = crate::content::ActivityCycle::Nocturnal;
            d.movement.locomotion_style = crate::content::LocomotionStyle::Undulate;
        });
        spawn(&mut world, "kuhli", 4);
        world.clock_secs = 12.0 * 3600.0;
        let mut day_rest = 0;
        run(&mut world, 3_000, |w| day_rest += resting(w, "kuhli"));
        assert!(
            day_rest > 4 * 3_000 / 2,
            "kuhlis mostly rest by day ({day_rest})"
        );
        assert!(
            world
                .fish
                .iter()
                .filter(|f| matches!(f.activity, Activity::Resting { .. }))
                .all(|f| f.activity_target.is_some_and(|(x, y)| world.in_cover(x, y))),
            "a nocturnal fish beds down in cover"
        );

        world.clock_secs = 0.0;
        // Let the last daytime naps run out.
        run(&mut world, 2_500, |_| {});
        let mut night_rest = 0;
        run(&mut world, 3_000, |w| night_rest += resting(w, "kuhli"));
        assert!(
            night_rest * 5 < day_rest,
            "awake at night: {night_rest} vs {day_rest}"
        );
    }

    #[test]
    fn diurnal_fish_rest_at_night() {
        let mut world = tank(&[("guppy", 4)]);
        world.clock_secs = 12.0 * 3600.0;
        let mut day = 0;
        run(&mut world, 2_000, |w| day += resting(w, "guppy"));
        world.clock_secs = 2.0 * 3600.0;
        let mut night = 0;
        run(&mut world, 2_000, |w| night += resting(w, "guppy"));
        assert_eq!(day, 0, "guppies don't perch, so they only rest at night");
        assert!(night > 2_000, "guppies should sleep at night ({night})");
    }

    /// Share of schoolmate pairs whose sprites sit largely on top of each
    /// other, over a long run, with separation at `scale`.
    /// Also returns the mean number of schoolmates in range.
    fn overlap_share(scale: f32) -> (f32, f32) {
        let mut world = tank(&[("neon_tetra", 8)]);
        world.config.separation_scale = scale;
        let (mut close, mut pairs) = (0u32, 0u32);
        let mut company = 0u32;
        run(&mut world, 3_000, |w| {
            company += w
                .flocks()
                .iter()
                .map(|f| u32::from(f.neighbors))
                .sum::<u32>();
            for (i, a) in w.fish.iter().enumerate() {
                for b in &w.fish[i + 1..] {
                    pairs += 1;
                    close += u32::from((a.x - b.x).abs() < 2.0 && (a.y - b.y).abs() < 0.75);
                }
            }
        });
        (
            close as f32 / pairs as f32,
            company as f32 / (3_000.0 * 8.0),
        )
    }

    #[test]
    fn separation_spreads_a_school_without_breaking_it_up() {
        let ((without, _), (with, company)) = (overlap_share(0.0), overlap_share(1.0));
        println!("overlap {without:.4} -> {with:.4}, schoolmates {company:.2}");
        assert!(with < without * 0.6, "{with} vs {without}");
        assert!(company >= 3.0, "the school broke up: {company}");
    }

    #[test]
    fn stacked_fish_part_smoothly_and_stay_in_the_tank() {
        let mut world = tank(&[("neon_tetra", 6)]);
        let def = world.registry.species.get("neon_tetra").unwrap().clone();
        let (min_x, max_x, min_y, max_y) = crate::sim::entities::valid_bounds(
            world.width,
            world.water_rows(),
            Some(&def),
            LifeStage::Adult,
        );
        // All on one spot, in a corner.
        for f in &mut world.fish {
            (f.x, f.y, f.vx, f.vy) = (min_x, min_y, 0.0, 0.0);
        }
        let first = world.flock_of(&world.fish[0]).separation;
        assert!(
            first.0.hypot(first.1) <= 1.0001 && first.0 != 0.0,
            "{first:?}"
        );
        run(&mut world, 600, |w| {
            for f in &w.fish {
                assert!((min_x..=max_x).contains(&f.x) && (min_y..=max_y).contains(&f.y));
            }
        });
        let (a, rest) = world.fish.split_first().unwrap();
        assert!(rest.iter().any(|b| (a.x - b.x).hypot(a.y - b.y) > 1.0));
    }

    #[test]
    fn separation_fades_to_nothing_and_can_be_turned_off() {
        assert_eq!(super::repulsion(1.0, 0.0, 1.0), (0.0, 0.0));
        assert!(super::repulsion(0.99, 0.0, 1.0).0 < 0.02);
        let mut world = tank(&[("neon_tetra", 2)]);
        for f in &mut world.fish {
            (f.x, f.y) = (30.0, 8.0);
        }
        let mut def = world.registry.species.get("neon_tetra").unwrap().clone();
        def.social.separation_radius = Some(0.0);
        world.registry.species.insert_for_test(def.clone());
        assert_eq!(world.flock_of(&world.fish[0]).separation, (0.0, 0.0));
        // Its reach is not limited by the school radius.
        (def.social.separation_radius, def.social.school_radius) = (Some(8.0), 1.0);
        world.registry.species.insert_for_test(def);
        world.fish[1].x = 35.0;
        assert!(world.flock_of(&world.fish[0]).separation.0 < 0.0);
    }

    #[test]
    fn schoolers_kept_below_their_group_size_are_stressed() {
        let mut world = tank(&[("neon_tetra", 2)]);
        let def = world.registry.species.get("neon_tetra").unwrap().clone();
        let lonely = world.social_stress(&world.fish[0], &def);
        assert!(lonely > 10.0, "two neons: {lonely}");
        assert!(
            world
                .inspect(crate::sim::entities::CreatureRef::Fish(world.fish[0].id))
                .unwrap()
                .note
                .is_some_and(|n| n.contains("wants a group of 5+")),
        );
        spawn(&mut world, "neon_tetra", 4);
        assert_eq!(world.social_stress(&world.fish[0], &def), 0.0);
        run(&mut world, 200, |_| {});
        // Guppies are happy alone.
        let guppy = world.registry.species.get("guppy").unwrap().clone();
        spawn(&mut world, "guppy", 1);
        let g = world.fish.last().unwrap();
        assert_eq!(world.social_stress(g, &guppy), 0.0);
    }

    #[test]
    fn fin_nippers_tear_slow_long_finned_fins() {
        let mut world = tank(&[]);
        custom(&mut world, "neon_tetra", "tiger_barb", |d| {
            d.social.fin_nipper = true;
            d.movement.shyness = 0.0;
        });
        spawn(&mut world, "tiger_barb", 1);
        spawn(&mut world, "angelfish", 1);
        spawn(&mut world, "corydoras_catfish", 1);
        let angel = world.fish[1].id;
        let mut nipped = false;
        for _ in 0..40_000 {
            world.step();
            world.water_quality = world.water_quality.max(95.0);
            // Underfed nippers act up more.
            world.fish[0].hunger = 80.0;
            nipped |= world
                .fish
                .iter()
                .any(|f| f.id == angel && f.fin_damage > 0.0);
            if nipped {
                break;
            }
        }
        assert!(nipped, "the barb never nipped the angelfish");
        let cory = &world.fish[2];
        assert_eq!(cory.fin_damage, 0.0, "short-finned corys are left alone");
        let angel = world.fish.iter().find(|f| f.id == angel).unwrap();
        assert_eq!(
            world
                .inspect(crate::sim::entities::CreatureRef::Fish(angel.id))
                .unwrap()
                .note
                .as_deref(),
            Some("torn fins")
        );
    }

    #[test]
    fn territorial_fish_claim_a_patch_and_chase_intruders_off() {
        let mut world = tank(&[]);
        custom(&mut world, "guppy", "gourami", |d| {
            d.social.social_mode = crate::content::SocialMode::TerritorialSolitary;
            d.social.territorial_aggression = 0.9;
            d.social.long_finned = false;
        });
        spawn(&mut world, "gourami", 1);
        spawn(&mut world, "guppy", 1);
        world.step();
        let home = world.fish[0].territory.expect("claimed a territory");
        let guppy = world.fish[1].id;
        let (mut chased, mut max_dist) = (false, 0.0f32);
        for t in 0..1_500 {
            if t < 5 {
                let g = world.fish.iter_mut().find(|f| f.id == guppy).unwrap();
                g.x = home.0 + 1.0;
                g.y = home.1;
            }
            world.step();
            chased |= matches!(world.fish[0].activity, Activity::Territorial { intruder, .. } if intruder == guppy);
            if chased {
                let g = world.fish.iter().find(|f| f.id == guppy).unwrap();
                max_dist = max_dist.max((g.x - home.0).hypot(g.y - home.1));
            }
        }
        assert!(chased, "the gourami never defended its patch");
        let def = world.registry.species.get("gourami").unwrap();
        assert!(
            max_dist > territory_radius(def),
            "never driven out: {max_dist}"
        );
    }

    #[test]
    fn algae_grazing_fish_clean_the_glass() {
        let mut world = tank(&[]);
        world.algae.clear();
        custom(&mut world, "corydoras_catfish", "otocinclus", |d| {
            d.diet_profile.grazes_tank_algae = true;
            d.diet_profile.staple_foods = vec![crate::content::DietFood::BiofilmAlgae];
            d.diet_profile.supplemental_foods.clear();
            d.diet_profile.tolerated_foods = vec![crate::content::DietFood::AlgaeWafers];
            d.movement.preferred_zones = vec![crate::content::SwimZone::GlassWall];
            d.movement.bottom_sifter = false;
            d.movement.perch_on_hardscape = false;
            d.movement.surface_air_gulper = false;
            d.movement.stress_glass_surf_threshold = 0.0;
            d.social.min_comfort_group_size = 0;
        });
        spawn(&mut world, "otocinclus", 1);
        for y in 5..15 {
            world.algae.push(crate::sim::invertebrates::AlgaePatch {
                x: 0,
                y,
                surface: crate::sim::invertebrates::AlgaeSurface::Glass,
                hold: None,
                growth: 1.0,
                seed: u64::from(y),
            });
        }
        world.fish[0].hunger = 60.0;
        world.fish[0].x = 8.0;
        world.fish[0].y = 10.0;
        let glass = |w: &World| -> f32 {
            w.algae
                .iter()
                .filter(|a| a.x == 0 && (5..15).contains(&a.y))
                .map(|a| a.growth)
                .sum()
        };
        let before = glass(&world);
        let mut grazed = false;
        run(&mut world, 3_000, |w| {
            grazed |= matches!(w.fish[0].activity, Activity::Grazing { .. });
        });
        let after = glass(&world);
        assert!(grazed, "never grazed");
        assert!(after < before - 0.5, "algae {before} -> {after}");
        assert!(world.fish[0].hunger < 60.0);
        assert!(
            world.fish[0].diet.staple > 0.0,
            "grazing counts as its staple"
        );
    }

    /// One guppy beside an air stone, certain to play when it may.
    fn bubble_tank() -> World {
        let mut world = tank(&[("guppy", 1)]);
        let mut def = world.registry.species.get("guppy").unwrap().clone();
        def.movement.bubble_play_chance = 1.0;
        world.registry.species.insert_for_test(def);
        world.decorations.clear();
        world.bubbles.clear();
        world.place_decoration("air_stone", 50).unwrap();
        let (x, _) = world.bubble_plumes()[0];
        (world.fish[0].x, world.fish[0].y) = (x - 6.0, 10.0);
        world
    }

    fn playing(world: &World) -> bool {
        matches!(world.fish[0].activity, Activity::Playing { .. })
    }

    #[test]
    fn a_contented_fish_plays_in_the_bubbles_then_takes_a_break() {
        let mut world = bubble_tank();
        world.fish[0].stress = 20.0;
        let (stone, _) = world.bubble_plumes()[0];
        let points = world.tank_points;
        let (mut played, mut bouts, mut was, mut nearest) = (0u32, 0, false, f32::MAX);
        run(&mut world, 600, |w| {
            let now = playing(w);
            bouts += u32::from(now && !was);
            was = now;
            if now {
                played += 1;
                nearest = nearest.min((w.fish[0].x - stone).abs());
                assert_eq!(w.fish_status(&w.fish[0]).label(), "Playing");
                let def = w.registry.species.get("guppy").unwrap();
                let (min_x, max_x, min_y, max_y) =
                    valid_bounds(w.width, w.water_rows(), Some(def), w.fish[0].life_stage);
                assert!((min_x..=max_x).contains(&w.fish[0].x));
                assert!((min_y..=max_y).contains(&w.fish[0].y));
            }
        });
        assert_eq!(bouts, 1, "one bout, then a cooldown longer than the run");
        assert!((50..=130).contains(&played), "played {played} ticks");
        assert!(nearest <= PLAY_WEAVE, "stayed {nearest} from the stream");
        assert!(world.fish[0].stress < 20.0);
        assert!(world.tank_points > points);
    }

    #[test]
    fn needs_come_before_play() {
        let cases: [fn(&mut Fish); 3] = [
            |f| f.hunger = 80.0,
            |f| f.stress = 60.0,
            |f| f.health = 40.0,
        ];
        for upset in cases {
            let mut world = bubble_tank();
            upset(&mut world.fish[0]);
            run(&mut world, 200, |w| assert!(!playing(w)));
        }

        // Hunger partway through a game ends it.
        let mut world = bubble_tank();
        for _ in 0..200 {
            if playing(&world) {
                break;
            }
            world.step();
        }
        assert!(playing(&world));
        world.fish[0].hunger = 80.0;
        world.step();
        assert!(!playing(&world));
    }

    #[test]
    fn only_species_that_opt_in_play() {
        let mut world = bubble_tank();
        let mut def = world.registry.species.get("guppy").unwrap().clone();
        def.movement.plays_with_bubbles = false;
        world.registry.species.insert_for_test(def);
        run(&mut world, 600, |w| assert!(!playing(w)));
    }
}
