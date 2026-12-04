//! Core simulation state.
//!
//! The [`World`] advances on a fixed timestep (see [`DEFAULT_TICK_RATE`]) that is
//! independent of the render loop. It knows nothing about the terminal: the UI
//! tells it the size of the tank interior via [`World::resize`], and every entity
//! position is clamped to that size so a shrinking terminal can never put an
//! entity out of bounds.

use std::time::Duration;

use rand::rngs::SmallRng;
use rand::{RngExt, SeedableRng};

/// Simulation ticks per second.
pub const DEFAULT_TICK_RATE: u32 = 10;

/// Rows of substrate at the bottom of the tank (fewer if the tank is tiny).
const SUBSTRATE_ROWS: u16 = 2;

/// Comfortable temperature band for a tropical tank, in °C.
const TEMP_TARGET: f32 = 25.0;
const TEMP_MIN: f32 = 22.0;
const TEMP_MAX: f32 = 28.0;

/// Water quality lost per tick with no maintenance (100% → 0% in ~2.8 hours).
const QUALITY_DECAY_PER_TICK: f32 = 0.001;

/// Roughly one seaweed plant per this many columns.
const SEAWEED_SPACING: u16 = 7;

/// A single seaweed plant rooted in the substrate.
#[derive(Debug, Clone, PartialEq)]
pub struct Seaweed {
    /// Column the plant was planted in.
    pub home_x: u16,
    /// Column of the root after clamping to the current tank width.
    pub x: u16,
    /// Number of segments the plant would like to have.
    pub max_height: u16,
    /// Number of segments that currently fit in the tank.
    pub height: u16,
    /// Offset into the sway cycle so plants don't move in lockstep.
    pub phase: f32,
}

impl Seaweed {
    /// The glyph for a segment (0 = bottom) at the given tick.
    ///
    /// Adjacent segments are offset in phase, so the `(`/`)` pattern ripples
    /// upward along the plant over time.
    pub fn segment_glyph(&self, segment: u16, tick: u64) -> char {
        let t = tick as f32 * 0.25 + self.phase + segment as f32 * 0.7;
        if t.sin() >= 0.0 { ')' } else { '(' }
    }
}

/// The whole tank.
#[derive(Debug)]
pub struct World {
    pub tick: u64,
    pub tick_rate: u32,
    /// Tank interior width in cells.
    pub width: u16,
    /// Tank interior height in cells.
    pub height: u16,
    /// Water temperature in °C.
    pub temperature: f32,
    /// Water quality, 0.0..=100.0.
    pub water_quality: f32,
    pub seaweed: Vec<Seaweed>,
    /// Column up to which seaweed has been planted.
    planted_to: u16,
    /// Seed for the static substrate pattern.
    substrate_seed: u64,
    rng: SmallRng,
}

impl World {
    pub fn new(width: u16, height: u16) -> Self {
        Self::with_seed(width, height, rand::random())
    }

    pub fn with_seed(width: u16, height: u16, seed: u64) -> Self {
        let mut world = Self {
            tick: 0,
            tick_rate: DEFAULT_TICK_RATE,
            width: 0,
            height: 0,
            temperature: TEMP_TARGET,
            water_quality: 100.0,
            seaweed: Vec::new(),
            planted_to: 0,
            substrate_seed: seed,
            rng: SmallRng::seed_from_u64(seed),
        };
        world.resize(width, height);
        world
    }

    /// Wall-clock duration of one simulation tick.
    pub fn tick_duration(&self) -> Duration {
        Duration::from_secs_f64(1.0 / self.tick_rate.max(1) as f64)
    }

    /// Advance the simulation by exactly one tick.
    pub fn step(&mut self) {
        self.tick = self.tick.wrapping_add(1);

        // Temperature: small random walk with a gentle pull back toward target.
        let noise = self.rng.random_range(-0.02..=0.02);
        let pull = (TEMP_TARGET - self.temperature) * 0.01;
        self.temperature = (self.temperature + noise + pull).clamp(TEMP_MIN, TEMP_MAX);

        self.water_quality = (self.water_quality - QUALITY_DECAY_PER_TICK).clamp(0.0, 100.0);
    }

    /// Update the tank interior size and clamp every entity into it.
    ///
    /// Safe to call with any size, including zero.
    pub fn resize(&mut self, width: u16, height: u16) {
        self.width = width;
        self.height = height;
        self.plant_seaweed();
        self.clamp_entities();
    }

