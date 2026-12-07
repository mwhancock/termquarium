//! Dynamic, living aquatic flora driven by [`PlantSpeciesDef`] in
//! [`ContentRegistry`].
//!
//! Plants anchor to the substrate (or float at the surface for floating
//! species), grow over time as they absorb dissolved nitrates and settled
//! waste, and spread runners into nearby columns once mature. Dense plant
//! clusters shelter fish fry and baby shrimp from hungry adult fish. If left
//! unchecked, tall stems or crowded floor growth dim the tank light and
//! obstruct swimming lanes until the player trims them back with `t`.

use std::f32::consts::TAU;

use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::content::{PlantArt, PlantPlacement, PlantSpeciesDef, SpreadMode};
use crate::sim::World;
use crate::sim::entities::Obstacle;
use crate::sim::events::SoundEvent;
use crate::sim::invertebrates::MAX_TANK_POINTS;

/// Roughly one starter plant per this many columns when seeding the tank.
const FLORA_SPACING: u16 = 9;

/// A plant taller than this fraction of `water_rows` is overgrown.
pub const OVERGROWTH_HEIGHT_FRACTION: f32 = 0.75;
/// Rooted plant floor coverage above this fraction of tank width is overcrowded.
pub const OVERGROWTH_FLOOR_FRACTION: f32 = 0.45;
/// Floating plant surface coverage above this fraction of tank width is overcrowded.
pub const OVERGROWTH_SURFACE_FRACTION: f32 = 0.40;
/// Target height fraction when trimming overgrown tall plants back.
const TRIM_TARGET_HEIGHT_FRACTION: f32 = 0.45;
/// Target floor coverage fraction when thinning overcrowded plants.
const TRIM_TARGET_FLOOR_FRACTION: f32 = 0.35;
/// Target surface coverage fraction when thinning overcrowded floating plants.
const TRIM_TARGET_SURFACE_FRACTION: f32 = 0.28;

/// Horizontal distance (in columns) within which plants form a dense cluster.
pub const CLUSTER_RADIUS: u16 = 4;

/// Water-quality points stabilised per hour per unit of plant waste absorption.
const PLANT_STABILISATION: f32 = 8.0;
/// Maximum fraction by which plants can suppress algae growth.
const MAX_ALGAE_SUPPRESSION: f32 = 0.75;
/// Minimum tank light level even under severe overgrowth.
pub const MIN_TANK_LIGHT: f32 = 0.35;

/// Base Tank Points awarded per overgrown plant trimmed back.
const POINTS_PER_TRIM_PLANT: u32 = 3;
/// Bonus Tank Points per segment trimmed off an overgrown stem.
const POINTS_PER_TRIM_SEGMENT: f32 = 0.75;
/// Tank Points awarded per excess crowding plant thinned out.
const POINTS_PER_THINNED_PLANT: u32 = 5;

/// Default reach, in columns, of a runner and of a drifting offshoot.
const RUNNER_DISTANCE: u16 = 3;
const DRIFT_DISTANCE: u16 = 8;

/// A single living aquatic plant in the tank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plant {
    pub id: u64,
    pub species_id: String,
    /// Column the plant was originally rooted or placed in.
    pub home_x: u16,
    /// Current column after clamping to the tank width.
    pub x: u16,
    /// Continuous growth progress:
    /// - `PlantArt::Segmented`: height in segments (`min..=max`).
    /// - `PlantArt::Staged`: stage progress (`0.0..=(stages.len() - 1)`).
    pub growth: f32,
    /// Age in simulation seconds.
    pub age_secs: f32,
    /// Phase offset into the sway cycle so plants don't move in lockstep.
    pub phase: f32,
    /// Tick offset for staged sprite animation frames.
    pub anim_offset: u64,
}

/// Summary of what [`World::trim_plants`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrimResult {
    /// Overgrown tall plants cut back to a healthy mid-height.
    pub trimmed: usize,
    /// Excess crowding plants thinned out to restore floor space.
    pub thinned: usize,
    /// Tank Points earned from the trimmings.
    pub points_awarded: u32,
}

impl Plant {
    /// Whether this plant fits inside the current tank without being pushed
    /// onto the right wall by a shrink.
    pub fn is_visible(&self, width: u16, water_rows: u16) -> bool {
        width > 0 && water_rows > 0 && self.home_x < width && self.x == self.home_x
    }

    /// Active stage index for a `PlantArt::Staged` species.
    pub fn stage_index(&self, def: &PlantSpeciesDef) -> usize {
        match &def.art {
            PlantArt::Staged(art) => {
                (self.growth.floor().max(0.0) as usize).min(art.stages.len().saturating_sub(1))
            }
            PlantArt::Segmented(_) => 0,
        }
    }

    /// Height in rows this plant currently occupies in the tank.
    pub fn rendered_height(&self, def: &PlantSpeciesDef, water_rows: u16) -> u16 {
        if water_rows == 0 {
            return 0;
        }
        match &def.art {
            PlantArt::Segmented(art) => {
                let raw = (self.growth.floor().max(1.0) as u16).min(art.height.max.max(1));
                // Leave the surface row free when there's room for it.
                raw.min(water_rows.saturating_sub(1))
            }
            PlantArt::Staged(art) => {
                let stage = &art.stages[self.stage_index(def)];
                (stage.height().max(1) as u16).min(water_rows)
            }
        }
    }

    /// How mature the plant is on a `0.2..=1.0` scale, used to weight waste
    /// absorption and algae suppression.
    pub fn maturity(&self, def: &PlantSpeciesDef) -> f32 {
        match &def.art {
            PlantArt::Segmented(art) => {
                let max = f32::from(art.height.max.max(1));
                (self.growth / max).clamp(0.2, 1.0)
            }
            PlantArt::Staged(art) => {
                let total = art.stages.len().max(1) as f32;
                ((self.growth + 1.0) / total).clamp(0.25, 1.0)
            }
        }
    }

    /// Whether the plant is mature enough to send out runners.
    pub fn is_mature(&self, def: &PlantSpeciesDef) -> bool {
        match &def.art {
            PlantArt::Segmented(art) => {
                let min = f32::from(art.height.min);
                let max = f32::from(art.height.max.max(art.height.min));
                let threshold = min + (max - min) * 0.35;
                self.growth >= threshold
            }
            PlantArt::Staged(art) => self.stage_index(def) + 1 >= art.stages.len(),
        }
    }

