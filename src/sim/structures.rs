//! Plants and hardscape as surfaces: which cells they occupy, the algae that
//! fouls them, and the invertebrates that climb them.
//!
//! A structure is any rooted plant or decoration reaching the substrate. Its
//! cells are stored relative to its anchor column and lowest row ([`Cell`]),
//! so algae and climbers stay put when the tank is resized. Floating plants
//! are not structures: nothing can climb to them from the floor.

use std::collections::{BTreeSet, HashMap, VecDeque};

use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::content::{FishSpeciesDef, PlantArt, PlantPlacement, Sprite, Zone};
use crate::sim::World;
use crate::sim::hardscape::decoration_origin;
use crate::sim::invertebrates::{
    AlgaePatch, AlgaeSurface, Invertebrate, InvertebrateKind, rand_f32,
};

/// Most algae patches plants and hardscape hold, on top of the glass and
/// gravel's own limit. Kept low so the scenery stays readable.
pub const MAX_STRUCTURE_ALGAE: usize = 30;
/// Chance per real second of a new patch on a structure in average conditions.
const STRUCTURE_SPAWN_CHANCE_PER_SEC: f64 = 0.02;
/// The most that light and nitrate can speed structure fouling.
const MAX_FOULING_CONDITIONS: f32 = 2.0;
/// A decoration with this `algae_buildup_per_hour` fouls as fast as a plant.
const TYPICAL_BUILDUP: f32 = 0.35;

/// Chance per second that an idle climber sets off to explore a structure.
const EXPLORE_CHANCE_PER_SEC: f32 = 0.06;
/// How far, in columns, a climber will go to explore.
const EXPLORE_RADIUS: f32 = 12.0;
/// Climbing speed as a share of scuttling speed.
const CLIMB_SPEED: f32 = 0.6;

/// Whether a plant or a decoration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HostKind {
    Plant,
    Hardscape,
}

/// Which plant or decoration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HostRef {
    pub kind: HostKind,
    pub id: u64,
}

/// A cell of a structure: columns right of its anchor, rows above its base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Cell {
    pub dx: i16,
    pub up: u16,
}

/// One cell of one structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub host: HostRef,
    pub cell: Cell,
}

/// The climbable shape of one plant or decoration as it stands now.
#[derive(Debug, Clone)]
pub struct Structure {
    pub host: HostRef,
    pub name: String,
    anchor_x: i32,
    base_y: i32,
    /// How readily it fouls, relative to a plant.
    pub(super) fouling: f32,
    /// Cells connected to the substrate.
    pub cells: BTreeSet<Cell>,
}

impl Structure {
    /// The tank `(column, row)` of `cell`.
    pub fn position(&self, cell: Cell) -> (u16, u16) {
        let x = self.anchor_x + i32::from(cell.dx);
        let y = self.base_y - i32::from(cell.up);
        (x.max(0) as u16, y.max(0) as u16)
    }

    /// Shortest route from `from` to the nearest cell satisfying `goal`,
    /// excluding `from` itself. Diagonal steps count as touching.
    fn route(&self, from: Cell, goal: impl Fn(Cell) -> bool) -> Option<Vec<Cell>> {
        let mut came: HashMap<Cell, Cell> = HashMap::from([(from, from)]);
        let mut queue = VecDeque::from([from]);
        while let Some(at) = queue.pop_front() {
            if goal(at) {
                let mut path = Vec::new();
                let mut step = at;
                while step != from {
                    path.push(step);
                    step = came[&step];
                }
                path.reverse();
                return Some(path);
            }
            for next in neighbours(at) {
                if self.cells.contains(&next) && !came.contains_key(&next) {
                    came.insert(next, at);
                    queue.push_back(next);
                }
            }
        }
        None
    }

    /// The cell on the substrate with the shortest climb to `cell`.
    fn foot_of(&self, cell: Cell) -> Option<Cell> {
        let floor = |c: Cell| self.position(c).1 == self.base_floor();
        let path = self.route(cell, floor)?;
        Some(path.last().copied().unwrap_or(cell))
    }

