//! Hardscape & decorations driven by [`DecorationDef`] in [`ContentRegistry`].
//!
//! Decorations anchor to the substrate (or their configured vertical zone),
//! render as background or foreground ASCII art, and interact with the tank:
//!
//! - **River Rocks & Flat Slate Stones:** Provide resting perches (`perch`) for
//!   bottom-dwellers like Corydoras; flat slate stones also act as valid
//!   egg-laying surfaces (`egg_surface`) for substrate/leaf-spawning fish like
//!   Angelfish.
//! - **Driftwood Branches:** Multi-tile angled branches extending into midwater
//!   that offer cover and slowly leach gentle tannins (`ph_per_hour < 0`),
//!   softly lowering tank pH.
//! - **Rock Caves / Hollows:** Substrate shelter structures (`shelter_capacity`,
//!   `stress_reduction`) that calm shy fish and hide vulnerable fry.

use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::content::{DecorationDef, Zone};
use crate::sim::World;
use crate::sim::care::Bubble;
use crate::sim::events::SoundEvent;

/// A decoration bubbling at least this often sends up a steady stream.
pub const PLUME_BUBBLES_PER_MINUTE: f32 = 30.0;

/// Neutral target pH for unbuffered tap water.
pub const PH_NEUTRAL: f32 = 7.0;
/// Lower/upper physical clamp for tank pH.
pub const PH_MIN: f32 = 5.5;
pub const PH_MAX: f32 = 8.5;
/// Natural buffering rate pulling pH gently back toward [`PH_NEUTRAL`] per hour.
/// With driftwood leaching `-0.05/h`, one branch settles around pH ~6.5.
const PH_BUFFER_RATE_PER_HOUR: f32 = 0.10;

/// Radius (in cells) around a shelter decoration where shy fish receive its
/// stress reduction benefit.
const SHELTER_STRESS_RADIUS: f32 = 5.0;

/// A placed hardscape or decoration piece in the tank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedDecoration {
    pub id: u64,
    pub decor_id: String,
    /// Column the decoration's anchor sits on.
    pub home_x: u16,
    /// Clamped column for the current tank width.
    pub x: u16,
    /// Animation tick offset.
    pub anim_offset: u64,
    /// Countdown (in real seconds) until the next bubble for bubblers.
    #[serde(default)]
    pub bubble_timer: f32,
}

impl PlacedDecoration {
    /// Whether this decoration fits inside the current tank width without being
    /// pushed onto the right wall by a shrink.
    pub fn is_visible(&self, width: u16, water_rows: u16) -> bool {
        width > 0 && water_rows > 0 && self.home_x < width && self.x == self.home_x
    }
}

/// Shop price of a decoration in Tank Points.
pub fn decor_price(def: &DecorationDef) -> u32 {
    let base = 15.0;
    let size_bonus = ((def.sprite.width() * def.sprite.height()) as f32).sqrt() * 2.5;
    let shelter_bonus = f32::from(def.stats.shelter_capacity) * 6.0;
    let utility_bonus = def.stats.stress_reduction * 20.0
        + def.stats.water_quality_per_hour.max(0.0) * 20.0
        + (def.stats.bubbles_per_minute > 0.0) as u8 as f32 * 8.0
        + (def.stats.ph_per_hour < 0.0) as u8 as f32 * 8.0
        + def.points.iter().any(|p| p.name == "egg_surface") as u8 as f32 * 8.0;
    ((base + size_bonus + shelter_bonus + utility_bonus).round() as u32).clamp(10, 250)
}

