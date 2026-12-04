//! Procedural sound effects, synthesized in memory: no audio files.
//!
//! Every effect is a short mono buffer built from a few primitives (gliding
//! sine "bloops", filtered noise, soft bell partials) shaped by smooth
//! raised-cosine envelopes, so nothing starts or stops with a click. Each
//! call varies pitch and timing a little so repeated sounds don't grate.

use std::f32::consts::{PI, TAU};

use rand::RngExt;
use rand::rngs::SmallRng;

use crate::sim::events::SoundEvent;

/// Sample rate of every synthesized effect.
pub const SAMPLE_RATE: u32 = 44_100;
const SR: f32 = SAMPLE_RATE as f32;

/// A sound effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sfx {
    /// One aerator bubble popping; `depth` (`0.0..=1.0`) lowers the pitch a
    /// touch for bubbles from deeper in the tank.
    Bubble { depth: f32 },
    /// Food landing in the water.
    FoodPlop,
    /// A partial water change: a gentle splash and whoosh.
    WaterChange,
    /// Scissors through a stem.
    Snip,
    /// The net dipping in and out.
    Net,
    /// A drop of medicine: a soft chime.
    Medicine,
    /// Eggs laid: a warm rising third.
    Breeding,
    /// Fry born: a warm rising fifth.
    Hatch,
    /// The radio dial clicking over.
    DialClick,
}

impl Sfx {
    /// The effect for a simulation sound cue.
    pub fn from_event(event: SoundEvent) -> Self {
        match event {
            SoundEvent::FoodDrop => Self::FoodPlop,
            SoundEvent::WaterChange => Self::WaterChange,
            SoundEvent::Trim => Self::Snip,
            SoundEvent::Net => Self::Net,
            SoundEvent::Medicine => Self::Medicine,
            SoundEvent::Breeding => Self::Breeding,
            SoundEvent::Hatch => Self::Hatch,
            SoundEvent::AeratorBubble { depth } => Self::Bubble { depth },
        }
    }

    /// How loud the effect plays at full effects volume. The buffers are
    /// peak-normalised, so this is the whole mix balance; bubbles sit far
    /// below everything else so the ambience stays in the background.
    pub fn gain(self) -> f32 {
        match self {
            Self::Bubble { .. } => 0.07,
            Self::FoodPlop => 0.32,
            Self::WaterChange => 0.26,
            Self::Snip => 0.22,
            Self::Net => 0.26,
            Self::Medicine => 0.20,
            Self::Breeding | Self::Hatch => 0.22,
            Self::DialClick => 0.18,
        }
    }
}

/// Render `sfx` to mono samples at [`SAMPLE_RATE`], peak-normalised to 1.0
/// and faded at both ends.
pub fn synthesize(sfx: Sfx, rng: &mut SmallRng) -> Vec<f32> {
    let mut out = match sfx {
        Sfx::Bubble { depth } => bubble(depth, rng),
        Sfx::FoodPlop => food_plop(rng),
        Sfx::WaterChange => water_change(rng),
        Sfx::Snip => snip(rng),
        Sfx::Net => net(rng),
        Sfx::Medicine => medicine(rng),
        Sfx::Breeding => two_note_chime(523.25, 659.25, rng),
        Sfx::Hatch => two_note_chime(523.25, 783.99, rng),
        Sfx::DialClick => dial_click(rng),
    };
    finish(&mut out);
    out
}

fn buffer(secs: f32) -> Vec<f32> {
    vec![0.0; (secs * SR) as usize]
}

fn at(secs: f32) -> usize {
    (secs.max(0.0) * SR) as usize
}

/// Smooth 0→1 over `0..=1` (half a cosine), for click-free edges.
fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    0.5 - 0.5 * (PI * x).cos()
}

/// Add a sine "bloop" starting at `start` seconds: its pitch glides
/// exponentially from `f0` to `f1` over `secs`, with a soft `attack` and an
/// exponential `decay` (per second), tapering smoothly to zero at the end.
#[allow(clippy::too_many_arguments)]
fn bloop(
    out: &mut [f32],
    start: f32,
    secs: f32,
    f0: f32,
    f1: f32,
    amp: f32,
    attack: f32,
    decay: f32,
) {
    let first = at(start);
    let n = at(secs);
    let mut phase = 0.0f32;
    for i in 0..n {
        let Some(sample) = out.get_mut(first + i) else {
            break;
        };
        let t = i as f32 / SR;
        let progress = i as f32 / n as f32;
        let freq = f0 * (f1 / f0).powf(progress);
        phase = (phase + TAU * freq / SR) % TAU;
        let env =
            smooth(t / attack.max(1e-4)) * (-decay * t).exp() * smooth((1.0 - progress) * 6.0);
        *sample += amp * env * phase.sin();
    }
}