    fn base_floor(&self) -> u16 {
        self.base_y.max(0) as u16
    }
}

fn neighbours(c: Cell) -> impl Iterator<Item = Cell> {
    (-1i16..=1).flat_map(move |dx| {
        (-1i32..=1).filter_map(move |du| {
            let up = u16::try_from(i32::from(c.up) + du).ok()?;
            (dx != 0 || du != 0).then_some(Cell {
                dx: c.dx.saturating_add(dx),
                up,
            })
        })
    })
}

/// The drawn cells of `sprite`'s first frame, as `(column, row)`.
fn drawn_cells(sprite: &Sprite) -> impl Iterator<Item = (i32, i32)> + '_ {
    sprite.frames.first().into_iter().flat_map(|frame| {
        frame.iter().enumerate().flat_map(|(row, line)| {
            line.chars()
                .enumerate()
                .filter(|&(_, ch)| ch != ' ')
                .map(move |(col, _)| (col as i32, row as i32))
        })
    })
}

/// Build a structure from absolute tank cells, keeping those on screen that
/// connect to the substrate.
fn structure_from(
    host: HostRef,
    name: &str,
    anchor_x: u16,
    fouling: f32,
    cells: impl Iterator<Item = (i32, i32)>,
    width: u16,
    water_rows: u16,
) -> Option<Structure> {
    let floor = i32::from(water_rows) - 1;
    let on_screen: BTreeSet<Cell> = cells
        .filter(|&(x, y)| (0..i32::from(width)).contains(&x) && (0..=floor).contains(&y))
        .map(|(x, y)| Cell {
            dx: (x - i32::from(anchor_x)) as i16,
            up: (floor - y) as u16,
        })
        .collect();
    let mut shape = Structure {
        host,
        name: name.to_string(),
        anchor_x: i32::from(anchor_x),
        base_y: floor,
        fouling,
        cells: on_screen,
    };
    let mut reached: BTreeSet<Cell> = shape.cells.iter().filter(|c| c.up == 0).copied().collect();
    let mut queue: Vec<Cell> = reached.iter().copied().collect();
    while let Some(at) = queue.pop() {
        for next in neighbours(at) {
            if shape.cells.contains(&next) && reached.insert(next) {
                queue.push(next);
            }
        }
    }
    shape.cells = reached;
    (!shape.cells.is_empty()).then_some(shape)
}

// ── Climbing ────────────────────────────────────────────────────────────────

/// What a climber is up to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClimbPhase {
    /// Walking along the floor to the foot of the structure.
    Approach,
    Ascend,
    Perch,
    Descend,
}

/// A climber's visit to a structure.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Climb {
    pub host: HostRef,
    pub phase: ClimbPhase,
    /// The cell being left and the one being stepped to.
    from: Cell,
    to: Cell,
    /// Progress from `from` to `to`, `0.0..=1.0`.
    t: f32,
    goal: Cell,
    perch_secs: f32,
}

impl Climb {
    /// Whether the creature is on the structure rather than walking to it.
    pub fn is_mounted(&self) -> bool {
        self.phase != ClimbPhase::Approach
    }
}

/// Whether a creature of `def` climbs plants and hardscape. Scuttlers do
/// unless their species says otherwise; crawlers only if it says so.
pub fn climbs_structures(def: &FishSpeciesDef) -> bool {
    def.movement
        .climbs_structures
        .unwrap_or_else(|| InvertebrateKind::from_species(def) == InvertebrateKind::Shrimp)
}

