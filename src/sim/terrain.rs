//! Substrate relief: a per-column height profile for the tank floor.
//!
//! The flat floor is height `0`. A column of height `h` has `h` extra rows of
//! gravel piled on top of it, so mounds and hills are columns standing taller
//! than their neighbours and dips or valleys are columns sitting lower.
//!
//! The profile is the single source of truth for where the floor is. Rooted
//! things ride on it: plants and bottom-zone decorations are lifted by the
//! height of their column, fish and crawlers can't sink below it, and settled
//! food and waste rest on top of it. [`World::sculpt`] edits it.

use crate::sim::World;
use crate::sim::flora::Plant;

/// Tallest a column of substrate can get, in rows.
pub const MAX_TERRAIN_HEIGHT: u16 = 8;

/// Widest sculpting brush, as a radius in columns.
pub const MAX_BRUSH_RADIUS: u16 = 6;

/// Columns a slope runs for each row of height. Terminal cells are about twice
/// as tall as they are wide, so two columns per row looks like a gentle slope.
const SLOPE_RUN: i32 = 2;

/// What a sculpting stroke does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sculpt {
    /// Pile up a mound under the brush.
    #[default]
    Raise,
    /// Scoop out a dip under the brush.
    Lower,
    /// Even out the bumps under the brush.
    Smooth,
}

impl Sculpt {
    pub const ALL: [Self; 3] = [Self::Raise, Self::Lower, Self::Smooth];

    pub fn label(self) -> &'static str {
        match self {
            Self::Raise => "Raise",
            Self::Lower => "Lower",
            Self::Smooth => "Smooth",
        }
    }

    pub fn cycle(self, forward: bool) -> Self {
        let n = Self::ALL.len();
        let i = Self::ALL.iter().position(|&s| s == self).unwrap_or(0);
        Self::ALL[(i + if forward { 1 } else { n - 1 }) % n]
    }
}

impl World {
    /// Tallest the floor may get in this tank: never so high that the water
    /// above it disappears.
    pub fn terrain_cap(&self) -> u16 {
        MAX_TERRAIN_HEIGHT.min(self.water_rows() / 3)
    }

    /// Rows of extra substrate under column `x` (`0` on a flat floor).
    pub fn terrain_height(&self, x: u16) -> u16 {
        if x >= self.width {
            return 0;
        }
        u16::from(self.terrain.get(usize::from(x)).copied().unwrap_or(0)).min(self.terrain_cap())
    }

    /// The row a creature standing on the floor at column `x` occupies,
    /// `water_rows - 1` on a flat floor.
    pub fn floor_row(&self, x: u16) -> u16 {
        self.water_rows()
            .saturating_sub(1)
            .saturating_sub(self.terrain_height(x))
    }

    /// [`Self::floor_row`] for a fractional position (the nearest column).
    pub fn floor_row_at(&self, x: f32) -> f32 {
        if self.width == 0 || !x.is_finite() {
            return f32::from(self.water_rows().saturating_sub(1));
        }
        let cx = x.round().clamp(0.0, f32::from(self.width - 1)) as u16;
        f32::from(self.floor_row(cx))
    }

    /// The tank height a rooted plant sees: the water above its own column's
    /// ground. Floating plants ignore the floor.
    pub fn plant_rows(&self, plant: &Plant) -> u16 {
        let water = self.water_rows();
        let floating = self
            .registry
            .plants
            .get(&plant.species_id)
            .is_some_and(|d| d.placement == crate::content::PlantPlacement::Floating);
        if floating {
            water
        } else {
            water.saturating_sub(self.terrain_height(plant.x)).max(1)
        }
    }

    /// Whether any column is off the flat floor.
    pub fn has_terrain(&self) -> bool {
        (0..self.width).any(|x| self.terrain_height(x) > 0)
    }

    /// The column heights for drawing, `width` entries long.
    pub fn terrain_profile(&self) -> Vec<u16> {
        (0..self.width).map(|x| self.terrain_height(x)).collect()
    }