/// Top-left `(origin_x, origin_y)` of a placed decoration's sprite in water
/// coordinates. `lift` is how many rows of substrate are piled under the
/// anchor column; decorations on the bottom stand on top of it.
pub fn decoration_origin(
    placed: &PlacedDecoration,
    def: &DecorationDef,
    water_rows: u16,
    lift: u16,
) -> (i32, i32) {
    let sprite = &def.sprite;
    let w = sprite.width().max(1) as i32;
    let h = sprite.height().max(1) as i32;
    let ax = i32::from(sprite.anchor.x).min(w - 1);
    let ay = i32::from(sprite.anchor.y).min(h - 1);

    let origin_x = i32::from(placed.x) - ax;
    let anchor_y = match def.placement.zone {
        Zone::Surface => 0,
        Zone::Upper => (i32::from(water_rows) / 4).min(i32::from(water_rows).saturating_sub(1)),
        Zone::Middle => (i32::from(water_rows) / 2).min(i32::from(water_rows).saturating_sub(1)),
        Zone::Lower => {
            ((i32::from(water_rows) * 3) / 4).min(i32::from(water_rows).saturating_sub(1))
        }
        Zone::Bottom => i32::from(water_rows).saturating_sub(1) - i32::from(lift),
    };
    let origin_y = anchor_y - ay;
    (origin_x, origin_y)
}

impl World {
    /// Decorations whose anchor column fits inside the current tank width.
    pub fn visible_decorations(&self) -> impl Iterator<Item = &PlacedDecoration> {
        let width = self.width;
        let water_rows = self.water_rows();
        self.decorations
            .iter()
            .filter(move |d| d.is_visible(width, water_rows))
    }

    /// How many instances of `decor_id` are currently placed in the tank.
    pub fn decoration_count(&self, decor_id: &str) -> usize {
        self.decorations
            .iter()
            .filter(|d| d.decor_id == decor_id)
            .count()
    }

    /// Place a decoration of `decor_id` anchored at column `x`.
    pub fn place_decoration(&mut self, decor_id: &str, x: u16) -> Option<u64> {
        let def = self.registry.decor.get(decor_id)?;
        if def.placement.max_count > 0
            && self.decoration_count(decor_id) >= usize::from(def.placement.max_count)
        {
            return None;
        }
        let id = self.next_decor_id;
        self.next_decor_id = self.next_decor_id.wrapping_add(1);
        let max_x = self.width.saturating_sub(1);
        self.decorations.push(PlacedDecoration {
            id,
            decor_id: decor_id.to_string(),
            home_x: x,
            x: if self.width == 0 { 0 } else { x.min(max_x) },
            anim_offset: self.rng.random_range(0..64u64),
            bubble_timer: self.rng.random_range(0.1..=1.0),
        });
        Some(id)
    }

    /// Seed tasteful starter hardscape (river rock, driftwood, rock cave) in a
    /// newly created tank so fish immediately have perches, cover, and
    /// natural aquascape structure.
    pub(super) fn seed_starter_hardscape(&mut self) {
        if self.width < 24 || self.water_rows() < 6 {
            return;
        }
        let placements = [
            ("rock", (self.width as f32 * 0.20) as u16),
            ("driftwood", (self.width as f32 * 0.50) as u16),
            ("rock_cave", (self.width as f32 * 0.80) as u16),
        ];
        for (id, x) in placements {
            if self.registry.decor.get(id).is_some() {
                self.place_decoration(id, x);
            }
        }
    }

    pub(super) fn clamp_decorations(&mut self) {
        let max_x = self.width.saturating_sub(1);
        for decor in &mut self.decorations {
            decor.x = if self.width == 0 {
                0
            } else {
                decor.home_x.min(max_x)
            };
        }
    }

    /// Bounding box `(left_x, right_x, top_y, bottom_y)` in tank water cells.
    pub fn decoration_footprint(
        &self,
        placed: &PlacedDecoration,
        def: &DecorationDef,
    ) -> Option<(u16, u16, u16, u16)> {
        let water_rows = self.water_rows();
        if self.width == 0 || water_rows == 0 {
            return None;
        }
        let (ox, oy) = decoration_origin(placed, def, water_rows, self.terrain_height(placed.x));
        let w = def.sprite.width().max(1) as i32;
        let h = def.sprite.height().max(1) as i32;
        let max_x = i32::from(self.width - 1);
        let max_y = i32::from(water_rows - 1);
        let left = ox.clamp(0, max_x) as u16;
        let right = (ox + w - 1).clamp(0, max_x) as u16;
        let top = oy.clamp(0, max_y) as u16;
        let bottom = (oy + h - 1).clamp(0, max_y) as u16;
        Some((left, right, top, bottom))
    }

