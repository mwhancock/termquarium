//! Optional sound: procedural effects and internet radio.
//!
//! [`AudioManager`] is the only thing the rest of the app touches, and none
//! of its methods block. With the `audio` feature it owns a channel to a
//! dedicated audio thread, which opens the sound device (lazily, the first
//! time sound is wanted), synthesizes effects and starts radio stream
//! workers. If there is no device (headless, SSH, no sound server) the
//! thread records why and every request becomes a no-op; nothing panics and
//! the tank carries on silently.
//!
//! Without the feature, [`AudioManager`] is an inert stand-in with the same
//! API, so the rest of the app compiles unchanged and the radio tuner simply
//! reports that this build has no sound.
//!
//! The simulation never calls in here: it queues [`SoundEvent`]s, which the
//! main loop drains each frame into [`AudioManager::update`].

pub mod radio;
#[cfg(feature = "audio")]
pub mod sfx;

pub use radio::{RadioCatalog, RadioCategory, RadioStation};

use crate::sim::config::SimulationConfig;
use crate::sim::events::SoundEvent;

/// The sound device, as far as the UI is concerned.
#[cfg_attr(not(feature = "audio"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Default)]
pub enum DeviceState {
    /// Not opened yet: nothing has asked for sound.
    #[default]
    Idle,
    Starting,
    Ready,
    /// No sound: why, in a few words.
    Unavailable(String),
}

/// What the radio is doing.
#[cfg_attr(not(feature = "audio"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Default)]
pub enum RadioState {
    #[default]
    Stopped,
    Connecting,
    Buffering,
    Live,
    Error(String),
}

/// A snapshot of the audio system for drawing, refreshed every frame.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AudioStatus {
    pub device: DeviceState,
    pub radio: RadioState,
    /// The station the radio is playing or trying to play (or last failed on).
    pub station_id: Option<String>,
    pub station_name: Option<String>,
    /// Recent radio loudness, `0.0..=1.0`, for the tuner's VU bars.
    pub level: f32,
}

impl AudioStatus {
    /// Whether the radio is switched on (playing, or getting there).
    pub fn radio_on(&self) -> bool {
        matches!(
            self.radio,
            RadioState::Connecting | RadioState::Buffering | RadioState::Live
        )
    }
}

/// Perceptual loudness curve: a volume slider position to a linear gain.
#[cfg_attr(not(feature = "audio"), allow(dead_code))]
fn volume_to_gain(volume: f32) -> f32 {
    let v = volume.clamp(0.0, 1.0);
    v * v
}

#[cfg(feature = "audio")]
pub use backend::AudioManager;
#[cfg(not(feature = "audio"))]
pub use silent::AudioManager;

#[cfg(feature = "audio")]
mod backend {
    use std::num::NonZero;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use rand::rngs::SmallRng;
    use rand::{RngExt, SeedableRng};
    use rodio::buffer::SamplesBuffer;
    use rodio::{DeviceSinkBuilder, MixerDeviceSink, Source};

    use super::radio::{RadioLink, RadioPhase, spawn_stream};
    use super::sfx::{self, Sfx};
    use super::{
        AudioStatus, DeviceState, RadioState, RadioStation, SimulationConfig, SoundEvent,
        volume_to_gain,
    };

    /// Shortest and longest pause between two bubbler pops, so the ambience
    /// never turns into a steady patter however many aerators there are.
    const BUBBLE_GAP_SECS: (f32, f32) = (0.35, 0.9);
    /// Chance an aerator bubble is heard at all once the gap has passed.
    const BUBBLE_CHANCE: f64 = 0.7;

    enum Command {
        Sfx { sfx: Sfx, gain: f32 },
        Radio { link: Arc<RadioLink>, url: String },
    }

    /// State shared with the audio thread.
    struct Shared {
        device: Mutex<DeviceState>,
        /// The radio's gain (volume × master mute) as `f32` bits, read live
        /// by the playing stream.
        radio_gain: Arc<AtomicU32>,
    }