    /// Apply one sculpting stroke centred on column `x` with a brush of
    /// `radius` columns either side. Returns whether anything changed.
    pub fn sculpt(&mut self, x: u16, tool: Sculpt, radius: u16) -> bool {
        if self.width == 0 || x >= self.width || self.terrain_cap() == 0 {
            return false;
        }
        let radius = i32::from(radius.min(MAX_BRUSH_RADIUS));
        let before = self.terrain_profile();
        let mut heights: Vec<i32> = before.iter().map(|&h| i32::from(h)).collect();
        let cap = i32::from(self.terrain_cap());
        let centre = i32::from(x);
        let span = |i: i32| (i - centre).abs();
        let lo = (centre - radius).max(0);
        let hi = (centre + radius).min(i32::from(self.width) - 1);

        match tool {
            Sculpt::Raise => {
                let peak = (heights[x as usize] + 1).min(cap);
                for i in lo..=hi {
                    let want = peak - span(i) / SLOPE_RUN;
                    heights[i as usize] = heights[i as usize].max(want).min(cap);
                }
            }
            Sculpt::Lower => {
                let floor = (heights[x as usize] - 1).max(0);
                for i in lo..=hi {
                    let want = floor + span(i) / SLOPE_RUN;
                    heights[i as usize] = heights[i as usize].min(want).max(0);
                }
            }
            Sculpt::Smooth => {
                let snapshot = heights.clone();
                for i in lo..=hi {
                    let from = (i - 1).max(0) as usize;
                    let to = ((i + 1) as usize).min(snapshot.len() - 1);
                    let window = &snapshot[from..=to];
                    let sum: i32 = window.iter().sum();
                    heights[i as usize] = (sum as f32 / window.len() as f32).round() as i32;
                }
            }
        }

        let after: Vec<u16> = heights.iter().map(|&h| h.clamp(0, cap) as u16).collect();
        if after == before {
            return false;
        }
        self.set_terrain(&after);
        true
    }

    /// Level the whole floor.
    pub fn flatten_terrain(&mut self) -> bool {
        if !self.has_terrain() {
            return false;
        }
        self.set_terrain(&vec![0; usize::from(self.width)]);
        true
    }

    /// Replace the visible part of the profile and re-seat whatever rests on
    /// the floor. Columns beyond the tank (kept from a wider window) are left
    /// alone so they come back if the tank grows again.
    fn set_terrain(&mut self, heights: &[u16]) {
        if self.terrain.len() < heights.len() {
            self.terrain.resize(heights.len(), 0);
        }
        for (slot, &h) in self.terrain.iter_mut().zip(heights) {
            *slot = h.min(MAX_TERRAIN_HEIGHT) as u8;
        }
        self.settle_on_terrain();
    }

    /// Move everything that stands or lies on the floor so it sits on the
    /// ground as it is now, rather than inside a new mound or above a dip.
    pub(super) fn settle_on_terrain(&mut self) {
        if self.width == 0 || self.water_rows() == 0 {
            return;
        }
        self.ground_creatures();
        self.settle_particles();
        self.settle_floor_algae();
        // Structures (climbable hardscape and plants) have moved with the
        // ground; keep their algae and climbers attached to them.
        let structures = self.structures();
        self.sync_structure_algae(&structures);
        self.reseat_climbers(&structures);
    }

    /// Keep swimmers and crawlers out of the ground. Cheap enough to run
    /// every tick.
    pub(super) fn ground_creatures(&mut self) {
        if self.width == 0 || !self.has_terrain() {
            return;
        }
        let (width, water) = (self.width, self.water_rows());
        let fish_limits: Vec<f32> = self
            .fish
            .iter()
            .map(|f| {
                let species = self.registry.species.get(&f.species_id);
                let (min_x, _, _, max_y) =
                    crate::sim::entities::valid_bounds(width, water, species, f.life_stage);
                // The tallest ground under any column of the sprite.
                let lift = self.max_terrain_between(f.x - min_x, f.x + min_x);
                max_y - f32::from(lift)
            })
            .collect();
        for (fish, limit) in self.fish.iter_mut().zip(fish_limits) {
            if fish.y > limit {
                fish.y = limit.max(0.0);
                fish.vy = fish.vy.min(0.0);
            }
        }
        let inv_limits: Vec<f32> = self
            .invertebrates
            .iter()
            .map(|i| {
                // The gravel under the whole sprite, as the renderer sees it.
                let (left, right) = self
                    .registry
                    .species
                    .get(&i.species_id)
                    .map_or((0, 0), |d| {
                        let w = d.sprite.width().max(1) as u16;
                        let ax = d.sprite.anchor.x.min(w - 1);
                        (ax, w - 1 - ax)
                    });
                let lift = self.max_terrain_between(i.x - f32::from(left), i.x + f32::from(right));
                f32::from(water - 1) - f32::from(lift)
            })
            .collect();
        for (inv, limit) in self.invertebrates.iter_mut().zip(inv_limits) {
            if inv.y > limit {
                inv.y = limit.max(0.0);
            }
        }
    }