    /// The mouth `(x, y)` of every visible aerator stream; bubbles rise
    /// from there to the surface.
    pub fn bubble_plumes(&self) -> Vec<(f32, f32)> {
        self.visible_decorations()
            .filter_map(|placed| {
                let def = self.registry.decor.get(&placed.decor_id)?;
                if def.stats.bubbles_per_minute < PLUME_BUBBLES_PER_MINUTE {
                    return None;
                }
                self.decoration_point(placed, def, "bubbles")
            })
            .collect()
    }

    /// World coordinates of a named anchor point (e.g. `"shelter"`, `"perch"`,
    /// `"egg_surface"`, `"bubbles"`) on a placed decoration.
    pub fn decoration_point(
        &self,
        placed: &PlacedDecoration,
        def: &DecorationDef,
        point_name: &str,
    ) -> Option<(f32, f32)> {
        let water_rows = self.water_rows();
        if self.width == 0 || water_rows == 0 {
            return None;
        }
        let pt = def.points.iter().find(|p| p.name == point_name)?;
        let (ox, oy) = decoration_origin(placed, def, water_rows, self.terrain_height(placed.x));
        let px = (ox + i32::from(pt.x)).clamp(0, i32::from(self.width - 1)) as f32;
        let py = (oy + i32::from(pt.y)).clamp(0, i32::from(water_rows - 1)) as f32;
        Some((px, py))
    }

    /// Whether `(x, y)` lies inside a shelter-providing hardscape decoration
    /// (such as a Rock Cave or Driftwood Branch).
    pub fn in_decoration_cover(&self, x: f32, y: f32) -> bool {
        self.visible_decorations().any(|placed| {
            let Some(def) = self.registry.decor.get(&placed.decor_id) else {
                return false;
            };
            let provides_shelter =
                def.stats.shelter_capacity > 0 || def.points.iter().any(|p| p.name == "shelter");
            if !provides_shelter {
                return false;
            }
            let Some((left, right, top, bottom)) = self.decoration_footprint(placed, def) else {
                return false;
            };
            x >= f32::from(left) - 0.5
                && x <= f32::from(right) + 0.5
                && y >= f32::from(top) - 0.5
                && y <= f32::from(bottom) + 0.5
        })
    }

    /// Closest point inside a shelter decoration to `(x, y)`, if any exists.
    pub fn nearest_decoration_cover(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        self.visible_decorations()
            .filter_map(|placed| {
                let def = self.registry.decor.get(&placed.decor_id)?;
                let provides_shelter = def.stats.shelter_capacity > 0
                    || def.points.iter().any(|p| p.name == "shelter");
                if !provides_shelter {
                    return None;
                }
                if let Some(pt) = self.decoration_point(placed, def, "shelter") {
                    return Some(pt);
                }
                let (left, right, top, bottom) = self.decoration_footprint(placed, def)?;
                Some((
                    x.clamp(f32::from(left), f32::from(right)),
                    y.clamp(f32::from(top), f32::from(bottom)),
                ))
            })
            .min_by(|a, b| {
                (a.0 - x)
                    .hypot(a.1 - y)
                    .total_cmp(&(b.0 - x).hypot(b.1 - y))
            })
    }

    /// Best stress-reduction fraction (`0.0..=1.0`) available to a shy fish at
    /// `(x, y)` from nearby shelter caves/hollows.
    pub fn shelter_stress_reduction_at(&self, x: f32, y: f32) -> f32 {
        let mut best = 0.0f32;
        for placed in self.visible_decorations() {
            let Some(def) = self.registry.decor.get(&placed.decor_id) else {
                continue;
            };
            if def.stats.stress_reduction <= best {
                continue;
            }
            let near = self
                .decoration_point(placed, def, "shelter")
                .is_some_and(|(sx, sy)| (sx - x).hypot(sy - y) <= SHELTER_STRESS_RADIUS)
                || self
                    .decoration_footprint(placed, def)
                    .is_some_and(|(l, r, t, b)| {
                        let cx = x.clamp(f32::from(l), f32::from(r));
                        let cy = y.clamp(f32::from(t), f32::from(b));
                        (cx - x).hypot(cy - y) <= SHELTER_STRESS_RADIUS
                    });
            if near {
                best = best.max(def.stats.stress_reduction.clamp(0.0, 1.0));
            }
        }
        best
    }