    /// The app's handle on sound. Cheap to call every frame; never blocks.
    pub struct AudioManager {
        /// Started on first use.
        thread: Option<Sender<Command>>,
        shared: Arc<Shared>,
        /// The current (or last) radio stream.
        radio: Option<Arc<RadioLink>>,
        next_bubble: Instant,
        rng: SmallRng,
    }

    impl Default for AudioManager {
        fn default() -> Self {
            Self::new()
        }
    }

    impl AudioManager {
        pub fn new() -> Self {
            let seed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            Self {
                thread: None,
                shared: Arc::new(Shared {
                    device: Mutex::new(DeviceState::Idle),
                    radio_gain: Arc::new(AtomicU32::new(0)),
                }),
                radio: None,
                next_bubble: Instant::now(),
                rng: SmallRng::seed_from_u64(seed),
            }
        }

        /// Send to the audio thread, starting it if need be. A dead thread
        /// (it can't panic in practice) just means silence.
        fn send(&mut self, command: Command) {
            if self.thread.is_none() {
                self.thread = self.spawn();
            }
            if let Some(tx) = &self.thread
                && tx.send(command).is_err()
            {
                self.thread = None;
                self.set_device(DeviceState::Unavailable("audio thread stopped".into()));
            }
        }

        fn set_device(&self, state: DeviceState) {
            if let Ok(mut device) = self.shared.device.lock() {
                *device = state;
            }
        }

        fn spawn(&self) -> Option<Sender<Command>> {
            let (tx, rx) = mpsc::channel();
            let shared = self.shared.clone();
            self.set_device(DeviceState::Starting);
            match thread::Builder::new()
                .name("termquarium-audio".into())
                .spawn(move || audio_thread(&rx, &shared))
            {
                Ok(_) => Some(tx),
                Err(err) => {
                    self.set_device(DeviceState::Unavailable(format!(
                        "couldn't start audio ({err})"
                    )));
                    None
                }
            }
        }

        /// Apply the current settings and play the effects for this frame's
        /// sound cues.
        pub fn update(&mut self, config: &SimulationConfig, events: &[SoundEvent]) {
            let radio_gain = if config.audio_enabled {
                volume_to_gain(config.radio_volume)
            } else {
                0.0
            };
            self.shared
                .radio_gain
                .store(radio_gain.to_bits(), Ordering::Relaxed);
            if !config.audio_enabled || !config.sfx_enabled {
                return;
            }
            for &event in events {
                if matches!(event, SoundEvent::AeratorBubble { .. })
                    && (!config.bubbler_sfx_enabled || !self.bubble_due())
                {
                    continue;
                }
                self.play(Sfx::from_event(event), config);
            }
        }

        /// Whether the next aerator bubble should be heard: a randomised gap
        /// and a coin toss keep the pops sparse and irregular.
        fn bubble_due(&mut self) -> bool {
            let now = Instant::now();
            if now < self.next_bubble || !self.rng.random_bool(BUBBLE_CHANCE) {
                return false;
            }
            let (lo, hi) = BUBBLE_GAP_SECS;
            self.next_bubble = now + Duration::from_secs_f32(self.rng.random_range(lo..hi));
            true
        }

        /// The radio dial's click, when effects are on.
        pub fn dial_click(&mut self, config: &SimulationConfig) {
            if config.audio_enabled && config.sfx_enabled {
                self.play(Sfx::DialClick, config);
            }
        }

        fn play(&mut self, sfx: Sfx, config: &SimulationConfig) {
            if matches!(self.device_state(), DeviceState::Unavailable(_)) {
                return;
            }
            let gain = sfx.gain() * volume_to_gain(config.sfx_volume);
            if gain > 0.0 {
                self.send(Command::Sfx { sfx, gain });
            }
        }

        fn device_state(&self) -> DeviceState {
            self.shared
                .device
                .lock()
                .map_or(DeviceState::Idle, |d| d.clone())
        }