/// Add a soft bell tone: a fundamental with gentle upper partials and a
/// slightly detuned twin for warmth.
fn bell(out: &mut [f32], start: f32, secs: f32, freq: f32, amp: f32, decay: f32) {
    const PARTIALS: [(f32, f32); 4] = [(1.0, 1.0), (1.003, 0.35), (2.0, 0.28), (3.0, 0.08)];
    let first = at(start);
    let n = at(secs);
    for i in 0..n {
        let Some(sample) = out.get_mut(first + i) else {
            break;
        };
        let t = i as f32 / SR;
        let progress = i as f32 / n as f32;
        let env = smooth(t / 0.006) * (-decay * t).exp() * smooth((1.0 - progress) * 8.0);
        let tone: f32 = PARTIALS
            .iter()
            .map(|&(ratio, level)| level * (TAU * freq * ratio * t).sin())
            .sum();
        *sample += amp * env * tone;
    }
}

/// Add white noise through a one-pole low-pass whose cutoff (Hz) and level
/// follow `shape(progress)`, from `start` for `secs`.
fn noise(
    out: &mut [f32],
    start: f32,
    secs: f32,
    rng: &mut SmallRng,
    shape: impl Fn(f32) -> (f32, f32),
) {
    let first = at(start);
    let n = at(secs);
    let mut low = 0.0f32;
    for i in 0..n {
        let Some(sample) = out.get_mut(first + i) else {
            break;
        };
        let progress = i as f32 / n as f32;
        let (cutoff, level) = shape(progress);
        let a = 1.0 - (-TAU * cutoff / SR).exp();
        let white = rng.random_range(-1.0f32..=1.0);
        low += a * (white - low);
        *sample += level * low;
    }
}

/// Add a bright click: high-passed noise and a fast-ringing ping.
fn click(out: &mut [f32], start: f32, ping_hz: f32, amp: f32, rng: &mut SmallRng) {
    let first = at(start);
    let n = at(0.03);
    let mut low = 0.0f32;
    for i in 0..n {
        let Some(sample) = out.get_mut(first + i) else {
            break;
        };
        let t = i as f32 / SR;
        let white = rng.random_range(-1.0f32..=1.0);
        low += 0.25 * (white - low);
        let high = white - low;
        let burst = smooth(t / 0.0006) * (-900.0 * t).exp();
        let ring = smooth(t / 0.0008) * (-160.0 * t).exp() * (TAU * ping_hz * t).sin();
        *sample += amp * (0.6 * burst * high + 0.5 * ring);
    }
}

fn bubble(depth: f32, rng: &mut SmallRng) -> Vec<f32> {
    let mut out = buffer(0.24);
    let depth = depth.clamp(0.0, 1.0);
    let f0 = rng.random_range(480.0..980.0) * (1.0 - 0.2 * depth);
    let secs = rng.random_range(0.05..0.1);
    let rise = rng.random_range(1.4..2.1);
    bloop(&mut out, 0.0, secs, f0, f0 * rise, 1.0, 0.003, 30.0);
    // Now and then a smaller bubble follows the first.
    if rng.random_bool(0.3) {
        let f = f0 * rng.random_range(1.3..1.8);
        let delay = rng.random_range(0.05..0.11);
        bloop(&mut out, delay, 0.06, f, f * 1.7, 0.45, 0.002, 40.0);
    }
    out
}

fn food_plop(rng: &mut SmallRng) -> Vec<f32> {
    let mut out = buffer(0.42);
    let f0 = rng.random_range(170.0..230.0);
    bloop(&mut out, 0.0, 0.14, f0, f0 * 2.3, 1.0, 0.004, 16.0);
    noise(&mut out, 0.0, 0.07, rng, |p| {
        (2200.0 - 1400.0 * p, 0.25 * (1.0 - p))
    });
    // A few flakes fizzing as they sink.
    for _ in 0..rng.random_range(2..4) {
        let f = rng.random_range(900.0..1500.0);
        let delay = rng.random_range(0.08..0.28);
        bloop(&mut out, delay, 0.05, f, f * 1.6, 0.18, 0.002, 45.0);
    }
    out
}

fn water_change(rng: &mut SmallRng) -> Vec<f32> {
    const SECS: f32 = 1.7;
    let mut out = buffer(SECS);
    // A whoosh: filtered noise that swells and opens up, then settles.
    noise(&mut out, 0.0, SECS, rng, |p| {
        let swell = (PI * p).sin();
        (350.0 + 1700.0 * swell * swell, 0.9 * swell * swell)
    });
    let splash_f = rng.random_range(150.0..190.0);
    bloop(
        &mut out,
        0.05,
        0.2,
        splash_f,
        splash_f * 2.0,
        0.5,
        0.01,
        10.0,
    );
    for _ in 0..rng.random_range(6..10) {
        let f = rng.random_range(500.0..1200.0);
        let delay = rng.random_range(0.15..SECS - 0.2);
        bloop(&mut out, delay, 0.07, f, f * 1.8, 0.22, 0.003, 35.0);
    }
    out
}

fn snip(rng: &mut SmallRng) -> Vec<f32> {
    let mut out = buffer(0.16);
    let ping = rng.random_range(3000.0..3600.0);
    click(&mut out, 0.0, ping, 1.0, rng);
    // The blades closing: a second, brighter click.
    let gap = rng.random_range(0.045..0.065);
    click(&mut out, gap, ping * 1.35, 0.8, rng);
    out
}