    /// Bounding box `(left_x, right_x, top_y, bottom_y)` in tank water cells.
    pub fn footprint(
        &self,
        def: &PlantSpeciesDef,
        water_rows: u16,
    ) -> Option<(u16, u16, u16, u16)> {
        if water_rows == 0 {
            return None;
        }
        let max_y = water_rows - 1;
        match &def.art {
            PlantArt::Segmented(_) => {
                let h = self.rendered_height(def, water_rows);
                if h == 0 {
                    return None;
                }
                let bottom_y = max_y;
                let top_y = bottom_y.saturating_sub(h - 1);
                Some((self.x, self.x, top_y, bottom_y))
            }
            PlantArt::Staged(art) => {
                let sprite = &art.stages[self.stage_index(def)];
                let w = sprite.width().max(1) as u16;
                let h = (sprite.height().max(1) as u16).min(water_rows);
                let ax = sprite.anchor.x.min(w - 1);
                let left_x = self.x.saturating_sub(ax);
                let right_x = self.x.saturating_add(w - 1 - ax);
                let (top_y, bottom_y) = match def.placement {
                    PlantPlacement::Floating => (0, (h - 1).min(max_y)),
                    PlantPlacement::Rooted | PlantPlacement::Attached => {
                        (max_y.saturating_sub(h - 1), max_y)
                    }
                };
                Some((left_x, right_x, top_y, bottom_y))
            }
        }
    }

    /// Glyph for a segmented plant at `segment` (`0` = bottom) and `tick`.
    pub fn segment_glyph(
        &self,
        def: &PlantSpeciesDef,
        segment: u16,
        height: u16,
        tick: u64,
    ) -> char {
        let PlantArt::Segmented(art) = &def.art else {
            return '|';
        };
        if segment + 1 == height
            && let Some(tip) = art.tip
        {
            return tip;
        }
        if art.sway.is_empty() {
            return '|';
        }
        let t = tick as f32 * 0.25 + self.phase + f32::from(segment) * 0.7;
        if art.sway.len() == 2 {
            if t.sin() >= 0.0 {
                art.sway[1]
            } else {
                art.sway[0]
            }
        } else {
            let norm = (t.sin() * 0.5 + 0.5).clamp(0.0, 0.999);
            let idx = (norm * art.sway.len() as f32) as usize;
            art.sway[idx.min(art.sway.len() - 1)]
        }
    }

    /// Whether this plant has grown past 75% of the tank's water height.
    pub fn is_height_overgrown(&self, def: &PlantSpeciesDef, water_rows: u16) -> bool {
        if water_rows == 0 || def.placement == PlantPlacement::Floating {
            return false;
        }
        f32::from(self.rendered_height(def, water_rows))
            > f32::from(water_rows) * OVERGROWTH_HEIGHT_FRACTION
    }
}

/// Shop price of a plant cutting in Tank Points.
pub fn plant_price(def: &PlantSpeciesDef) -> u32 {
    let rarity = 1.0 / def.spawn_weight.max(0.1);
    let base = 8.0;
    let utility = 1.0 + def.effects.waste_absorption_per_hour * 1.5 + def.effects.algae_suppression;
    ((base * rarity.sqrt() * utility).round() as u32).clamp(5, 250)
}

fn starting_growth(def: &PlantSpeciesDef) -> f32 {
    match &def.art {
        PlantArt::Segmented(art) => f32::from(art.height.min.max(1)),
        PlantArt::Staged(_) => 0.0,
    }
}

/// The configured spread mode, or the natural one for the placement.
fn spread_mode(def: &PlantSpeciesDef) -> SpreadMode {
    def.growth.spread_mode.unwrap_or(match def.placement {
        PlantPlacement::Floating => SpreadMode::SurfaceDrift,
        PlantPlacement::Rooted | PlantPlacement::Attached => SpreadMode::Runners,
    })
}

/// Columns a new cutting covers to the left and right of its root.
fn seedling_reach(def: &PlantSpeciesDef) -> (u16, u16) {
    match &def.art {
        PlantArt::Segmented(_) => (0, 0),
        PlantArt::Staged(art) => art.stages.first().map_or((0, 0), |sprite| {
            let w = sprite.width().max(1) as u16;
            let left = sprite.anchor.x.min(w - 1);
            (left, w - 1 - left)
        }),
    }
}

fn max_growth(def: &PlantSpeciesDef) -> f32 {
    match &def.art {
        PlantArt::Segmented(art) => f32::from(art.height.max.max(art.height.min).max(1)),
        PlantArt::Staged(art) => art.stages.len().saturating_sub(1) as f32,
    }
}

impl World {
    /// Plants whose root column fits inside the current tank width.
    pub fn visible_plants(&self) -> impl Iterator<Item = &Plant> {
        let width = self.width;
        let water_rows = self.water_rows();
        self.plants
            .iter()
            .filter(move |p| p.is_visible(width, water_rows))
    }

    /// How many plants of `species_id` are currently in the tank.
    pub fn plant_count(&self, species_id: &str) -> usize {
        self.plants
            .iter()
            .filter(|p| p.species_id == species_id)
            .count()
    }

    /// Plant a single cutting of `species_id` at column `x`.
    pub fn plant_at(
        &mut self,
        species_id: &str,
        x: u16,
        initial_growth: Option<f32>,
    ) -> Option<u64> {
        let def = self.registry.plants.get(species_id)?;
        let growth = initial_growth
            .unwrap_or_else(|| starting_growth(def))
            .clamp(0.0, max_growth(def));
        let id = self.next_plant_id;
        self.next_plant_id = self.next_plant_id.wrapping_add(1);
        let max_x = self.width.saturating_sub(1);
        let plant = Plant {
            id,
            species_id: species_id.to_string(),
            home_x: x,
            x: if self.width == 0 { 0 } else { x.min(max_x) },
            growth,
            age_secs: 0.0,
            phase: self.rng.random_range(0.0..TAU),
            anim_offset: self.rng.random_range(0..64u64),
        };
        self.plants.push(plant);
        Some(id)
    }