    /// World coordinates of resting perches (`perch` points on river rocks and
    /// flat slate stones) for bottom-dwellers like Corydoras.
    pub fn resting_perches(&self) -> Vec<(f32, f32)> {
        self.visible_decorations()
            .filter_map(|placed| {
                let def = self.registry.decor.get(&placed.decor_id)?;
                self.decoration_point(placed, def, "perch")
            })
            .collect()
    }

    /// World coordinates of valid egg-laying surfaces (Flat Slate Stones and
    /// mature broad-leaf plants like Amazon Sword) for substrate/leaf-spawners
    /// like Angelfish.
    pub fn egg_laying_surfaces(&self) -> Vec<(f32, f32)> {
        let mut surfaces: Vec<(f32, f32)> = self
            .visible_decorations()
            .filter_map(|placed| {
                let def = self.registry.decor.get(&placed.decor_id)?;
                self.decoration_point(placed, def, "egg_surface")
            })
            .collect();

        for plant in self.visible_plants() {
            let Some(def) = self.registry.plants.get(&plant.species_id) else {
                continue;
            };
            if !def.effects.egg_surface {
                continue;
            }
            if let Some((left, right, top, bottom)) = plant.footprint(def, self.plant_rows(plant)) {
                let cx = f32::from(left + right) * 0.5;
                let cy = f32::from(top + bottom) * 0.5;
                surfaces.push((cx, cy));
            }
        }
        surfaces
    }

    /// Whether the tank currently has at least one valid egg-laying surface.
    #[cfg(test)]
    pub fn has_egg_laying_surface(&self) -> bool {
        !self.egg_laying_surfaces().is_empty()
    }

    /// Advance decoration effects: driftwood tannin leaching (pH), water
    /// quality modifiers (e.g. air stone oxygenation), and bubbler particles.
    pub(super) fn step_decorations(&mut self, sim_dt: f32, real_dt: f32) {
        if self.width == 0 || self.water_rows() == 0 {
            return;
        }
        let hours = sim_dt.max(0.0) / 3600.0;
        let mut ph_delta_per_hour = 0.0f32;
        let mut wq_delta_per_hour = 0.0f32;

        let width = self.width;
        let water_rows = self.water_rows();
        let mut new_bubbles: Vec<(f32, f32)> = Vec::new();
        let profile = self.terrain_profile();

        for placed in &mut self.decorations {
            if !placed.is_visible(width, water_rows) {
                continue;
            }
            let Some(def) = self.registry.decor.get(&placed.decor_id) else {
                continue;
            };
            ph_delta_per_hour += def.stats.ph_per_hour;
            wq_delta_per_hour += def.stats.water_quality_per_hour;

            if def.stats.bubbles_per_minute > 0.0 && real_dt > 0.0 {
                placed.bubble_timer -= real_dt;
                if placed.bubble_timer <= 0.0 {
                    let interval = (60.0 / def.stats.bubbles_per_minute).max(0.15);
                    placed.bubble_timer = interval * self.rng.random_range(0.7..=1.3);
                    if let Some(pt) = def.points.iter().find(|p| p.name == "bubbles") {
                        let lift = profile.get(usize::from(placed.x)).copied().unwrap_or(0);
                        let (ox, oy) = decoration_origin(placed, def, water_rows, lift);
                        let bx = (ox + i32::from(pt.x)).clamp(0, i32::from(width - 1)) as f32;
                        let by = (oy + i32::from(pt.y)).clamp(0, i32::from(water_rows - 1)) as f32;
                        new_bubbles.push((bx, by));
                    }
                }
            }
        }

        if hours > 0.0 {
            self.drift_ph(ph_delta_per_hour, hours);

            if wq_delta_per_hour != 0.0 {
                self.water_quality =
                    (self.water_quality + wq_delta_per_hour * hours).clamp(0.0, 100.0);
            }
        }

        for &(_, by) in &new_bubbles {
            let depth = by / f32::from(water_rows.max(1));
            self.emit_sound(SoundEvent::AeratorBubble { depth });
        }
        for (bx, by) in new_bubbles {
            if self.bubbles.len() < 40 {
                let glyph = if self.rng.random_bool(0.6) { 'o' } else { '°' };
                let phase = self.rng.random_range(0.0..std::f32::consts::TAU);
                self.bubbles.push(Bubble::new(bx, by, glyph, phase));
            }
        }
    }