impl World {
    /// Every plant and decoration that can be climbed and fouled.
    pub fn structures(&self) -> Vec<Structure> {
        let (width, water_rows) = (self.width, self.water_rows());
        if width == 0 || water_rows == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for placed in self.visible_decorations() {
            let Some(def) = self.registry.decor.get(&placed.decor_id) else {
                continue;
            };
            let (ox, oy) =
                decoration_origin(placed, def, water_rows, self.terrain_height(placed.x));
            let host = HostRef {
                kind: HostKind::Hardscape,
                id: placed.id,
            };
            let fouling = (def.stats.algae_buildup_per_hour / TYPICAL_BUILDUP).clamp(0.0, 3.0);
            let cells = drawn_cells(&def.sprite).map(|(c, r)| (ox + c, oy + r));
            // Standing on a mound, the structure's own floor is higher.
            let rows = match def.placement.zone {
                Zone::Bottom => water_rows - self.terrain_height(placed.x).min(water_rows - 1),
                _ => water_rows,
            };
            out.extend(structure_from(
                host, &def.name, placed.x, fouling, cells, width, rows,
            ));
        }
        for plant in self.visible_plants() {
            let Some(def) = self.registry.plants.get(&plant.species_id) else {
                continue;
            };
            if def.placement == PlantPlacement::Floating {
                continue;
            }
            let x = i32::from(plant.x);
            let rows = self.plant_rows(plant);
            let floor = i32::from(rows) - 1;
            let cells: Vec<(i32, i32)> = match &def.art {
                PlantArt::Segmented(_) => (0..plant.rendered_height(def, rows))
                    .map(|seg| (x, floor - i32::from(seg)))
                    .collect(),
                PlantArt::Staged(art) => {
                    let sprite = &art.stages[plant.stage_index(def)];
                    let last = sprite.width().max(1) as i32 - 1;
                    let left = x - i32::from(sprite.anchor.x).min(last);
                    let top = i32::from(rows) - sprite.height() as i32;
                    drawn_cells(sprite)
                        .map(|(c, r)| (left + c, top + r))
                        .collect()
                }
            };
            let host = HostRef {
                kind: HostKind::Plant,
                id: plant.id,
            };
            out.extend(structure_from(
                host,
                &def.name,
                plant.x,
                1.0,
                cells.into_iter(),
                width,
                rows,
            ));
        }
        out
    }

    // ── Algae ───────────────────────────────────────────────────────────

    /// How strongly light and dissolved nitrate favour algae on structures,
    /// about `1.0` in a bright, lightly stocked tank.
    pub(super) fn fouling_conditions(&self) -> f32 {
        let light = self.tank_light() * (0.3 + 0.7 * self.daylight().clamp(0.0, 1.0));
        let nutrients = (0.75 + self.nitrate / 20.0).clamp(0.75, MAX_FOULING_CONDITIONS);
        light * nutrients
    }

    /// Move structure algae with its host, dropping patches whose plant or
    /// decoration (or that part of it) is gone.
    pub(super) fn sync_structure_algae(&mut self, structures: &[Structure]) {
        self.algae.retain_mut(|patch| {
            if !patch.surface.is_structure() {
                return true;
            }
            let Some(hold) = patch.hold else {
                return false;
            };
            let Some(s) = structures.iter().find(|s| s.host == hold.host) else {
                return false;
            };
            if !s.cells.contains(&hold.cell) {
                return false;
            }
            (patch.x, patch.y) = s.position(hold.cell);
            true
        });
    }

    /// Maybe start a patch on a plant or decoration over `real_dt` seconds.
    pub(super) fn spawn_structure_algae(&mut self, real_dt: f32, structures: &[Structure]) {
        if real_dt <= 0.0 || self.config.algae_growth <= 0.0 {
            return;
        }
        // Roll at the best-case rate first: reading the light is the costly
        // part, and most ticks never need it.
        let best = STRUCTURE_SPAWN_CHANCE_PER_SEC * f64::from(real_dt * MAX_FOULING_CONDITIONS);
        if !self.rng.random_bool(best.min(1.0)) {
            return;
        }
        let clean = (1.0 - self.plant_algae_suppression()).max(0.0);
        let share = self.fouling_conditions() * clean / MAX_FOULING_CONDITIONS;
        if self.rng.random_bool(f64::from(share.clamp(0.0, 1.0))) {
            self.add_structure_algae(structures);
        }
    }