    /// Seed rooted starter plants into any columns the tank has never been wide
    /// enough for. Plants are never deleted on shrink so widening restores them.
    pub(super) fn seed_flora(&mut self) {
        if self.width == 0 || self.water_rows() == 0 {
            return;
        }
        let rooted: Vec<(String, f32)> = self
            .registry
            .plants
            .iter()
            .filter(|p| p.placement == PlantPlacement::Rooted && p.spawn_weight > 0.0)
            .map(|p| (p.id.clone(), p.spawn_weight))
            .collect();
        if rooted.is_empty() {
            return;
        }
        let total_weight: f32 = rooted.iter().map(|(_, w)| *w).sum();

        if self.flora_seeded_to == 0 {
            self.flora_seeded_to = self.rng.random_range(1..=FLORA_SPACING.min(self.width));
        }

        while self.flora_seeded_to < self.width {
            let x = self.flora_seeded_to;
            if !self.column_occupied(x, PlantPlacement::Rooted) {
                let mut roll = self.rng.random_range(0.0..total_weight);
                let mut chosen = &rooted[0].0;
                for (id, w) in &rooted {
                    roll -= *w;
                    if roll <= 0.0 {
                        chosen = id;
                        break;
                    }
                }
                let species_id = chosen.clone();
                if let Some(def) = self.registry.plants.get(&species_id) {
                    let init = match &def.art {
                        PlantArt::Segmented(art) => {
                            let lo = f32::from(art.height.min.max(1));
                            let hi = (lo + 3.0).min(f32::from(art.height.max.max(1)));
                            if hi > lo {
                                self.rng.random_range(lo..=hi)
                            } else {
                                lo
                            }
                        }
                        PlantArt::Staged(art) => {
                            let max_stage = art.stages.len().saturating_sub(1);
                            if max_stage > 0 {
                                self.rng.random_range(0.0..=1.0f32.min(max_stage as f32))
                            } else {
                                0.0
                            }
                        }
                    };
                    self.plant_at(&species_id, x, Some(init));
                }
            }
            let step = self
                .rng
                .random_range(FLORA_SPACING / 2..=FLORA_SPACING * 3 / 2)
                .max(3);
            self.flora_seeded_to = self.flora_seeded_to.saturating_add(step);
        }
    }

    pub(super) fn clamp_plants(&mut self) {
        let max_x = self.width.saturating_sub(1);
        for plant in &mut self.plants {
            plant.x = if self.width == 0 {
                0
            } else {
                plant.home_x.min(max_x)
            };
        }
    }

    fn column_occupied(&self, x: u16, placement: PlantPlacement) -> bool {
        self.plants.iter().any(|p| {
            p.home_x == x
                && self.registry.plants.get(&p.species_id).is_some_and(|d| {
                    (d.placement == PlantPlacement::Floating)
                        == (placement == PlantPlacement::Floating)
                })
        })
    }

    /// Pick an open column for an offshoot of plant `parent_id`, following its
    /// species' spread mode. `None` when the species is at its limit or there
    /// is no room.
    fn offshoot_column(&mut self, parent_id: u64) -> Option<u16> {
        let width = self.width;
        let parent = self.plants.iter().find(|p| p.id == parent_id)?;
        let def = self.registry.plants.get(&parent.species_id)?;
        if let Some(max) = def.growth.max_count
            && self.plant_count(&parent.species_id) >= usize::from(max)
        {
            return None;
        }
        let (reach_left, reach_right) = seedling_reach(def);
        let (reach_left, reach_right) = (i32::from(reach_left), i32::from(reach_right));
        let origin = i32::from(parent.x);
        let around = |distance: u16| -> Vec<i32> {
            let d = i32::from(distance.min(width));
            (origin - d..=origin + d).collect()
        };
        let candidates = match spread_mode(def) {
            SpreadMode::None => return None,
            SpreadMode::Runners => around(def.growth.spread_distance.unwrap_or(RUNNER_DISTANCE)),
            SpreadMode::SurfaceDrift => {
                around(def.growth.spread_distance.unwrap_or(DRIFT_DISTANCE))
            }
            SpreadMode::HorizontalMat => {
                let (left, right, _, _) = parent.footprint(def, self.plant_rows(parent))?;
                vec![
                    i32::from(left) - 1 - reach_right,
                    i32::from(right) + 1 + reach_left,
                ]
            }
        };

        // Spans already taken in the same layer (surface or substrate).
        let placement = def.placement;
        let floating = placement == PlantPlacement::Floating;
        let taken: Vec<(i32, i32)> = self
            .visible_plants()
            .filter_map(|p| {
                let d = self.registry.plants.get(&p.species_id)?;
                if (d.placement == PlantPlacement::Floating) != floating {
                    return None;
                }
                let (l, r, _, _) = p.footprint(d, self.plant_rows(p))?;
                Some((i32::from(l), i32::from(r)))
            })
            .collect();
        let open: Vec<u16> = candidates
            .into_iter()
            .filter(|&x| {
                let (left, right) = (x - reach_left, x + reach_right);
                left >= 0
                    && right < i32::from(width)
                    && taken.iter().all(|&(l, r)| right < l || left > r)
            })
            .map(|x| x as u16)
            // Also respects plants hidden by a tank shrink.
            .filter(|&x| !self.column_occupied(x, placement))
            .collect();
        if open.is_empty() {
            return None;
        }
        Some(open[self.rng.random_range(0..open.len())])
    }

    /// Plant one offshoot of `parent_id`, if its species has room to spread.
    fn sprout_offshoot(&mut self, parent_id: u64) {
        if let Some(x) = self.offshoot_column(parent_id)
            && let Some(parent) = self.plants.iter().find(|p| p.id == parent_id)
        {
            let species_id = parent.species_id.clone();
            self.plant_at(&species_id, x, None);
        }
    }