        /// Tune in to `station`, replacing whatever was playing.
        pub fn play_station(&mut self, station: &RadioStation) {
            self.stop_radio();
            let link = Arc::new(RadioLink::new(station.id.clone(), station.name.clone()));
            self.radio = Some(link.clone());
            self.send(Command::Radio {
                link,
                url: station.url.clone(),
            });
        }

        pub fn stop_radio(&mut self) {
            if let Some(link) = self.radio.take() {
                link.stop();
            }
        }

        pub fn status(&self) -> AudioStatus {
            let device = self.device_state();
            let Some(link) = &self.radio else {
                return AudioStatus {
                    device,
                    ..Default::default()
                };
            };
            let radio = match link.phase() {
                RadioPhase::Connecting => RadioState::Connecting,
                RadioPhase::Buffering => RadioState::Buffering,
                RadioPhase::Live => RadioState::Live,
                RadioPhase::Failed => RadioState::Error(
                    link.error()
                        .unwrap_or_else(|| "The stream stopped".to_string()),
                ),
            };
            AudioStatus {
                device,
                level: if radio == RadioState::Live {
                    link.level()
                } else {
                    0.0
                },
                radio,
                station_id: Some(link.station_id.clone()),
                station_name: Some(link.station_name.clone()),
            }
        }
    }

    impl Drop for AudioManager {
        fn drop(&mut self) {
            // Dropping the sender ends the audio thread; the stream worker
            // notices its stop flag on its next read.
            self.stop_radio();
        }
    }

    /// Owns the sound device for the life of the app.
    fn audio_thread(rx: &Receiver<Command>, shared: &Shared) {
        let sink = open_device();
        let set = |state| {
            if let Ok(mut device) = shared.device.lock() {
                *device = state;
            }
        };
        let mixer = match &sink {
            Ok(sink) => {
                set(DeviceState::Ready);
                Some(sink.mixer().clone())
            }
            Err(err) => {
                set(DeviceState::Unavailable(err.clone()));
                None
            }
        };
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64 ^ 0x5EED);
        let mut rng = SmallRng::seed_from_u64(seed);
        let one = NonZero::<u16>::MIN;
        let rate = NonZero::new(sfx::SAMPLE_RATE).expect("non-zero sample rate");

        // Runs until the manager (and with it the sender) is dropped.
        while let Ok(command) = rx.recv() {
            match (command, &mixer) {
                (Command::Sfx { sfx, gain }, Some(mixer)) => {
                    let samples = sfx::synthesize(sfx, &mut rng);
                    mixer.add(SamplesBuffer::new(one, rate, samples).amplify(gain));
                }
                (Command::Radio { link, url }, Some(mixer)) => {
                    spawn_stream(link, url, mixer.clone(), shared.radio_gain.clone());
                }
                (Command::Radio { link, .. }, None) => link.fail("No audio output device"),
                (Command::Sfx { .. }, None) => {}
            }
        }
        drop(sink);
    }

    /// Open the default output (or the first that works), without letting
    /// ALSA's diagnostics scribble over the TUI.
    fn open_device() -> Result<MixerDeviceSink, String> {
        let opened = with_stderr_silenced(|| {
            DeviceSinkBuilder::from_default_device().and_then(|builder| {
                builder
                    .with_error_callback(|_err| {})
                    .open_sink_or_fallback()
            })
        });
        match opened {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                Ok(sink)
            }
            Err(err) => Err(format!("no audio output device ({err})")),
        }
    }

    /// Run `f` with the process's stderr pointed at `/dev/null`. ALSA prints
    /// probing errors straight to fd 2 when no sound server is running,
    /// which would corrupt the alternate screen.
    #[cfg(unix)]
    fn with_stderr_silenced<T>(f: impl FnOnce() -> T) -> T {
        use std::os::fd::AsRawFd;
        let Ok(null) = std::fs::OpenOptions::new().write(true).open("/dev/null") else {
            return f();
        };
        // SAFETY: plain fd juggling on fd 2 with descriptors we own; the
        // saved copy is restored and closed before returning.
        let saved = unsafe { libc::dup(2) };
        if saved < 0 {
            return f();
        }
        unsafe { libc::dup2(null.as_raw_fd(), 2) };
        let out = f();
        unsafe {
            libc::dup2(saved, 2);
            libc::close(saved);
        }
        out
    }

    #[cfg(not(unix))]
    fn with_stderr_silenced<T>(f: impl FnOnce() -> T) -> T {
        f()
    }
}