    /// Start a patch on a bare structure cell, favouring hosts that foul fast.
    pub(crate) fn add_structure_algae(&mut self, structures: &[Structure]) {
        let count = self
            .algae
            .iter()
            .filter(|a| a.surface.is_structure())
            .count();
        if count >= MAX_STRUCTURE_ALGAE {
            return;
        }
        let total: f32 = structures.iter().map(|s| s.fouling).sum();
        if total <= 0.0 {
            return;
        }
        let mut roll = self.rng.random_range(0.0..total);
        let Some(s) = structures.iter().find(|s| {
            roll -= s.fouling;
            s.fouling > 0.0 && roll <= 0.0
        }) else {
            return;
        };
        let bare: Vec<Cell> = s
            .cells
            .iter()
            .copied()
            .filter(|&cell| {
                let hold = Some(Hold { host: s.host, cell });
                !self.algae.iter().any(|a| a.hold == hold)
            })
            .collect();
        if bare.is_empty() {
            return;
        }
        let cell = bare[self.rng.random_range(0..bare.len())];
        let (x, y) = s.position(cell);
        self.algae.push(AlgaePatch {
            x,
            y,
            surface: match s.host.kind {
                HostKind::Plant => AlgaeSurface::Plant,
                HostKind::Hardscape => AlgaeSurface::Hardscape,
            },
            hold: Some(Hold { host: s.host, cell }),
            growth: 0.05,
            seed: self.rng.random(),
        });
    }

    // ── Climbers ────────────────────────────────────────────────────────

    /// Advance invertebrate `i`'s climbing by `dt` sim seconds. While it
    /// walks to a structure this overrides its target; once mounted it moves
    /// the creature itself.
    pub(super) fn drive_climb(&mut self, i: usize, dt: f32, structures: &[Structure]) {
        let inv = &self.invertebrates[i];
        let Some(def) = self.registry.species.get(&inv.species_id) else {
            return;
        };
        if !inv.is_alive() || !climbs_structures(def) {
            self.invertebrates[i].fall();
            return;
        }
        let speed = def.movement.speed * inv.life_stage.speed_scale() * CLIMB_SPEED;
        let awake =
            crate::sim::daylight::activity_level(def.movement.activity_cycle, self.light_phase());
        let wants_food = inv.target.is_some_and(|(tx, ty)| {
            self.food
                .iter()
                .any(|f| f.settled_secs.is_some() && f.x == tx && f.y == ty)
        });

        if inv.climb.is_none() {
            self.invertebrates[i].climb_rest = (inv.climb_rest - dt).max(0.0);
            self.start_climb(i, dt * awake, wants_food, structures);
        }

        let grazes = self.registry.species.get(&self.invertebrates[i].species_id);
        let grazes = grazes.is_some_and(|d| d.diet_profile.grazes_tank_algae);
        let still_grazing = grazes && self.algae_within_reach(&self.invertebrates[i]);
        let inv = &mut self.invertebrates[i];
        let Some(mut climb) = inv.climb else {
            return;
        };
        let Some(s) = structures.iter().find(|s| {
            s.host == climb.host && s.cells.contains(&climb.from) && s.cells.contains(&climb.to)
        }) else {
            // Trimmed, sold or hidden: drop to the floor.
            inv.fall();
            return;
        };

        if climb.phase == ClimbPhase::Approach {
            if wants_food {
                inv.climb = None;
                return;
            }
            let (x, y) = s.position(climb.from);
            let (x, y) = (f32::from(x), f32::from(y));
            if inv.airborne || (inv.x - x).abs() > 1.0 {
                inv.target = Some((x, y));
                return;
            }
            climb.phase = ClimbPhase::Ascend;
            climb.to = climb.from;
        }

        if wants_food && climb.phase != ClimbPhase::Descend {
            climb.phase = ClimbPhase::Descend;
        }
        if climb.phase == ClimbPhase::Perch {
            if !still_grazing {
                climb.perch_secs -= dt;
            }
            if climb.perch_secs <= 0.0 {
                climb.phase = ClimbPhase::Descend;
            }
        }

        climb.t = if climb.from == climb.to || !climb.t.is_finite() {
            1.0
        } else {
            (climb.t + speed * dt).min(1.0)
        };
        if climb.t >= 1.0 {
            climb.from = climb.to;
            let next = match climb.phase {
                ClimbPhase::Ascend => {
                    let next = s.route(climb.from, |c| c == climb.goal);
                    match next.and_then(|p| p.first().copied()) {
                        Some(next) => Some(next),
                        None => {
                            climb.phase = ClimbPhase::Perch;
                            None
                        }
                    }
                }
                ClimbPhase::Descend => {
                    if climb.from.up == 0 {
                        inv.x = f32::from(s.position(climb.from).0);
                        inv.y = f32::from(s.base_floor());
                        inv.climb = None;
                        inv.climb_rest = rand_f32(&mut self.rng, 5.0, 15.0);
                        return;
                    }
                    let path = s.route(climb.from, |c| c.up == 0);
                    path.and_then(|p| p.first().copied())
                }
                ClimbPhase::Approach | ClimbPhase::Perch => None,
            };
            if let Some(next) = next {
                climb.to = next;
                climb.t = 0.0;
            }
        }

        let (ax, ay) = s.position(climb.from);
        let (bx, by) = s.position(climb.to);
        let lerp = |a: u16, b: u16| f32::from(a) + (f32::from(b) - f32::from(a)) * climb.t;
        inv.x = lerp(ax, bx);
        inv.y = lerp(ay, by);
        inv.vx = 0.0;
        inv.vy = 0.0;
        inv.airborne = false;
        if bx != ax {
            inv.facing = if bx > ax {
                crate::sim::entities::Facing::Right
            } else {
                crate::sim::entities::Facing::Left
            };
        }
        inv.climb = Some(climb);
    }