    /// Advance plant growth, waste/nitrate absorption, runner spreading and
    /// lifespan by `dt` simulated seconds.
    pub(super) fn step_flora(&mut self, dt: f32) {
        if dt <= 0.0 || !dt.is_finite() || self.width == 0 || self.water_rows() == 0 {
            return;
        }
        let width = self.width;
        let water_rows = self.water_rows();
        let hours = dt / 3600.0;
        let light = self.tank_light();

        // Ambient nitrates (from lowered water quality) and settled organic
        // debris fertilize plants.
        let ambient_nitrates = ((100.0 - self.water_quality) / 50.0).clamp(0.0, 2.0);
        let settled_waste = self
            .waste
            .iter()
            .filter(|w| w.settled_secs.is_some())
            .count() as f32;
        let rotting_food = self.food.iter().filter(|f| f.is_rotting()).count() as f32;
        let debris_nutrients = (settled_waste * 0.08 + rotting_food * 0.1).min(1.5);
        let nutrient_bonus = (1.0 + ambient_nitrates * 0.6 + debris_nutrients).clamp(0.75, 3.0);

        let mut total_absorption = 0.0f32;
        let mut floating_absorption = 0.0f32;
        let mut spreading: Vec<u64> = Vec::new();
        let mut expired_ids: Vec<u64> = Vec::new();
        let mut waste_absorbed_columns: Vec<u16> = Vec::new();

        for plant in &mut self.plants {
            if !plant.is_visible(width, water_rows) {
                continue;
            }
            let Some(def) = self.registry.plants.get(&plant.species_id) else {
                continue;
            };

            plant.age_secs += dt;
            if let Some(lifespan_hours) = def.growth.lifespan_hours
                && plant.age_secs >= lifespan_hours * 3600.0
            {
                expired_ids.push(plant.id);
                continue;
            }

            let temp_ok = self.temperature_c >= def.growth.temperature.min
                && self.temperature_c <= def.growth.temperature.max;
            let temp_factor = if temp_ok { 1.0 } else { 0.35 };

            // Waste & nitrate absorption slows down water quality decay.
            let absorption = def.effects.waste_absorption_per_hour * plant.maturity(def);
            total_absorption += absorption;
            if def.placement == PlantPlacement::Floating {
                floating_absorption += absorption;
            }

            // Grow taller / advance stage.
            let max_g = max_growth(def);
            if plant.growth < max_g && def.growth.growth_per_hour > 0.0 {
                let delta =
                    def.growth.growth_per_hour * nutrient_bonus * temp_factor * light * hours;
                plant.growth = (plant.growth + delta).min(max_g);
            }

            // Rooted plants occasionally dissolve a settled waste particle near
            // their roots as they take up nitrates.
            if def.placement != PlantPlacement::Floating && absorption > 0.0 {
                let absorb_prob = f64::from(absorption * 2.0 * hours).clamp(0.0, 1.0);
                if self.rng.random_bool(absorb_prob) {
                    waste_absorbed_columns.push(plant.x);
                }
            }

            // Mature plants spread into nearby columns.
            if plant.is_mature(def)
                && spread_mode(def) != SpreadMode::None
                && def.growth.spread_chance_per_hour > 0.0
            {
                let spread_prob =
                    f64::from(def.growth.spread_chance_per_hour * nutrient_bonus * hours)
                        .clamp(0.0, 1.0);
                if self.rng.random_bool(spread_prob) {
                    spreading.push(plant.id);
                }
            }
        }

        // Remove expired plants.
        if !expired_ids.is_empty() {
            self.plants.retain(|p| !expired_ids.contains(&p.id));
        }

        // Apply waste/nitrate/ammonia absorption to water chemistry.
        if total_absorption > 0.0 {
            self.water_quality = (self.water_quality
                + total_absorption * PLANT_STABILISATION * hours)
                .clamp(0.0, 100.0);
            // Plants draw down dissolved nitrates and some ammonia; floating
            // stem clusters (like Hornwort) absorb both especially rapidly.
            let nitrate_draw = (total_absorption * 2.5 + floating_absorption * 3.5) * hours;
            let ammonia_draw = (total_absorption * 0.12 + floating_absorption * 0.35) * hours;
            self.nitrate = (self.nitrate - nitrate_draw).clamp(0.0, 80.0);
            self.ammonia = (self.ammonia - ammonia_draw).clamp(0.0, 8.0);
        }

        // Dissolve settled waste near absorbing roots.
        for col in waste_absorbed_columns {
            if let Some(idx) = self
                .waste
                .iter()
                .position(|w| w.settled_secs.is_some() && (w.x - f32::from(col)).abs() <= 2.5)
            {
                self.waste.swap_remove(idx);
            }
        }

        // Sprout offshoots one at a time so each sees the ones before it
        // (capped at one plant per column of tank width).
        for parent_id in spreading {
            if self.plants.len() >= usize::from(width) {
                break;
            }
            self.sprout_offshoot(parent_id);
        }
    }

    /// Fraction (`0.0..=MAX_ALGAE_SUPPRESSION`) by which living plants suppress
    /// algae growth, derived from each species' `effects.algae_suppression`.
    pub fn plant_algae_suppression(&self) -> f32 {
        let sum: f32 = self
            .visible_plants()
            .filter_map(|p| {
                let def = self.registry.plants.get(&p.species_id)?;
                Some(def.effects.algae_suppression * p.maturity(def))
            })
            .sum();
        sum.clamp(0.0, MAX_ALGAE_SUPPRESSION)
    }

    /// Whether `plant` forms dense enough cover to hide fry and shrimplets.
    ///
    /// A plant provides dense cover when it sits in a cluster (at least one
    /// other visible plant within [`CLUSTER_RADIUS`] columns), when it is a
    /// lush bushy rosette, or when it is a tall dense stem.
    pub fn plant_provides_cover(&self, plant: &Plant, def: &PlantSpeciesDef) -> bool {
        let water_rows = self.water_rows();
        if !plant.is_visible(self.width, water_rows) {
            return false;
        }
        if def.effects.shelters_fry {
            return true;
        }
        let in_cluster = self
            .visible_plants()
            .any(|other| other.id != plant.id && other.x.abs_diff(plant.x) <= CLUSTER_RADIUS);
        if in_cluster {
            return true;
        }
        match &def.art {
            PlantArt::Segmented(_) => plant.rendered_height(def, self.plant_rows(plant)) >= 5,
            PlantArt::Staged(art) => {
                let sprite = &art.stages[plant.stage_index(def)];
                sprite.width() >= 3 && sprite.height() >= 2
            }
        }
    }