fn net(rng: &mut SmallRng) -> Vec<f32> {
    let mut out = buffer(0.55);
    // The mesh swishing through the water...
    noise(&mut out, 0.0, 0.32, rng, |p| {
        let swell = (PI * p).sin();
        (500.0 + 500.0 * swell, 0.8 * swell)
    });
    // ...and a soft bloop as it lifts out.
    let f = rng.random_range(240.0..290.0);
    bloop(&mut out, 0.22, 0.18, f, f * 2.0, 0.7, 0.006, 14.0);
    out
}

fn medicine(rng: &mut SmallRng) -> Vec<f32> {
    let mut out = buffer(1.0);
    let f = rng.random_range(380.0..420.0);
    bloop(&mut out, 0.0, 0.09, f, f * 1.9, 0.5, 0.003, 25.0);
    bell(&mut out, 0.06, 0.94, 880.0, 0.8, 4.5);
    out
}

fn two_note_chime(low: f32, high: f32, rng: &mut SmallRng) -> Vec<f32> {
    let mut out = buffer(1.5);
    let gap = rng.random_range(0.15..0.18);
    bell(&mut out, 0.0, 1.2, low, 0.8, 3.2);
    bell(&mut out, gap, 1.5 - gap, high, 0.75, 3.0);
    out
}

fn dial_click(rng: &mut SmallRng) -> Vec<f32> {
    let mut out = buffer(0.05);
    click(&mut out, 0.0, rng.random_range(1700.0..2000.0), 1.0, rng);
    // A soft mechanical thunk under the click.
    bloop(&mut out, 0.0, 0.04, 150.0, 120.0, 0.5, 0.001, 90.0);
    out
}

/// Fade the very ends to guarantee silence at the edges, then normalise
/// the peak to 1.0.
fn finish(out: &mut [f32]) {
    let n = out.len();
    let fade_in = at(0.002).min(n / 2).max(1);
    let fade_out = at(0.008).min(n / 2).max(1);
    for (i, s) in out.iter_mut().enumerate() {
        if i < fade_in {
            *s *= smooth(i as f32 / fade_in as f32);
        }
        let from_end = n - 1 - i;
        if from_end < fade_out {
            *s *= smooth(from_end as f32 / fade_out as f32);
        }
    }
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 1e-6 {
        for s in out.iter_mut() {
            *s /= peak;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    const ALL: [Sfx; 10] = [
        Sfx::Bubble { depth: 0.0 },
        Sfx::Bubble { depth: 1.0 },
        Sfx::FoodPlop,
        Sfx::WaterChange,
        Sfx::Snip,
        Sfx::Net,
        Sfx::Medicine,
        Sfx::Breeding,
        Sfx::Hatch,
        Sfx::DialClick,
    ];

    #[test]
    fn effects_are_clean_short_and_click_free() {
        let mut rng = SmallRng::seed_from_u64(7);
        for sfx in ALL {
            for _ in 0..5 {
                let samples = synthesize(sfx, &mut rng);
                assert!(!samples.is_empty(), "{sfx:?} is empty");
                assert!(samples.len() < 2 * SAMPLE_RATE as usize, "{sfx:?} too long");
                assert!(
                    samples
                        .iter()
                        .all(|s| s.is_finite() && s.abs() <= 1.0 + 1e-6),
                    "{sfx:?} out of range"
                );
                let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                assert!((peak - 1.0).abs() < 1e-4, "{sfx:?} peak {peak}");
                assert!(samples[0].abs() < 1e-3, "{sfx:?} starts with a click");
                assert!(
                    samples[samples.len() - 1].abs() < 1e-3,
                    "{sfx:?} ends with a click"
                );
            }
        }
    }

    #[test]
    fn repeats_vary_and_bubbles_stay_quietest() {
        let mut rng = SmallRng::seed_from_u64(1);
        let a = synthesize(Sfx::Bubble { depth: 0.5 }, &mut rng);
        let b = synthesize(Sfx::Bubble { depth: 0.5 }, &mut rng);
        assert_ne!(a, b, "bubbles should vary");
        let bubble = Sfx::Bubble { depth: 0.5 }.gain();
        for sfx in ALL.into_iter().filter(|s| !matches!(s, Sfx::Bubble { .. })) {
            assert!(sfx.gain() > bubble, "{sfx:?} quieter than a bubble");
            assert!(sfx.gain() <= 0.5);
        }
    }

    #[test]
    fn every_sim_event_has_an_effect() {
        for event in [
            SoundEvent::FoodDrop,
            SoundEvent::WaterChange,
            SoundEvent::Trim,
            SoundEvent::Net,
            SoundEvent::Medicine,
            SoundEvent::Breeding,
            SoundEvent::Hatch,
            SoundEvent::AeratorBubble { depth: 0.3 },
        ] {
            let sfx = Sfx::from_event(event);
            assert_ne!(sfx, Sfx::DialClick);
        }
    }
}