    /// Set a climber on the floor off toward algae on a structure, or now and
    /// then just to explore one.
    fn start_climb(&mut self, i: usize, awake_dt: f32, wants_food: bool, structures: &[Structure]) {
        let inv = &self.invertebrates[i];
        if wants_food || inv.airborne || inv.surface != crate::sim::invertebrates::Surface::Floor {
            return;
        }
        let algae = inv.target.and_then(|(tx, ty)| {
            self.algae
                .iter()
                .find(|a| f32::from(a.x) == tx && f32::from(a.y) == ty)
                .and_then(|a| a.hold)
        });
        let goal = match algae {
            Some(hold) => Some(hold),
            None if inv.climb_rest <= 0.0 => {
                let p = (EXPLORE_CHANCE_PER_SEC * awake_dt).clamp(0.0, 1.0);
                let x = inv.x;
                if !self.rng.random_bool(f64::from(p)) {
                    return;
                }
                let holds: Vec<Hold> = structures
                    .iter()
                    .filter(|s| (s.anchor_x as f32 - x).abs() <= EXPLORE_RADIUS)
                    .flat_map(|s| {
                        s.cells
                            .iter()
                            .filter(|c| c.up > 0)
                            .map(|&cell| Hold { host: s.host, cell })
                    })
                    .collect();
                (!holds.is_empty()).then(|| holds[self.rng.random_range(0..holds.len())])
            }
            None => None,
        };
        let Some(Hold { host, cell }) = goal else {
            return;
        };
        let Some(foot) = structures
            .iter()
            .find(|s| s.host == host && s.cells.contains(&cell))
            .and_then(|s| s.foot_of(cell))
        else {
            return;
        };
        let perch_secs = rand_f32(&mut self.rng, 5.0, 20.0);
        self.invertebrates[i].climb = Some(Climb {
            host,
            phase: ClimbPhase::Approach,
            from: foot,
            to: foot,
            t: 0.0,
            goal: cell,
            perch_secs,
        });
    }

    /// Whether any algae is close enough for `inv` to rasp.
    pub(super) fn algae_within_reach(&self, inv: &Invertebrate) -> bool {
        self.algae.iter().any(|a| a.within_reach(inv.x, inv.y))
    }