    /// Whether `(x, y)` lies inside a dense plant cluster that shields fry and
    /// baby shrimp from predation.
    pub fn in_plant_cover(&self, x: f32, y: f32) -> bool {
        let water_rows = self.water_rows();
        if water_rows == 0 {
            return false;
        }
        self.visible_plants().any(|plant| {
            let Some(def) = self.registry.plants.get(&plant.species_id) else {
                return false;
            };
            if !self.plant_provides_cover(plant, def) {
                return false;
            }
            let Some((left_x, right_x, top_y, bottom_y)) =
                plant.footprint(def, self.plant_rows(plant))
            else {
                return false;
            };
            x >= f32::from(left_x) - 1.0
                && x <= f32::from(right_x) + 1.0
                && y >= f32::from(top_y) - 0.5
                && y <= f32::from(bottom_y) + 0.5
        })
    }

    /// Closest point inside a dense plant cluster to `(x, y)`, if any exists.
    pub fn nearest_plant_cover(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let water_rows = self.water_rows();
        if water_rows == 0 {
            return None;
        }
        self.visible_plants()
            .filter_map(|plant| {
                let def = self.registry.plants.get(&plant.species_id)?;
                if !self.plant_provides_cover(plant, def) {
                    return None;
                }
                let (left_x, right_x, top_y, bottom_y) =
                    plant.footprint(def, self.plant_rows(plant))?;
                let cx = x.clamp(f32::from(left_x), f32::from(right_x));
                let cy = y.clamp(f32::from(top_y), f32::from(bottom_y));
                Some((cx, cy))
            })
            .min_by(|a, b| {
                (a.0 - x)
                    .hypot(a.1 - y)
                    .total_cmp(&(b.0 - x).hypot(b.1 - y))
            })
    }

    /// Fraction of the tank floor width (`0.0..=1.0`) covered by visible rooted
    /// plants.
    pub fn floor_coverage(&self) -> f32 {
        let width = usize::from(self.width);
        let water_rows = self.water_rows();
        if width == 0 || water_rows == 0 {
            return 0.0;
        }
        let mut covered = vec![false; width];
        for plant in self.visible_plants() {
            let Some(def) = self.registry.plants.get(&plant.species_id) else {
                continue;
            };
            if def.placement == PlantPlacement::Floating {
                continue;
            }
            if let Some((left_x, right_x, _, _)) = plant.footprint(def, self.plant_rows(plant)) {
                let lo = usize::from(left_x).min(width - 1);
                let hi = usize::from(right_x).min(width - 1);
                for slot in &mut covered[lo..=hi] {
                    *slot = true;
                }
            }
        }
        let count = covered.into_iter().filter(|&c| c).count();
        count as f32 / width as f32
    }

    /// Fraction of the tank surface width (`0.0..=1.0`) covered by visible
    /// floating plants (e.g. Hornwort, Duckweed).
    pub fn surface_coverage(&self) -> f32 {
        let width = usize::from(self.width);
        let water_rows = self.water_rows();
        if width == 0 || water_rows == 0 {
            return 0.0;
        }
        let mut covered = vec![false; width];
        for plant in self.visible_plants() {
            let Some(def) = self.registry.plants.get(&plant.species_id) else {
                continue;
            };
            if def.placement != PlantPlacement::Floating {
                continue;
            }
            if let Some((left_x, right_x, _, _)) = plant.footprint(def, self.plant_rows(plant)) {
                let lo = usize::from(left_x).min(width - 1);
                let hi = usize::from(right_x).min(width - 1);
                for slot in &mut covered[lo..=hi] {
                    *slot = true;
                }
            }
        }
        let count = covered.into_iter().filter(|&c| c).count();
        count as f32 / width as f32
    }

    /// Number of visible plants that have grown past 75% of tank height.
    pub fn overgrown_plant_count(&self) -> usize {
        let water_rows = self.water_rows();
        self.visible_plants()
            .filter(|p| {
                self.registry
                    .plants
                    .get(&p.species_id)
                    .is_some_and(|def| p.is_height_overgrown(def, water_rows))
            })
            .count()
    }

    /// Whether the tank has overgrown tall plants, overcrowded floor space, or
    /// an overcrowded floating surface canopy.
    pub fn is_overgrown(&self) -> bool {
        self.overgrown_plant_count() > 0
            || self.floor_coverage() > OVERGROWTH_FLOOR_FRACTION
            || self.surface_coverage() > OVERGROWTH_SURFACE_FRACTION
    }

    /// Current tank light level in `MIN_TANK_LIGHT..=1.0`. Overgrown stems,
    /// crowded floor canopies, and dense floating mats dim the tank until trimmed.
    pub fn tank_light(&self) -> f32 {
        let tall = self.overgrown_plant_count() as f32;
        let floor_excess = (self.floor_coverage() - OVERGROWTH_FLOOR_FRACTION).max(0.0);
        let surface_excess = (self.surface_coverage() - OVERGROWTH_SURFACE_FRACTION).max(0.0);
        let dim = (tall * 0.08 + floor_excess * 1.2 + surface_excess * 1.4)
            .clamp(0.0, 1.0 - MIN_TANK_LIGHT);
        (1.0 - dim).clamp(MIN_TANK_LIGHT, 1.0)
    }

    /// Temporary swimming-lane obstacles created by overgrown plant canopies.
    pub fn overgrowth_obstacles(&self) -> Vec<Obstacle> {
        let water_rows = self.water_rows();
        if water_rows == 0 {
            return Vec::new();
        }
        let floor_crowded = self.floor_coverage() > OVERGROWTH_FLOOR_FRACTION;
        let mut obstacles = Vec::new();
        for plant in self.visible_plants() {
            let Some(def) = self.registry.plants.get(&plant.species_id) else {
                continue;
            };
            let Some((left_x, right_x, top_y, bottom_y)) =
                plant.footprint(def, self.plant_rows(plant))
            else {
                continue;
            };
            if plant.is_height_overgrown(def, water_rows) {
                // Upper half of an overgrown stem obstructs mid/upper lanes.
                let mid_y = top_y + (bottom_y.saturating_sub(top_y)) / 2;
                obstacles.push(Obstacle {
                    x: f32::from(left_x),
                    y: f32::from(top_y),
                    width: f32::from(right_x - left_x + 1),
                    height: f32::from(mid_y.saturating_sub(top_y) + 1),
                });
            } else if floor_crowded && def.placement != PlantPlacement::Floating {
                obstacles.push(Obstacle {
                    x: f32::from(left_x),
                    y: f32::from(top_y),
                    width: f32::from(right_x - left_x + 1),
                    height: f32::from(bottom_y.saturating_sub(top_y) + 1),
                });
            }
        }
        obstacles
    }