    /// Rows of substrate that fit in the current tank.
    pub fn substrate_rows(&self) -> u16 {
        // Always leave at least one row of water when there is room for it.
        SUBSTRATE_ROWS.min(self.height.saturating_sub(1))
    }

    /// Rows available above the substrate.
    pub fn water_rows(&self) -> u16 {
        self.height - self.substrate_rows()
    }

    /// The static glyph for a substrate cell. `row` 0 is the top substrate row.
    ///
    /// Derived from position and seed rather than stored, so the floor never
    /// needs regenerating on resize and stays identical for a given column.
    pub fn substrate_glyph(&self, x: u16, row: u16) -> char {
        const TOP: &[char] = &['.', ',', '.', '_', '\'', '.', 'o', ','];
        const BOTTOM: &[char] = &['.', ':', '.', 'o', '°', ':', '.', '0'];
        let h = hash(self.substrate_seed ^ ((x as u64) << 16) ^ row as u64);
        let set = if row == 0 { TOP } else { BOTTOM };
        set[(h % set.len() as u64) as usize]
    }

    /// Plant seaweed in any columns the tank has never been wide enough for.
    ///
    /// Plants are never removed on shrink (only clamped), so growing the
    /// terminal back restores the same layout.
    fn plant_seaweed(&mut self) {
        if self.planted_to == 0 {
            self.planted_to = self.rng.random_range(1..=SEAWEED_SPACING);
        }
        while self.planted_to < self.width {
            let max_height = self.rng.random_range(3..=8);
            let phase = self.rng.random_range(0.0..std::f32::consts::TAU);
            let x = self.planted_to;
            self.seaweed.push(Seaweed { home_x: x, x, max_height, height: max_height, phase });
            self.planted_to = self
                .planted_to
                .saturating_add(self.rng.random_range(SEAWEED_SPACING / 2..=SEAWEED_SPACING * 3 / 2));
        }
    }

    /// Seaweed whose root column fits in the current tank.
    ///
    /// Plants pushed against the right wall by a shrink are hidden rather than
    /// drawn on top of one another.
    pub fn visible_seaweed(&self) -> impl Iterator<Item = &Seaweed> {
        self.seaweed.iter().filter(|w| w.x == w.home_x && w.height > 0)
    }

    fn clamp_entities(&mut self) {
        let max_x = self.width.saturating_sub(1);
        let water = self.water_rows();
        for weed in &mut self.seaweed {
            weed.x = weed.home_x.min(max_x);
            // Leave the top row of water free so plants never touch the surface.
            weed.height = weed.max_height.min(water.saturating_sub(1));
        }
    }
}

/// SplitMix64 finalizer: a cheap, well-mixed hash for procedural detail.
fn hash(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_in_bounds(world: &World) {
        for w in &world.seaweed {
            assert!(world.width == 0 || w.x < world.width, "x {} >= width {}", w.x, world.width);
            assert!(w.height <= world.water_rows());
        }
        assert!(world.substrate_rows() <= world.height);
    }

    #[test]
    fn resize_clamps_entities_at_any_size() {
        let mut world = World::with_seed(120, 40, 7);
        assert!(!world.seaweed.is_empty());
        for (w, h) in [(0, 0), (1, 1), (3, 2), (0, 30), (30, 0), (200, 60), (5, 5)] {
            world.resize(w, h);
            assert_in_bounds(&world);
        }
    }

    #[test]
    fn seaweed_survives_shrink_and_regrow() {
        let mut world = World::with_seed(80, 30, 3);
        let original = world.seaweed.clone();
        world.resize(10, 4);
        assert!(world.visible_seaweed().all(|w| w.x < 10));
        world.resize(80, 30);
        assert_eq!(original, world.seaweed);
    }

    #[test]
    fn widening_plants_new_seaweed() {
        let mut world = World::with_seed(20, 30, 5);
        let before = world.seaweed.len();
        world.resize(200, 30);
        assert!(world.seaweed.len() > before);
        assert!(world.seaweed.iter().all(|w| w.x < 200));
    }

    #[test]
    fn step_keeps_stats_in_range() {
        let mut world = World::with_seed(40, 20, 1);
        for _ in 0..100_000 {
            world.step();
        }
        assert_eq!(world.tick, 100_000);
        assert!((TEMP_MIN..=TEMP_MAX).contains(&world.temperature));
        assert!((0.0..=100.0).contains(&world.water_quality));
    }

    #[test]
    fn tiny_world_is_safe() {
        let mut world = World::with_seed(0, 0, 9);
        world.step();
        assert_eq!(world.water_rows(), 0);
        assert!(world.seaweed.is_empty());
    }
}