    /// Tallest ground in the columns `from..=to` (fractional positions, clipped
    /// to the tank).
    fn max_terrain_between(&self, from: f32, to: f32) -> u16 {
        if self.width == 0 || !from.is_finite() || !to.is_finite() {
            return 0;
        }
        let max_x = f32::from(self.width - 1);
        let lo = from.clamp(0.0, max_x).floor() as u16;
        let hi = to.clamp(0.0, max_x).ceil() as u16;
        (lo..=hi).map(|x| self.terrain_height(x)).max().unwrap_or(0)
    }

    /// Food and waste lying on the floor move with it.
    fn settle_particles(&mut self) {
        let drops: Vec<f32> = self
            .food
            .iter()
            .map(|f| self.floor_row_at(f.x))
            .chain(self.waste.iter().map(|w| self.floor_row_at(w.x)))
            .collect();
        let mut drops = drops.into_iter();
        for f in &mut self.food {
            let ground = drops.next().unwrap_or(0.0);
            if f.settled_secs.is_some() || f.y > ground {
                f.y = ground;
            }
        }
        for w in &mut self.waste {
            let ground = drops.next().unwrap_or(0.0);
            if w.settled_secs.is_some() || w.y > ground {
                w.y = ground;
            }
        }
    }

    /// Algae and eggs on the gravel follow the surface.
    fn settle_floor_algae(&mut self) {
        let grounds: Vec<u16> = self.algae.iter().map(|a| self.floor_row(a.x)).collect();
        for (patch, ground) in self.algae.iter_mut().zip(grounds) {
            if patch.surface == crate::sim::invertebrates::AlgaeSurface::Substrate {
                patch.y = ground;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::entities::{ColorVariant, LifeStage};

    fn tank() -> World {
        World::with_seed(80, 30, 11)
    }

    #[test]
    fn flat_floor_is_the_default() {
        let world = tank();
        assert!(!world.has_terrain());
        assert_eq!(world.floor_row(10), world.water_rows() - 1);
    }

    #[test]
    fn raising_builds_a_sloped_mound() {
        let mut world = tank();
        for _ in 0..4 {
            assert!(world.sculpt(40, Sculpt::Raise, 4));
        }
        let peak = world.terrain_height(40);
        assert_eq!(peak, 4);
        assert!(world.terrain_height(41) <= peak);
        assert!(world.terrain_height(43) < peak, "the mound slopes away");
        assert_eq!(world.terrain_height(20), 0, "far columns stay flat");
        assert_eq!(world.floor_row(40), world.water_rows() - 1 - 4);
    }

    #[test]
    fn heights_are_capped_and_lowering_returns_to_flat() {
        let mut world = tank();
        for _ in 0..30 {
            world.sculpt(10, Sculpt::Raise, 2);
        }
        assert_eq!(world.terrain_height(10), world.terrain_cap());
        // A lowering stroke dents the centre and slopes into the sides, so
        // levelling a hill takes strokes across it.
        for _ in 0..40 {
            for x in 4..=16 {
                world.sculpt(x, Sculpt::Lower, 1);
            }
        }
        assert!(!world.has_terrain());
        assert!(!world.sculpt(10, Sculpt::Lower, 3), "already flat");
    }

    #[test]
    fn lowering_digs_a_valley_between_hills() {
        let mut world = tank();
        for _ in 0..5 {
            world.sculpt(30, Sculpt::Raise, 3);
            world.sculpt(50, Sculpt::Raise, 3);
            world.sculpt(40, Sculpt::Raise, 3);
        }
        for _ in 0..5 {
            world.sculpt(40, Sculpt::Lower, 1);
        }
        assert!(world.terrain_height(40) < world.terrain_height(30));
        assert!(world.terrain_height(40) < world.terrain_height(50));
    }

    #[test]
    fn smoothing_flattens_a_spike() {
        let mut world = tank();
        for _ in 0..6 {
            world.sculpt(40, Sculpt::Raise, 0);
        }
        let spike = world.terrain_height(40);
        assert!(spike >= 5);
        world.sculpt(40, Sculpt::Smooth, 2);
        assert!(world.terrain_height(40) < spike);
        assert!(world.terrain_height(39) > 0);
    }

    #[test]
    fn tiny_tanks_cannot_be_sculpted() {
        let mut world = World::with_seed(40, 6, 3);
        assert_eq!(world.terrain_cap(), 1);
        assert!(world.sculpt(10, Sculpt::Raise, 1));
        assert_eq!(world.terrain_height(10), 1);
        let mut shallow = World::with_seed(40, 4, 3);
        assert!(!shallow.sculpt(10, Sculpt::Raise, 1));
    }

    #[test]
    fn rooted_things_ride_the_ground() {
        let mut world = tank();
        let id = world.place_decoration("rock", 40).unwrap();
        let def = world.registry.decor.get("rock").unwrap().clone();
        let placed = |w: &World| w.decorations.iter().find(|d| d.id == id).unwrap().clone();
        let flat = world.decoration_footprint(&placed(&world), &def).unwrap();
        for _ in 0..3 {
            world.sculpt(40, Sculpt::Raise, 3);
        }
        let lifted = world.decoration_footprint(&placed(&world), &def).unwrap();
        assert_eq!(lifted.3 + 3, flat.3, "the rock sits three rows higher");
        assert_eq!(lifted.2 + 3, flat.2);
    }

    #[test]
    fn plants_see_a_shorter_tank_on_a_mound() {
        let mut world = tank();
        let plant = world.plants.first().cloned().unwrap();
        let x = plant.x;
        let flat = world.plant_rows(&plant);
        for _ in 0..3 {
            world.sculpt(x, Sculpt::Raise, 2);
        }
        let rows = world.plant_rows(&plant);
        if world
            .registry
            .plants
            .get(&plant.species_id)
            .is_some_and(|d| d.placement != crate::content::PlantPlacement::Floating)
        {
            assert_eq!(rows, flat - 3);
        }
    }

    #[test]
    fn fish_cannot_sink_into_a_mound() {
        let mut world = tank();
        world.fish.clear();
        world
            .spawn_fish(
                "corydoras_catfish",
                LifeStage::Adult,
                ColorVariant::Standard,
            )
            .unwrap();
        for _ in 0..6 {
            world.sculpt(40, Sculpt::Raise, 6);
        }
        for tick in 0..400 {
            let bottom = f32::from(world.water_rows() - 1);
            let fish = &mut world.fish[0];
            fish.x = 38.0 + (tick % 5) as f32;
            fish.y = bottom;
            world.step();
            let fish = &world.fish[0];
            let lift = world.max_terrain_between(fish.x - 2.0, fish.x + 2.0);
            assert!(
                fish.y <= f32::from(world.water_rows() - 1 - lift) + 0.001,
                "tick {tick}: fish at {}",
                fish.y
            );
        }
    }

    #[test]
    fn settled_food_rides_up_with_the_floor() {
        let mut world = tank();
        world.feed(world.active_food);
        world.food[0].x = 40.0;
        world.food[0].settled_secs = Some(0.0);
        world.food[0].y = f32::from(world.water_rows() - 1);
        world.sculpt(40, Sculpt::Raise, 1);
        world.sculpt(40, Sculpt::Raise, 1);
        assert_eq!(world.food[0].y, f32::from(world.floor_row(40)));
    }

    #[test]
    fn the_profile_survives_a_resize() {
        let mut world = tank();
        for _ in 0..3 {
            world.sculpt(70, Sculpt::Raise, 2);
        }
        world.resize(50, 30);
        assert_eq!(world.terrain_height(70), 0, "out of the tank");
        world.resize(80, 30);
        assert_eq!(world.terrain_height(70), 3, "and back again");
    }
}