    /// Trim overgrown plants back to a healthy mid-height, thin overcrowded
    /// floor growth, award Tank Points for the trimmings, and restore light.
    pub fn trim_plants(&mut self) -> TrimResult {
        let width = self.width;
        let water_rows = self.water_rows();
        if width == 0 || water_rows == 0 {
            self.notify("Nothing to trim");
            return TrimResult::default();
        }

        let mut result = TrimResult::default();
        let target_height = (f32::from(water_rows) * TRIM_TARGET_HEIGHT_FRACTION).max(2.0);

        // 1. Cut back any plant taller than 75% of tank height.
        for plant in &mut self.plants {
            if !plant.is_visible(width, water_rows) {
                continue;
            }
            let Some(def) = self.registry.plants.get(&plant.species_id) else {
                continue;
            };
            if !plant.is_height_overgrown(def, water_rows) {
                continue;
            }
            match &def.art {
                PlantArt::Segmented(art) => {
                    let min_h = f32::from(art.height.min.max(1));
                    let max_h = f32::from(art.height.max.max(1));
                    let mid = target_height.clamp(min_h, max_h);
                    if plant.growth > mid {
                        let cut = (plant.growth - mid).max(1.0);
                        plant.growth = mid;
                        result.trimmed += 1;
                        result.points_awarded +=
                            POINTS_PER_TRIM_PLANT + (cut * POINTS_PER_TRIM_SEGMENT).round() as u32;
                    }
                }
                PlantArt::Staged(_) => {
                    if plant.growth > 0.0 {
                        plant.growth = (plant.growth - 1.0).max(0.0);
                        result.trimmed += 1;
                        result.points_awarded += POINTS_PER_TRIM_PLANT;
                    }
                }
            }
        }

        // 2. Thin overcrowded floor space back down to a healthy coverage.
        if self.floor_coverage() > OVERGROWTH_FLOOR_FRACTION {
            while self.floor_coverage() > TRIM_TARGET_FLOOR_FRACTION {
                // Pick the most crowded visible rooted plant (preferring younger
                // runners so established anchor plants remain).
                let candidate = self
                    .plants
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| {
                        p.is_visible(width, water_rows)
                            && self
                                .registry
                                .plants
                                .get(&p.species_id)
                                .is_some_and(|d| d.placement != PlantPlacement::Floating)
                    })
                    .max_by(|(_, a), (_, b)| {
                        let neighbors = |p: &Plant| {
                            self.plants
                                .iter()
                                .filter(|o| {
                                    o.id != p.id
                                        && o.is_visible(width, water_rows)
                                        && o.x.abs_diff(p.x) <= CLUSTER_RADIUS
                                })
                                .count()
                        };
                        neighbors(a)
                            .cmp(&neighbors(b))
                            .then_with(|| b.age_secs.total_cmp(&a.age_secs))
                    })
                    .map(|(idx, _)| idx);
                let Some(idx) = candidate else {
                    break;
                };
                self.plants.swap_remove(idx);
                result.thinned += 1;
                result.points_awarded += POINTS_PER_THINNED_PLANT;
            }
        }