    /// Natural buffering pulls pH gently toward 7.0; driftwood tannins
    /// (`tannin_per_hour`, summed over the hardscape) shift the equilibrium
    /// softly acidic (~6.4-6.6 per branch). Solved exactly rather than
    /// stepped, so an hours-long catch-up step settles instead of overshooting.
    pub(super) fn drift_ph(&mut self, tannin_per_hour: f32, hours: f32) {
        if !hours.is_finite() || hours <= 0.0 || !tannin_per_hour.is_finite() {
            return;
        }
        let equilibrium = PH_NEUTRAL + tannin_per_hour / PH_BUFFER_RATE_PER_HOUR;
        let ph = equilibrium + (self.ph - equilibrium) * (-PH_BUFFER_RATE_PER_HOUR * hours).exp();
        if ph.is_finite() {
            self.ph = ph.clamp(PH_MIN, PH_MAX);
        }
    }

    /// Buy a hardscape/decoration item (free when `charge` is off) and place
    /// it in an open column on the tank floor.
    pub fn acquire_decoration(&mut self, decor_id: &str, charge: bool) -> Result<(), String> {
        let (price, name, max_count, sprite_w) = match self.registry.decor.get(decor_id) {
            Some(def) => (
                decor_price(def),
                def.name.clone(),
                def.placement.max_count,
                def.sprite.width().max(1) as u16,
            ),
            None => return Err(format!("unknown decoration `{decor_id}`")),
        };
        if charge && self.tank_points + f64::EPSILON < f64::from(price) {
            let msg = format!("need {price} TP for {name}");
            self.notify(msg.clone());
            return Err(msg);
        }
        if max_count > 0 && self.decoration_count(decor_id) >= usize::from(max_count) {
            let msg = format!("already at limit for {name}");
            self.notify(msg.clone());
            return Err(msg);
        }
        if self.width == 0 || self.water_rows() == 0 {
            let msg = "no room in the tank for hardscape".to_string();
            self.notify(msg.clone());
            return Err(msg);
        }

        let margin = (sprite_w / 2).min(self.width.saturating_sub(1));
        let lo = margin;
        let hi = self.width.saturating_sub(1).saturating_sub(margin).max(lo);
        // Prefer columns farthest from existing decorations so hardscape spreads out.
        let mut best_x = lo;
        let mut best_dist = -1i32;
        for col in lo..=hi {
            let nearest = self
                .visible_decorations()
                .map(|d| i32::from(d.x.abs_diff(col)))
                .min()
                .unwrap_or(i32::from(self.width));
            if nearest > best_dist {
                best_dist = nearest;
                best_x = col;
            }
        }

        if self.place_decoration(decor_id, best_x).is_none() {
            let msg = format!("couldn't place {name}");
            self.notify(msg.clone());
            return Err(msg);
        }
        if charge {
            self.tank_points -= f64::from(price);
            self.notify(format!("Placed {name} for {price} TP"));
        } else {
            self.notify(format!("Placed {name} (free build)"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ContentRegistry;
    use crate::sim::config::SimulationConfig;
    use crate::sim::entities::{ColorVariant, LifeStage};

    #[test]
    fn driftwood_leaches_gentle_tannins_and_lowers_ph() {
        let mut world = World::with_seed(80, 24, 42);
        world.decorations.clear();
        world.plants.clear();
        world.ph = PH_NEUTRAL;
        world.place_decoration("driftwood", 30).unwrap();

        for _ in 0..36_000 {
            world.step_decorations(1.0, 0.0);
        }
        assert!(
            world.ph < 6.8 && world.ph >= 6.2,
            "expected driftwood to gently lower pH, got {}",
            world.ph
        );
        let lowered = world.ph;
        world.water_change();
        assert!(
            world.ph > lowered,
            "water change should nudge pH toward 7.0"
        );
    }

    #[test]
    fn rock_cave_hides_fry_and_reduces_shy_fish_stress() {
        let cfg = SimulationConfig {
            hunger_decay: 0.0,
            sickness_chance: 0.0,
            simulation_speed: 20.0,
            ..Default::default()
        };
        let mut sheltered =
            World::with_config_and_registry(80, 24, 5, cfg.clone(), ContentRegistry::builtin());
        let mut exposed =
            World::with_config_and_registry(80, 24, 5, cfg, ContentRegistry::builtin());
        for w in [&mut sheltered, &mut exposed] {
            w.fish.clear();
            w.invertebrates.clear();
            w.plants.clear();
            w.decorations.clear();
            w.water_quality = 25.0; // stresses angelfish (min_water_quality = 50)
        }
        sheltered.place_decoration("rock_cave", 40).unwrap();
        let bottom = f32::from(sheltered.water_rows() - 1);
        assert!(
            sheltered.in_cover(40.0, bottom),
            "rock cave should hide fry on substrate"
        );
        assert!(!exposed.in_cover(40.0, bottom));

        for w in [&mut sheltered, &mut exposed] {
            w.spawn_fish("angelfish", LifeStage::Adult, ColorVariant::Standard);
            w.fish[0].x = 40.0;
            w.fish[0].y = bottom - 1.0;
        }
        for _ in 0..300 {
            sheltered.water_quality = 25.0;
            exposed.water_quality = 25.0;
            sheltered.fish[0].x = 40.0;
            sheltered.fish[0].y = bottom - 1.0;
            sheltered.step();
            exposed.step();
        }
        assert!(
            sheltered.fish[0].health > exposed.fish[0].health,
            "shy fish near rock cave should lose less health: sheltered={} vs exposed={}",
            sheltered.fish[0].health,
            exposed.fish[0].health
        );
    }

    #[test]
    fn flat_slate_and_amazon_sword_provide_egg_surfaces_for_angelfish() {
        let mut world = World::with_seed(80, 24, 9);
        world.decorations.clear();
        world.plants.clear();
        assert!(!world.has_egg_laying_surface());

        world.place_decoration("flat_slate", 25).unwrap();
        assert!(world.has_egg_laying_surface());
        assert!(!world.resting_perches().is_empty());

        world.decorations.clear();
        assert!(!world.has_egg_laying_surface());
        world.plant_at("amazon_sword", 35, Some(2.0)).unwrap();
        assert!(world.has_egg_laying_surface());
    }

    #[test]
    fn shop_includes_hardscape_and_buying_places_it() {
        let mut world = World::with_seed(80, 24, 11);
        let items = world.shop_items();
        for required in ["rock", "flat_slate", "driftwood", "rock_cave"] {
            assert!(
                items.iter().any(|i| i.species_id == required),
                "shop missing hardscape {required}"
            );
        }
        world.tank_points = 500.0;
        let before = world.decoration_count("flat_slate");
        assert!(world.buy("flat_slate").is_ok());
        assert_eq!(world.decoration_count("flat_slate"), before + 1);
    }
    #[test]
    fn rock_and_wood_variants_are_all_on_offer() {
        let world = World::with_seed(100, 30, 8);
        assert!(world.registry.issues().is_empty(), "built-ins load cleanly");
        let items = world.shop_items();
        for id in [
            "boulder",
            "pebbles",
            "rock_spire",
            "branch_twig",
            "driftwood_left",
            "root_tangle",
            "fallen_log",
        ] {
            assert!(items.iter().any(|i| i.species_id == id), "{id} missing");
            let def = world.registry.decor.get(id).unwrap();
            assert!(def.sprite.width() > 1 && def.sprite.height() > 1);
        }
        // The mirrored branch really is a mirror: same size, other lean.
        let a = world.registry.decor.get("driftwood").unwrap();
        let b = world.registry.decor.get("driftwood_left").unwrap();
        assert_eq!(
            (a.sprite.width(), a.sprite.height()),
            (b.sprite.width(), b.sprite.height())
        );
        assert_ne!(a.sprite.frames, b.sprite.frames);
    }
}