    /// Keep mounted climbers on their structures after a resize.
    pub(super) fn reseat_climbers(&mut self, structures: &[Structure]) {
        for inv in &mut self.invertebrates {
            let Some(climb) = inv.climb else {
                continue;
            };
            match structures.iter().find(|s| {
                s.host == climb.host && s.cells.contains(&climb.from) && s.cells.contains(&climb.to)
            }) {
                Some(s) if climb.is_mounted() => {
                    let (x, y) = s.position(climb.from);
                    (inv.x, inv.y) = (f32::from(x), f32::from(y));
                }
                Some(_) => {}
                None => inv.fall(),
            }
        }
    }
}

impl Invertebrate {
    /// Whether it is up on a plant or decoration.
    pub fn is_on_structure(&self) -> bool {
        self.climb.is_some_and(|c| c.is_mounted())
    }

    /// Give up any climb; a mounted creature sinks back to the floor.
    pub(super) fn fall(&mut self) {
        if self.is_on_structure() {
            self.airborne = true;
            self.vy = 0.0;
        }
        self.climb = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::entities::CreatureRef;
    use crate::sim::entities::LifeStage;
    use crate::sim::inspect::Status;

    /// A tank holding one driftwood branch and one cherry shrimp beside it.
    fn tank() -> World {
        let mut world = World::with_seed(80, 24, 3);
        world.fish.clear();
        world.invertebrates.clear();
        world.plants.clear();
        world.decorations.clear();
        world.algae.clear();
        world.food.clear();
        world.waste.clear();
        world.place_decoration("driftwood", 40).unwrap();
        world
            .spawn_invertebrate("cherry_shrimp", LifeStage::Adult)
            .unwrap();
        world.invertebrates[0].x = 38.0;
        world
    }

    fn add_algae(world: &mut World) {
        let structures = world.structures();
        world.add_structure_algae(&structures);
    }

    fn drive(world: &mut World, ticks: usize, mut check: impl FnMut(&World)) {
        for _ in 0..ticks {
            world.step_invertebrates(0.1, 0.0);
            check(world);
        }
    }

    fn on_a_cell(world: &World) -> bool {
        let inv = &world.invertebrates[0];
        world.structures().iter().any(|s| {
            s.cells.iter().any(|&c| {
                let (x, y) = s.position(c);
                (f32::from(x) - inv.x).abs() <= 1.0 && (f32::from(y) - inv.y).abs() <= 1.0
            })
        })
    }

    #[test]
    fn shrimp_climb_structures_and_come_back_down() {
        let mut world = tank();
        let floor = f32::from(world.water_rows() - 1);
        let (mut high, mut returned) = (false, false);
        drive(&mut world, 6_000, |w| {
            let inv = &w.invertebrates[0];
            if inv.is_on_structure() {
                assert!(on_a_cell(w), "left the structure at {},{}", inv.x, inv.y);
                high |= inv.y < floor - 1.0;
            } else if high && inv.y == floor {
                returned = true;
            }
        });
        assert!(high && returned, "high {high}, returned {returned}");
    }

    #[test]
    fn species_can_opt_out_of_climbing() {
        let mut world = tank();
        let mut def = world.registry.species.get("cherry_shrimp").unwrap().clone();
        assert!(climbs_structures(&def));
        def.movement.climbs_structures = Some(false);
        assert!(!climbs_structures(&def));
        let snail = world.registry.species.get("mystery_snail").unwrap();
        assert!(!climbs_structures(snail));
        world.invertebrates.clear();
        world
            .spawn_invertebrate("mystery_snail", LifeStage::Adult)
            .unwrap();
        drive(&mut world, 2_000, |w| {
            assert!(w.invertebrates[0].climb.is_none())
        });
    }

    fn mount(world: &mut World) {
        for _ in 0..6_000 {
            world.step_invertebrates(0.1, 0.0);
            let inv = &world.invertebrates[0];
            if inv.is_on_structure() && inv.y < f32::from(world.water_rows() - 2) {
                return;
            }
        }
        panic!("never climbed");
    }

    #[test]
    fn a_removed_structure_drops_its_climber_and_algae() {
        let mut world = tank();
        mount(&mut world);
        add_algae(&mut world);
        assert_eq!(world.algae.len(), 1);
        let who = CreatureRef::Invertebrate(world.invertebrates[0].id);
        let info = world.inspect(who).unwrap();
        assert!(matches!(
            info.status,
            Status::Climbing | Status::Perching | Status::Grazing
        ));

        world.decorations.clear();
        drive(&mut world, 200, |_| {});
        assert!(world.algae.is_empty());
        assert!(!world.invertebrates[0].is_on_structure());
        assert_eq!(world.invertebrates[0].y, f32::from(world.water_rows() - 1));
    }

    #[test]
    fn climbers_and_algae_follow_their_host_through_a_resize() {
        let mut world = tank();
        mount(&mut world);
        add_algae(&mut world);
        for rows in [40, 24, 16] {
            world.resize(80, rows);
            assert_eq!(world.algae.len(), 1);
            assert!(world.invertebrates[0].is_on_structure());
            assert!(on_a_cell(&world));
        }
        world.resize(0, 0);
        assert!(world.algae.is_empty());
    }

    #[test]
    fn hungry_shrimp_graze_algae_high_on_a_structure() {
        let mut world = tank();
        add_algae(&mut world);
        let s = world.structures().remove(0);
        let cell = *s.cells.iter().max_by_key(|c| c.up).unwrap();
        let (x, y) = s.position(cell);
        let patch = &mut world.algae[0];
        patch.hold = Some(Hold { host: s.host, cell });
        (patch.x, patch.y, patch.growth) = (x, y, 0.4);
        world.invertebrates[0].hunger = 60.0;
        world.config.algae_growth = 0.0;
        drive(&mut world, 1_000, |_| {});
        assert!(world.algae.is_empty(), "patch left: {:?}", world.algae);
    }

    #[test]
    fn structure_algae_respects_light_nutrients_and_config() {
        let grown = |nitrate: f32, rate: f32| {
            let mut world = tank();
            add_algae(&mut world);
            world.nitrate = nitrate;
            world.config.algae_growth = rate;
            let structures = world.structures();
            world.grow_algae(600.0, &structures);
            world.algae[0].growth
        };
        assert!(grown(40.0, 1.0) > grown(5.0, 1.0));
        assert!(grown(5.0, 2.0) > grown(5.0, 1.0));
        assert_eq!(grown(40.0, 0.0), 0.05);

        let mut world = tank();
        let noon = world.fouling_conditions();
        world.clock_secs = 0.0;
        assert!(world.fouling_conditions() < noon);
    }

    #[test]
    fn structure_algae_is_capped_and_trimmed_away() {
        let mut world = tank();
        world.decorations.clear();
        world.plant_at("vallisneria", 20, Some(100.0));
        for _ in 0..100 {
            add_algae(&mut world);
        }
        let before = world.algae.len();
        assert!(before > 0 && before <= MAX_STRUCTURE_ALGAE);
        world.trim_plants();
        assert!(world.algae.len() < before);
        let s = world.structures().remove(0);
        assert!(
            world
                .algae
                .iter()
                .all(|a| s.cells.contains(&a.hold.unwrap().cell))
        );
    }

    #[test]
    fn saves_from_before_climbing_still_load() {
        let mut world = tank();
        let mut inv = serde_json::to_value(&world.invertebrates[0]).unwrap();
        let fields = inv.as_object_mut().unwrap();
        fields.remove("climb");
        fields.remove("climb_rest");
        let inv: Invertebrate = serde_json::from_value(inv).unwrap();
        assert_eq!(inv.climb, None);

        world.add_algae_patch();
        let json = serde_json::to_string(&world.algae[0]).unwrap();
        assert!(!json.contains("hold"), "glass algae keeps its old shape");
        let patch: AlgaePatch = serde_json::from_str(&json).unwrap();
        assert_eq!(patch.hold, None);
    }
}