        // 3. Thin overcrowded floating plants (e.g. Hornwort, Duckweed) so
        // light reaches the plants below.
        if self.surface_coverage() > OVERGROWTH_SURFACE_FRACTION {
            while self.surface_coverage() > TRIM_TARGET_SURFACE_FRACTION {
                let candidate = self
                    .plants
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| {
                        p.is_visible(width, water_rows)
                            && self
                                .registry
                                .plants
                                .get(&p.species_id)
                                .is_some_and(|d| d.placement == PlantPlacement::Floating)
                    })
                    .max_by(|(_, a), (_, b)| b.age_secs.total_cmp(&a.age_secs))
                    .map(|(idx, _)| idx);
                let Some(idx) = candidate else {
                    break;
                };
                self.plants.swap_remove(idx);
                result.thinned += 1;
                result.points_awarded += POINTS_PER_THINNED_PLANT;
            }
        }

        if result.trimmed == 0 && result.thinned == 0 {
            self.notify("Plants don't need trimming yet");
            return result;
        }

        // Algae goes out with the cuttings.
        let structures = self.structures();
        self.sync_structure_algae(&structures);

        self.tank_points =
            (self.tank_points + f64::from(result.points_awarded)).min(MAX_TANK_POINTS);
        let msg = match (result.trimmed, result.thinned) {
            (t, 0) => format!(
                "Trimmed {t} overgrown {} (+{} TP)",
                if t == 1 { "plant" } else { "plants" },
                result.points_awarded
            ),
            (0, n) => format!(
                "Thinned {n} crowded {} (+{} TP)",
                if n == 1 { "plant" } else { "plants" },
                result.points_awarded
            ),
            (t, n) => format!(
                "Trimmed {t} & thinned {n} plants (+{} TP)",
                result.points_awarded
            ),
        };
        self.notify(msg);
        self.emit_sound(SoundEvent::Trim);
        result
    }

    /// Buy a plant cutting (free when `charge` is off) and plant it in an
    /// open spot.
    pub fn acquire_plant(&mut self, plant_id: &str, charge: bool) -> Result<(), String> {
        let (price, name, placement) = match self.registry.plants.get(plant_id) {
            Some(def) => (plant_price(def), def.name.clone(), def.placement),
            None => return Err(format!("unknown plant `{plant_id}`")),
        };
        if charge && self.tank_points + f64::EPSILON < f64::from(price) {
            let msg = format!("need {price} TP for a {name} cutting");
            self.notify(msg.clone());
            return Err(msg);
        }
        if self.width == 0 || self.water_rows() == 0 {
            let msg = format!("no room to plant {name}");
            self.notify(msg.clone());
            return Err(msg);
        }
        let open: Vec<u16> = (0..self.width)
            .filter(|&x| !self.column_occupied(x, placement))
            .collect();
        if open.is_empty() {
            let msg = format!("no room left to plant {name}");
            self.notify(msg.clone());
            return Err(msg);
        }
        let x = open[self.rng.random_range(0..open.len())];
        self.plant_at(plant_id, x, None);
        if charge {
            self.tank_points -= f64::from(price);
            self.notify(format!("Planted a {name} cutting for {price} TP"));
        } else {
            self.notify(format!("Planted a {name} cutting (free build)"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::care::Waste;
    use crate::sim::config::SimulationConfig;
    use crate::sim::entities::{Activity, ColorVariant, CreatureRef, LifeStage};
    use crate::sim::inspect::Status;
    use crate::sim::predation::HUNT_HUNGER;

    fn bare_world(width: u16, height: u16, seed: u64) -> World {
        let mut world = World::with_seed(width, height, seed);
        world.fish.clear();
        world.invertebrates.clear();
        world.plants.clear();
        world.algae.clear();
        world
    }

    #[test]
    fn plants_grow_faster_with_waste_and_spread_runners() {
        let mut clean = bare_world(80, 24, 10);
        let mut fertile = bare_world(80, 24, 10);
        clean.plant_at("vallisneria", 40, Some(3.0));
        fertile.plant_at("vallisneria", 40, Some(3.0));

        // Add settled waste and lowered water quality to the fertile tank.
        let bottom = f32::from(fertile.water_rows() - 1);
        fertile.water_quality = 55.0;
        for i in 0..12 {
            fertile.waste.push(Waste {
                x: 35.0 + i as f32,
                y: bottom,
                settled_secs: Some(10.0),
            });
        }

        // Advance ~30 simulated hours so the plant matures and spreads runners.
        let cfg = SimulationConfig {
            simulation_speed: 100.0,
            ..Default::default()
        };
        clean.config = cfg.clone();
        fertile.config = cfg;
        for _ in 0..10_000 {
            clean.step();
            fertile.step();
        }

        assert!(
            fertile.plants[0].growth > clean.plants[0].growth,
            "fertile tank should grow faster: fertile={} vs clean={}",
            fertile.plants[0].growth,
            clean.plants[0].growth
        );
        assert!(
            fertile.plants.len() > 1,
            "mature plants should spread runners over time (count={})",
            fertile.plants.len()
        );
    }

    #[test]
    fn plants_absorb_waste_and_slow_water_quality_decay() {
        let mut bare = bare_world(80, 24, 11);
        let mut planted = bare_world(80, 24, 11);
        for x in (4..76).step_by(6) {
            planted.plant_at("anacharis", x, Some(12.0));
        }

        let bottom = f32::from(bare.water_rows() - 1);
        for i in 0..15 {
            let w = Waste {
                x: 5.0 + i as f32 * 4.0,
                y: bottom,
                settled_secs: Some(0.0),
            };
            bare.waste.push(w.clone());
            planted.waste.push(w);
        }

        for _ in 0..3_000 {
            bare.step();
            planted.step();
        }

        assert!(
            planted.water_quality > bare.water_quality + 1.0,
            "planted tank ({:.2}) should decay slower than bare tank ({:.2})",
            planted.water_quality,
            bare.water_quality
        );
    }

    #[test]
    fn dense_plant_cluster_grants_hidden_status_and_shields_fry_and_shrimplets() {
        let mut world = bare_world(80, 24, 12);
        let bottom = f32::from(world.water_rows() - 1);

        // A tiny lone seedling does not count as dense cover.
        world.plant_at("vallisneria", 10, Some(2.0));
        assert!(!world.in_cover(10.0, bottom));

        // A cluster of rooted plants (and a bushy rosette) provides dense cover.
        world.plant_at("vallisneria", 40, Some(6.0));
        world.plant_at("amazon_sword", 42, Some(2.0));
        assert!(world.in_cover(41.0, bottom - 1.0));

        // Place a fry and a baby shrimp inside the dense cluster, and a hungry
        // angelfish right next to them.
        let fry_id = world
            .spawn_fish("neon_tetra", LifeStage::Fry, ColorVariant::Standard)
            .unwrap();
        let shrimplet_id = world
            .spawn_invertebrate_at("cherry_shrimp", LifeStage::Fry, 42.0, bottom)
            .unwrap();
        let hunter_id = world
            .spawn_fish("angelfish", LifeStage::Adult, ColorVariant::Standard)
            .unwrap();

        {
            let fry = world.fish.iter_mut().find(|f| f.id == fry_id).unwrap();
            fry.x = 40.0;
            fry.y = bottom - 1.0;
            let hunter = world.fish.iter_mut().find(|f| f.id == hunter_id).unwrap();
            hunter.x = 37.0;
            hunter.y = bottom - 1.0;
            hunter.hunger = HUNT_HUNGER + 20.0;
        }

        assert_eq!(
            world.inspect(CreatureRef::Fish(fry_id)).unwrap().status,
            Status::Hiding
        );
        assert_eq!(
            world
                .inspect(CreatureRef::Invertebrate(shrimplet_id))
                .unwrap()
                .status,
            Status::Hiding
        );

        world.update_predation(0.1);
        let hunter = world.fish.iter().find(|f| f.id == hunter_id).unwrap();
        assert_eq!(
            hunter.activity,
            Activity::Idle,
            "hungry adult must not hunt fry or shrimplets hidden in a dense plant cluster"
        );
    }

    #[test]
    fn overgrowth_dims_light_obstructs_lanes_and_trimming_restores_and_awards_tp() {
        let mut world = bare_world(40, 22, 13);
        let water_rows = world.water_rows(); // 20
        assert_eq!(world.tank_light(), 1.0);
        assert!(!world.is_overgrown());
        assert!(world.overgrowth_obstacles().is_empty());

        // Plant several stems past 75% of tank height (15 rows).
        for x in [8, 16, 24, 32] {
            world.plant_at("vallisneria", x, Some(f32::from(water_rows - 1)));
        }
        assert!(world.is_overgrown());
        assert_eq!(world.overgrown_plant_count(), 4);
        assert!(world.tank_light() < 0.85, "light={}", world.tank_light());
        assert!(!world.overgrowth_obstacles().is_empty());

        let tp_before = world.tank_points;
        let res = world.trim_plants();
        assert_eq!(res.trimmed, 4);
        assert!(res.points_awarded > 0);
        assert!(world.tank_points > tp_before);
        assert!(!world.is_overgrown());
        assert_eq!(world.tank_light(), 1.0);
        assert!(world.overgrowth_obstacles().is_empty());

        // Trimming again when healthy awards nothing.
        let again = world.trim_plants();
        assert_eq!(again, TrimResult::default());
    }

    #[test]
    fn floor_crowding_triggers_overgrowth_and_thinning() {
        let mut world = bare_world(20, 20, 14);
        // Pack 14 rooted plants onto a 20-column floor (70% > 45%).
        for x in 0..14 {
            world.plant_at("vallisneria", x, Some(4.0));
        }
        assert!(world.floor_coverage() > OVERGROWTH_FLOOR_FRACTION);
        assert!(world.is_overgrown());
        assert!(world.tank_light() < 1.0);

        let res = world.trim_plants();
        assert!(res.thinned > 0);
        assert!(res.points_awarded > 0);
        assert!(world.floor_coverage() <= OVERGROWTH_FLOOR_FRACTION);
        assert!(!world.is_overgrown());
        assert_eq!(world.tank_light(), 1.0);
    }

    #[test]
    fn shop_includes_plant_cuttings_and_buying_plants_them() {
        let mut world = World::with_seed(80, 24, 15);
        let reg = ContentRegistry::builtin();
        let items = world.shop_items();
        for def in reg.plants.iter() {
            assert!(
                items.iter().any(|i| i.species_id == def.id),
                "missing plant cutting {} in shop",
                def.id
            );
        }

        let before = world.plant_count("amazon_sword");
        let price = plant_price(reg.plants.get("amazon_sword").unwrap());
        world.tank_points = f64::from(price) + 5.0;
        assert!(world.buy("amazon_sword").is_ok());
        assert_eq!(world.plant_count("amazon_sword"), before + 1);
        assert!((world.tank_points - 5.0).abs() < 0.01);
    }

    #[test]
    fn java_moss_shelters_fry_and_hornwort_rapidly_absorbs_nitrates_and_trims() {
        let mut world = bare_world(40, 22, 21);
        let bottom = f32::from(world.water_rows() - 1);

        // Single Java Moss foreground carpet provides cover for fry/shrimplets.
        world.plant_at("java_moss", 15, Some(1.0)).unwrap();
        assert!(
            world.in_plant_cover(15.0, bottom),
            "java moss carpet should shelter fry and baby shrimp"
        );

        // Hornwort floating stem cluster rapidly absorbs excess nitrates and ammonia.
        let mut bare = bare_world(40, 22, 22);
        let mut floating = bare_world(40, 22, 22);
        bare.nitrate = 40.0;
        bare.ammonia = 1.5;
        floating.nitrate = 40.0;
        floating.ammonia = 1.5;
        for x in [6, 14, 22, 30] {
            floating.plant_at("hornwort", x, Some(2.0)).unwrap();
        }
        assert!(floating.surface_coverage() > OVERGROWTH_SURFACE_FRACTION);
        assert!(floating.is_overgrown());

        for _ in 0..360 {
            bare.step_flora(10.0);
            floating.step_flora(10.0);
        }
        assert!(
            floating.nitrate < bare.nitrate - 5.0,
            "hornwort should rapidly absorb nitrates: floating={} vs bare={}",
            floating.nitrate,
            bare.nitrate
        );
        assert!(
            floating.ammonia < bare.ammonia - 0.5,
            "hornwort should rapidly absorb ammonia: floating={} vs bare={}",
            floating.ammonia,
            bare.ammonia
        );

        // Trimming thins overcrowded floating Hornwort and awards TP.
        let res = floating.trim_plants();
        assert!(res.thinned > 0);
        assert!(res.points_awarded > 0);
        assert!(floating.surface_coverage() <= OVERGROWTH_SURFACE_FRACTION);
    }

    #[test]
    fn mats_creep_outward_beside_their_parent() {
        let mut world = bare_world(40, 22, 31);
        let parent = world.plant_at("java_moss", 20, Some(0.0)).unwrap();
        for _ in 0..5 {
            world.sprout_offshoot(parent);
        }
        // Only the two columns flanking the parent are ever used.
        let mut xs: Vec<u16> = world.plants.iter().map(|p| p.x).collect();
        xs.sort_unstable();
        assert_eq!(xs, [17, 20, 23]);
    }

    #[test]
    fn runners_and_drift_stay_in_reach_bounds_and_clear_of_neighbours() {
        for (species, reach) in [("vallisneria", 4), ("hornwort", 8)] {
            let mut world = bare_world(40, 22, 32);
            let parent = world.plant_at(species, 1, Some(2.0)).unwrap();
            for _ in 0..50 {
                world.sprout_offshoot(parent);
            }
            assert!(world.plants.len() > 1, "{species} should spread");
            let def = world.registry.plants.get(species).unwrap();
            let mut spans: Vec<(u16, u16)> = Vec::new();
            // Offshoots (not the hand-placed parent) fit wholly in the tank.
            for plant in &world.plants[1..] {
                assert!(plant.x.abs_diff(1) <= reach, "{species} at {}", plant.x);
                let (l, r, _, _) = plant.footprint(def, world.water_rows()).unwrap();
                assert!(r < 40);
                assert!(spans.iter().all(|&(a, b)| r < a || l > b));
                spans.push((l, r));
            }
        }
    }

    #[test]
    fn max_count_caps_a_species() {
        let mut world = bare_world(200, 22, 33);
        world.plant_at("java_moss", 100, Some(0.0));
        for _ in 0..40 {
            for id in world.plants.iter().map(|p| p.id).collect::<Vec<_>>() {
                world.sprout_offshoot(id);
            }
        }
        assert_eq!(world.plant_count("java_moss"), 8);
    }

    #[test]
    fn stem_plants_only_grow_upward() {
        let mut world = bare_world(40, 22, 34);
        world.plant_at("anacharis", 20, Some(12.0));
        for _ in 0..100 {
            world.step_flora(3600.0);
        }
        assert_eq!(world.plants.len(), 1);
        assert!(world.plants[0].growth > 12.0);
    }
}