/// The stand-in used when the `audio` feature is off.
#[cfg(not(feature = "audio"))]
mod silent {
    use super::{AudioStatus, DeviceState, RadioStation, SimulationConfig, SoundEvent};

    #[derive(Default)]
    pub struct AudioManager;

    impl AudioManager {
        pub fn new() -> Self {
            Self
        }

        pub fn update(&mut self, _config: &SimulationConfig, _events: &[SoundEvent]) {}

        pub fn dial_click(&mut self, _config: &SimulationConfig) {}

        pub fn play_station(&mut self, _station: &RadioStation) {}

        pub fn stop_radio(&mut self) {}

        pub fn status(&self) -> AudioStatus {
            AudioStatus {
                device: DeviceState::Unavailable("built without audio support".into()),
                ..Default::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_curve_is_monotonic_and_bounded() {
        assert_eq!(volume_to_gain(0.0), 0.0);
        assert_eq!(volume_to_gain(1.0), 1.0);
        assert_eq!(volume_to_gain(7.0), 1.0);
        assert!(volume_to_gain(0.3) < volume_to_gain(0.6));
    }

    #[test]
    fn a_fresh_manager_is_silent_and_never_blocks() {
        let mut audio = AudioManager::new();
        let status = audio.status();
        assert!(!status.radio_on());
        assert_eq!(status.radio, RadioState::Stopped);
        // Muted: nothing is started, so this is safe on a headless CI box.
        let config = SimulationConfig {
            audio_enabled: false,
            ..Default::default()
        };
        audio.update(&config, &[SoundEvent::FoodDrop, SoundEvent::WaterChange]);
        audio.dial_click(&config);
        audio.stop_radio();
        assert!(!audio.status().radio_on());
    }

    /// Needs a sound device and the internet, so it's opt-in:
    /// `cargo test live_radio -- --ignored --nocapture`. The radio gain is
    /// never raised from zero, so it plays nothing audible.
    #[cfg(feature = "audio")]
    #[test]
    #[ignore = "needs a sound device and network access"]
    fn live_radio_reaches_live_or_reports_why() {
        let mut catalog = RadioCatalog::builtin();
        // One direct stream, and one behind a .pls playlist redirect.
        catalog.merge_toml(
            "[[station]]\nid = \"pls\"\nname = \"Groove Salad (pls)\"\n\
             category = \"lofi\"\nurl = \"https://somafm.com/groovesalad130.pls\"\n",
        );
        let mut audio = AudioManager::new();
        for id in ["somafm_groovesalad", "pls"] {
            audio.play_station(catalog.get(id).unwrap());
            check_settles(&audio);
        }
        audio.stop_radio();
        assert!(!audio.status().radio_on());
    }

    #[cfg(feature = "audio")]
    fn check_settles(audio: &AudioManager) {
        use std::time::{Duration, Instant};
        let started = Instant::now();
        let status = loop {
            let status = audio.status();
            let settled =
                status.radio == RadioState::Live || matches!(status.radio, RadioState::Error(_));
            if settled || started.elapsed() > Duration::from_secs(20) {
                break status;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        eprintln!("after {:?}: {status:?}", started.elapsed());
        match &status.device {
            DeviceState::Unavailable(_) => {
                assert!(matches!(status.radio, RadioState::Error(_)), "{status:?}");
            }
            _ => assert_eq!(status.radio, RadioState::Live, "{status:?}"),
        }
    }
}
