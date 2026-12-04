//! Internet radio: the station catalog and the background stream worker.
//!
//! The catalog is plain data and always compiled, so the tuner can draw its
//! dial even in a build without sound. Stations come from a built-in list of
//! ad-free streams, merged with the user's own from
//! `~/.local/share/termquarium/radio.toml` (a commented starter file is
//! written there the first time).
//!
//! The stream worker (behind the `audio` feature) runs on its own thread:
//! it resolves `.pls`/`.m3u` playlists, opens the HTTP stream, decodes it
//! with symphonia, and feeds a small ring buffer that a rodio source drains
//! on the audio thread. Nothing in it can block the UI: a slow server only
//! ever stalls the worker, and the audio source plays silence while it
//! rebuffers.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// File name of the user's station list inside termquarium's data directory.
const RADIO_FILE_NAME: &str = "radio.toml";

/// The tuner's bands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum RadioCategory {
    #[default]
    LofiChill,
    Ambient,
    Classical,
    SynthRetro,
}

impl RadioCategory {
    pub const ALL: [Self; 4] = [
        Self::LofiChill,
        Self::Ambient,
        Self::Classical,
        Self::SynthRetro,
    ];

    /// The full name, as written in `radio.toml`.
    pub fn label(self) -> &'static str {
        match self {
            Self::LofiChill => "Lofi & Chill",
            Self::Ambient => "Ambient",
            Self::Classical => "Classical",
            Self::SynthRetro => "Synth & Retro",
        }
    }

    /// The short name printed on the band switch.
    pub fn band(self) -> &'static str {
        match self {
            Self::LofiChill => "LOFI",
            Self::Ambient => "AMBIENT",
            Self::Classical => "CLASSICAL",
            Self::SynthRetro => "SYNTH",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&c| c == self).unwrap_or(0)
    }

    /// The next (or previous) band, wrapping around.
    pub fn cycle(self, forward: bool) -> Self {
        let n = Self::ALL.len() as i32;
        let i = self.index() as i32 + if forward { 1 } else { -1 };
        Self::ALL[i.rem_euclid(n) as usize]
    }

    /// Parse a category name from `radio.toml`. Accepts the full label or the
    /// band name in any case, and ignores spaces, `&`, `-` and `_`.
    pub fn parse(text: &str) -> Option<Self> {
        let key: String = text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        match key.as_str() {
            "lofichill" | "lofi" | "chill" => Some(Self::LofiChill),
            "ambient" => Some(Self::Ambient),
            "classical" => Some(Self::Classical),
            "synthretro" | "synth" | "retro" => Some(Self::SynthRetro),
            _ => None,
        }
    }
}

/// One station on the dial.
#[derive(Debug, Clone, PartialEq)]
pub struct RadioStation {
    /// Unique id; a user station with a built-in's id replaces it.
    pub id: String,
    pub name: String,
    pub category: RadioCategory,
    /// A direct audio stream (MP3, AAC or Ogg), or a `.pls`/`.m3u` playlist
    /// pointing at one.
    pub url: String,
    /// Purely decorative dial marking, such as `"88.7 FM"`.
    pub frequency_label: Option<String>,
}

/// `(id, name, category, url, frequency)` for each built-in station: all
/// listener-supported or public-service streams that carry no adverts.
const BUILTIN: &[(&str, &str, RadioCategory, &str, &str)] = &[
    (
        "somafm_groovesalad",
        "SomaFM Groove Salad",
        RadioCategory::LofiChill,
        "https://ice2.somafm.com/groovesalad-128-mp3",
        "88.1 FM",
    ),
    (
        "somafm_gsclassic",
        "SomaFM Groove Salad Classic",
        RadioCategory::LofiChill,
        "https://ice2.somafm.com/gsclassic-128-mp3",
        "89.3 FM",
    ),
    (
        "somafm_fluid",
        "SomaFM Fluid",
        RadioCategory::LofiChill,
        "https://ice2.somafm.com/fluid-128-mp3",
        "90.5 FM",
    ),
    (
        "somafm_lush",
        "SomaFM Lush",
        RadioCategory::LofiChill,
        "https://ice2.somafm.com/lush-128-mp3",
        "91.7 FM",
    ),
    (
        "somafm_illstreet",
        "SomaFM Illinois Street Lounge",
        RadioCategory::LofiChill,
        "https://ice2.somafm.com/illstreet-128-mp3",
        "92.9 FM",
    ),
    (
        "somafm_dronezone",
        "SomaFM Drone Zone",
        RadioCategory::Ambient,
        "https://ice2.somafm.com/dronezone-128-mp3",
        "94.1 FM",
    ),
    (
        "somafm_deepspaceone",
        "SomaFM Deep Space One",
        RadioCategory::Ambient,
        "https://ice2.somafm.com/deepspaceone-128-mp3",
        "95.3 FM",
    ),
    (
        "somafm_spacestation",
        "SomaFM Space Station Soma",
        RadioCategory::Ambient,
        "https://ice2.somafm.com/spacestation-128-mp3",
        "96.5 FM",
    ),
    (
        "somafm_synphaera",
        "SomaFM Synphaera",
        RadioCategory::Ambient,
        "https://ice2.somafm.com/synphaera-128-mp3",
        "97.7 FM",
    ),
    (
        "radio_swiss_classic",
        "Radio Swiss Classic",
        RadioCategory::Classical,
        "https://stream.srg-ssr.ch/m/rsc_de/mp3_128",
        "99.1 FM",
    ),
    (
        "wcpe",
        "WCPE The Classical Station",
        RadioCategory::Classical,
        "https://audio-mp3.ibiblio.org/wcpe.mp3",
        "100.3 FM",
    ),
    (
        "br_klassik",
        "BR-Klassik",
        RadioCategory::Classical,
        "https://dispatcher.rndfnk.com/br/brklassik/live/mp3/high",
        "101.5 FM",
    ),
    (
        "nightride_fm",
        "Nightride FM",
        RadioCategory::SynthRetro,
        "https://stream.nightride.fm/nightride.mp3",
        "103.1 FM",
    ),
    (
        "nightride_chillsynth",
        "Chillsynth FM",
        RadioCategory::SynthRetro,
        "https://stream.nightride.fm/chillsynth.mp3",
        "104.3 FM",
    ),
    (
        "somafm_u80s",
        "SomaFM Underground 80s",
        RadioCategory::SynthRetro,
        "https://ice2.somafm.com/u80s-128-mp3",
        "105.5 FM",
    ),
    (
        "somafm_vaporwaves",
        "SomaFM Vaporwaves",
        RadioCategory::SynthRetro,
        "https://ice2.somafm.com/vaporwaves-128-mp3",
        "106.7 FM",
    ),
];

/// The starter `radio.toml`: every line a comment, so it adds nothing until
/// the user uncomments an example.
const STARTER_FILE: &str = r#"# termquarium radio stations
#
# Add your own internet radio stations here; they join the built-in ones
# on the radio tuner (press r in the tank). Each station is a [[station]]
# table:
#
#   id               unique name; reuse a built-in id to replace that station
#   name             what the tuner shows
#   category         "Lofi & Chill", "Ambient", "Classical" or "Synth & Retro"
#   url              a direct MP3 / AAC / Ogg stream, or a .pls / .m3u playlist
#   frequency_label  optional dial marking, purely for show
#
# Uncomment and edit this example, then restart termquarium:
#
# [[station]]
# id = "my_lofi_station"
# name = "My Lofi Station"
# category = "Lofi & Chill"
# url = "https://example.com/stream.mp3"
# frequency_label = "107.9 FM"
"#;

/// Every station the tuner knows, in dial order.
#[derive(Debug, Clone, PartialEq)]
pub struct RadioCatalog {
    pub stations: Vec<RadioStation>,
}

impl Default for RadioCatalog {
    fn default() -> Self {
        Self::builtin()
    }
}

/// `radio.toml` as written.
#[derive(Deserialize, Default)]
#[serde(default)]
struct RadioFile {
    station: Vec<RawStation>,
}

#[derive(Deserialize)]
struct RawStation {
    id: String,
    name: String,
    category: String,
    url: String,
    #[serde(default)]
    frequency_label: Option<String>,
}

impl RadioCatalog {
    /// Just the built-in stations.
    pub fn builtin() -> Self {
        let stations = BUILTIN
            .iter()
            .map(|&(id, name, category, url, freq)| RadioStation {
                id: id.into(),
                name: name.into(),
                category,
                url: url.into(),
                frequency_label: Some(freq.into()),
            })
            .collect();
        Self { stations }
    }

    /// The built-ins merged with the user's `radio.toml`, writing a starter
    /// file if there isn't one. Returns the catalog and any problems found,
    /// one line each; a broken file never stops the built-ins loading.
    pub fn load() -> (Self, Vec<String>) {
        let mut catalog = Self::builtin();
        let Some(path) = radio_path() else {
            return (catalog, Vec::new());
        };
        let warnings = match fs::read_to_string(&path) {
            Ok(text) => catalog.merge_toml(&text),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                // Best effort: a read-only home just means no starter file.
                let _ = write_starter(&path);
                Vec::new()
            }
            Err(err) => vec![format!("Couldn't read {}: {err}", path.display())],
        };
        let warnings = warnings
            .into_iter()
            .map(|w| format!("radio.toml: {w}"))
            .collect();
        (catalog, warnings)
    }

    /// Merge the stations in a `radio.toml`: a station whose id is already
    /// on the dial replaces it, others are added. Returns problems found.
    pub fn merge_toml(&mut self, text: &str) -> Vec<String> {
        let file: RadioFile = match toml::from_str(text) {
            Ok(file) => file,
            Err(err) => return vec![err.message().to_string()],
        };
        let mut warnings = Vec::new();
        for raw in file.station {
            let id = raw.id.trim().to_string();
            if id.is_empty() {
                warnings.push(format!("station {:?} has an empty id", raw.name));
                continue;
            }
            let Some(category) = RadioCategory::parse(&raw.category) else {
                warnings.push(format!(
                    "station `{id}`: unknown category {:?} (use Lofi & Chill, Ambient, Classical or Synth & Retro)",
                    raw.category
                ));
                continue;
            };
            let url = raw.url.trim().to_string();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                warnings.push(format!(
                    "station `{id}`: url must start with http:// or https://"
                ));
                continue;
            }
            let name = match raw.name.trim() {
                "" => id.clone(),
                name => name.to_string(),
            };
            let station = RadioStation {
                id,
                name,
                category,
                url,
                frequency_label: raw
                    .frequency_label
                    .map(|f| f.trim().to_string())
                    .filter(|f| !f.is_empty()),
            };
            match self.stations.iter_mut().find(|s| s.id == station.id) {
                Some(existing) => *existing = station,
                None => self.stations.push(station),
            }
        }
        warnings
    }

    pub fn get(&self, id: &str) -> Option<&RadioStation> {
        self.stations.iter().find(|s| s.id == id)
    }

    /// The stations on one band, in dial order.
    pub fn band(&self, category: RadioCategory) -> Vec<&RadioStation> {
        self.stations
            .iter()
            .filter(|s| s.category == category)
            .collect()
    }
}

/// Where the user's stations live: `$XDG_DATA_HOME/termquarium/radio.toml`,
/// falling back to `~/.local/share/termquarium/radio.toml`.
pub fn radio_path() -> Option<PathBuf> {
    crate::content::data_dir().map(|dir| dir.join(RADIO_FILE_NAME))
}

fn write_starter(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // `create_new` so a file that appeared meanwhile is never overwritten.
    use std::io::Write;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(STARTER_FILE.as_bytes())
}

/// The URLs listed in a `.pls` or `.m3u` playlist, in order.
#[cfg_attr(not(feature = "audio"), allow(dead_code))]
pub fn playlist_urls(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter_map(|line| {
            // PLS: `File1=http://...`; M3U: a bare URL line.
            let candidate = match line.split_once('=') {
                Some((key, value)) if key.trim().to_ascii_lowercase().starts_with("file") => {
                    value.trim()
                }
                _ => line,
            };
            (candidate.starts_with("http://") || candidate.starts_with("https://"))
                .then(|| candidate.to_string())
        })
        .collect()
}

/// Rewrites an AAC ADTS stream so every frame header is the plain MPEG-4,
/// CRC-less kind (`FF F1`): the only sync word symphonia 0.5 recognises.
/// Many stations (SomaFM's AAC streams among them) send MPEG-2 headers
/// (`FF F9`), which differ only in that ID bit, or CRC-protected ones,
/// whose two CRC bytes are dropped here. Payloads pass through untouched.
#[cfg_attr(not(feature = "audio"), allow(dead_code))]
pub struct AdtsNormalizer<R> {
    inner: R,
    frame: Vec<u8>,
    pos: usize,
}

#[cfg_attr(not(feature = "audio"), allow(dead_code))]
impl<R: io::Read> AdtsNormalizer<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            frame: Vec::new(),
            pos: 0,
        }
    }

    fn byte(&mut self) -> io::Result<u8> {
        let mut b = [0u8];
        self.inner.read_exact(&mut b)?;
        Ok(b[0])
    }

    /// Read the next ADTS frame into `self.frame`, rewriting its header.
    fn next_frame(&mut self) -> io::Result<()> {
        loop {
            // A 12-bit sync word of ones, then layer `00`.
            let mut prev = self.byte()?;
            let second = loop {
                let b = self.byte()?;
                if prev == 0xFF && b & 0xF6 == 0xF0 {
                    break b;
                }
                prev = b;
            };
            let mut header = [0u8; 7];
            header[0] = 0xFF;
            header[1] = second;
            self.inner.read_exact(&mut header[2..])?;
            let crc = second & 0x01 == 0;
            let frame_len = (usize::from(header[3] & 0x03) << 11)
                | (usize::from(header[4]) << 3)
                | usize::from(header[5] >> 5);
            let header_len = if crc { 9 } else { 7 };
            if frame_len <= header_len {
                continue; // a false sync; keep looking
            }
            if crc {
                let mut skip = [0u8; 2];
                self.inner.read_exact(&mut skip)?;
            }
            let payload = frame_len - header_len;
            let new_len = 7 + payload;
            // MPEG-4 (ID 0), no CRC (protection_absent 1).
            header[1] = (second & !0x08) | 0x01;
            header[3] = (header[3] & !0x03) | ((new_len >> 11) & 0x03) as u8;
            header[4] = ((new_len >> 3) & 0xFF) as u8;
            header[5] = (header[5] & 0x1F) | (((new_len & 0x07) as u8) << 5);
            self.frame.clear();
            self.frame.extend_from_slice(&header);
            self.frame.resize(new_len, 0);
            self.inner.read_exact(&mut self.frame[7..])?;
            self.pos = 0;
            return Ok(());
        }
    }
}

impl<R: io::Read> io::Read for AdtsNormalizer<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.frame.len() {
            match self.next_frame() {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
                Err(err) => return Err(err),
            }
        }
        let n = buf.len().min(self.frame.len() - self.pos);
        buf[..n].copy_from_slice(&self.frame[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

#[cfg(feature = "audio")]
pub(super) use stream::{RadioLink, RadioPhase, spawn_stream};

/// The stream worker and the rodio source it feeds.
#[cfg(feature = "audio")]
mod stream {
    use std::collections::VecDeque;
    use std::io::{self, Read};
    use std::num::NonZero;
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use rodio::mixer::Mixer;
    use rodio::{ChannelCount, SampleRate, Source};
    use symphonia::core::audio::{SampleBuffer, SignalSpec};
    use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
    use symphonia::core::errors::Error as SymError;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    use super::{AdtsNormalizer, playlist_urls};

    /// Seconds of audio buffered before playback starts (and after an
    /// underrun), to ride out network jitter.
    const PREBUFFER_SECS: f32 = 1.5;
    /// Most seconds of decoded audio held ahead of playback.
    const MAX_BUFFER_SECS: f32 = 6.0;
    /// Samples moved from the ring to the audio thread at a time.
    const CHUNK: usize = 2048;
    /// Nested playlists followed before giving up.
    const MAX_PLAYLIST_DEPTH: u8 = 3;
    /// Consecutive undecodable packets tolerated before giving up.
    const MAX_DECODE_ERRORS: u32 = 64;

    /// Where a stream is up to.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(u8)]
    pub enum RadioPhase {
        Connecting = 0,
        Buffering = 1,
        Live = 2,
        Failed = 3,
    }

    /// Shared between the audio manager, one stream worker and its source.
    /// Each play gets a fresh link, so a stale worker can never overwrite a
    /// newer station's status.
    #[derive(Debug)]
    pub struct RadioLink {
        pub station_id: String,
        pub station_name: String,
        stop: AtomicBool,
        phase: AtomicU8,
        error: Mutex<Option<String>>,
        /// Recent loudness, `0.0..=1.0`, as `f32` bits.
        level: AtomicU32,
    }

    impl RadioLink {
        pub fn new(station_id: String, station_name: String) -> Self {
            Self {
                station_id,
                station_name,
                stop: AtomicBool::new(false),
                phase: AtomicU8::new(RadioPhase::Connecting as u8),
                error: Mutex::new(None),
                level: AtomicU32::new(0),
            }
        }

        pub fn stop(&self) {
            self.stop.store(true, Ordering::Relaxed);
        }

        pub fn stopped(&self) -> bool {
            self.stop.load(Ordering::Relaxed)
        }

        pub fn phase(&self) -> RadioPhase {
            match self.phase.load(Ordering::Relaxed) {
                0 => RadioPhase::Connecting,
                1 => RadioPhase::Buffering,
                2 => RadioPhase::Live,
                _ => RadioPhase::Failed,
            }
        }

        fn set_phase(&self, phase: RadioPhase) {
            // A failure is final.
            if self.phase() != RadioPhase::Failed {
                self.phase.store(phase as u8, Ordering::Relaxed);
            }
        }

        pub fn error(&self) -> Option<String> {
            self.error.lock().ok().and_then(|e| e.clone())
        }

        pub fn fail(&self, message: impl Into<String>) {
            if let Ok(mut error) = self.error.lock() {
                *error = Some(message.into());
            }
            self.phase
                .store(RadioPhase::Failed as u8, Ordering::Relaxed);
            self.level.store(0, Ordering::Relaxed);
        }

        pub fn level(&self) -> f32 {
            f32::from_bits(self.level.load(Ordering::Relaxed))
        }
    }

    /// Start streaming `url` on a new thread into `mixer`. `gain` is the
    /// radio's loudness (volume × master mute) as `f32` bits, read live.
    pub fn spawn_stream(link: Arc<RadioLink>, url: String, mixer: Mixer, gain: Arc<AtomicU32>) {
        let worker_link = link.clone();
        let spawned = thread::Builder::new()
            .name("termquarium-radio".into())
            .spawn(move || {
                if let Err(err) = run(&worker_link, &url, &mixer, &gain)
                    && !worker_link.stopped()
                {
                    worker_link.fail(err);
                }
            });
        if let Err(err) = spawned {
            link.fail(format!("Couldn't start the radio: {err}"));
        }
    }

    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(20)))
            .user_agent(concat!("termquarium/", env!("CARGO_PKG_VERSION")))
            .build()
            .into()
    }

    fn describe(err: &ureq::Error) -> String {
        match err {
            ureq::Error::StatusCode(code) => format!("Station replied HTTP {code}"),
            ureq::Error::Timeout(_) => "Timed out reaching the station".into(),
            ureq::Error::HostNotFound => "Station host not found (offline?)".into(),
            ureq::Error::ConnectionFailed => "Couldn't connect to the station".into(),
            other => format!("Connection failed: {other}"),
        }
    }

    /// Open `url`, following `.pls`/`.m3u` playlists, and return the audio
    /// response with a file-extension hint for the decoder.
    fn open(
        agent: &ureq::Agent,
        url: &str,
        depth: u8,
        link: &RadioLink,
    ) -> Result<(ureq::http::Response<ureq::Body>, Option<&'static str>), String> {
        let response = agent
            .get(url)
            .header("Icy-MetaData", "0")
            .call()
            .map_err(|e| describe(&e))?;
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let path = url
            .split(['?', '#'])
            .next()
            .unwrap_or(url)
            .to_ascii_lowercase();
        let is_playlist = content_type.contains("scpls")
            || content_type.contains("mpegurl")
            || [".pls", ".m3u", ".m3u8"].iter().any(|e| path.ends_with(e));
        if !is_playlist {
            let hint = if content_type.contains("mpeg") || content_type.contains("mp3") {
                Some("mp3")
            } else if content_type.contains("aac") {
                Some("aac")
            } else if content_type.contains("ogg") {
                Some("ogg")
            } else {
                [".mp3", ".aac", ".ogg", ".oga"]
                    .into_iter()
                    .find(|e| path.ends_with(e))
                    .map(|e| &e[1..])
            };
            return Ok((response, hint));
        }

        if depth >= MAX_PLAYLIST_DEPTH {
            return Err("Too many nested playlists".into());
        }
        let text = response
            .into_body()
            .into_with_config()
            .limit(64 * 1024)
            .read_to_string()
            .map_err(|e| format!("Couldn't read the playlist: {e}"))?;
        if text.contains("#EXT-X-") {
            return Err("HLS playlists aren't supported; use a direct stream URL".into());
        }
        let urls = playlist_urls(&text);
        if urls.is_empty() {
            return Err("The playlist lists no stream URLs".into());
        }
        let mut last_err = String::new();
        for next in urls.iter().take(4) {
            if link.stopped() {
                break;
            }
            match open(agent, next, depth + 1, link) {
                Ok(found) => return Ok(found),
                Err(err) => last_err = err,
            }
        }
        Err(last_err)
    }

    /// `Read` that is also `Sync`, as symphonia's media sources must be.
    struct SyncReader<R>(Mutex<R>);

    impl<R: Read> Read for SyncReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0
                .get_mut()
                .map_err(|_| io::Error::other("reader poisoned"))?
                .read(buf)
        }
    }

    fn run(
        link: &Arc<RadioLink>,
        url: &str,
        mixer: &Mixer,
        gain: &Arc<AtomicU32>,
    ) -> Result<(), String> {
        let agent = agent();
        let (response, ext) = open(&agent, url, 0, link)?;
        if link.stopped() {
            return Ok(());
        }
        link.set_phase(RadioPhase::Buffering);
        let body = response.into_body().into_reader();
        let reader: Box<dyn Read + Send> = if ext == Some("aac") {
            Box::new(AdtsNormalizer::new(body))
        } else {
            Box::new(body)
        };
        let reader = SyncReader(Mutex::new(reader));
        let mss = MediaSourceStream::new(Box::new(ReadOnlySource::new(reader)), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = ext {
            hint.with_extension(ext);
        }
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| format!("Unsupported stream format ({e})"))?;
        let mut format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or("The stream has no audio")?;
        let track_id = track.id;
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| format!("Unsupported audio codec ({e})"))?;

        let mut output: Option<(SignalSpec, Arc<Ring>)> = None;
        let mut samples: Option<SampleBuffer<f32>> = None;
        let mut decode_errors = 0;
        let result = loop {
            if link.stopped() {
                break Ok(());
            }
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(SymError::ResetRequired) => {
                    decoder.reset();
                    continue;
                }
                Err(SymError::IoError(err)) if err.kind() == io::ErrorKind::UnexpectedEof => {
                    break Err("The station ended the stream".to_string());
                }
                Err(err) => break Err(format!("Stream lost ({err})")),
            };
            if packet.track_id() != track_id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(decoded) => decoded,
                Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => {
                    decode_errors += 1;
                    if decode_errors > MAX_DECODE_ERRORS {
                        break Err("The stream is corrupt".to_string());
                    }
                    continue;
                }
                Err(err) => break Err(format!("Decoding failed ({err})")),
            };
            decode_errors = 0;
            let spec = *decoded.spec();
            if spec.rate == 0 || spec.channels.count() == 0 || decoded.frames() == 0 {
                continue;
            }
            let needed = decoded.capacity() * spec.channels.count();
            let buf = match &mut samples {
                Some(buf) if buf.capacity() >= needed => buf,
                slot => slot.insert(SampleBuffer::new(decoded.capacity() as u64, spec)),
            };
            buf.copy_interleaved_ref(decoded);

            // A new source whenever the format changes (rare mid-stream).
            let ring = match &output {
                Some((current, ring)) if *current == spec => ring.clone(),
                _ => {
                    if let Some((_, old)) = output.take() {
                        old.close();
                    }
                    let ring = Arc::new(Ring::new(spec));
                    let Some(source) = RadioSource::new(ring.clone(), gain.clone(), link.clone())
                    else {
                        break Err("Unsupported channel layout".to_string());
                    };
                    mixer.add(source);
                    output = Some((spec, ring.clone()));
                    ring
                }
            };
            ring.push(buf.samples());
            // Backpressure: let the audio thread catch up rather than
            // hoarding the server's initial burst.
            while ring.len() > ring.max_len && !link.stopped() {
                thread::sleep(Duration::from_millis(25));
            }
        };
        if let Some((_, ring)) = output {
            ring.close();
        }
        result
    }

    /// Decoded samples waiting for the audio thread.
    struct Ring {
        samples: Mutex<VecDeque<f32>>,
        closed: AtomicBool,
        channels: u16,
        rate: u32,
        max_len: usize,
        prebuffer_len: usize,
    }

    impl Ring {
        fn new(spec: SignalSpec) -> Self {
            let channels = spec.channels.count() as u16;
            let per_sec = spec.rate as f32 * f32::from(channels);
            Self {
                samples: Mutex::new(VecDeque::new()),
                closed: AtomicBool::new(false),
                channels,
                rate: spec.rate,
                max_len: (per_sec * MAX_BUFFER_SECS) as usize,
                prebuffer_len: (per_sec * PREBUFFER_SECS) as usize,
            }
        }

        fn push(&self, samples: &[f32]) {
            if let Ok(mut ring) = self.samples.lock() {
                ring.extend(samples);
            }
        }

        fn len(&self) -> usize {
            self.samples.lock().map_or(0, |r| r.len())
        }

        fn close(&self) {
            self.closed.store(true, Ordering::Relaxed);
        }

        fn is_closed(&self) -> bool {
            self.closed.load(Ordering::Relaxed)
        }

        /// Move up to `max` whole frames' worth of samples into `out`.
        fn take_into(&self, out: &mut Vec<f32>, max: usize) {
            out.clear();
            if let Ok(mut ring) = self.samples.lock() {
                let channels = usize::from(self.channels);
                let n = ring.len().min(max) / channels * channels;
                out.extend(ring.drain(..n));
            }
        }
    }

    /// The rodio side: plays the ring, or silence while it (re)buffers.
    struct RadioSource {
        ring: Arc<Ring>,
        gain: Arc<AtomicU32>,
        link: Arc<RadioLink>,
        local: Vec<f32>,
        pos: usize,
        buffering: bool,
        /// Gain eased towards the target so volume changes never click.
        current_gain: f32,
        channels: ChannelCount,
        rate: SampleRate,
    }

    impl RadioSource {
        fn new(ring: Arc<Ring>, gain: Arc<AtomicU32>, link: Arc<RadioLink>) -> Option<Self> {
            Some(Self {
                channels: NonZero::new(ring.channels)?,
                rate: NonZero::new(ring.rate)?,
                ring,
                gain,
                link,
                local: Vec::with_capacity(CHUNK),
                pos: 0,
                buffering: true,
                current_gain: 0.0,
            })
        }

        fn refill(&mut self) {
            self.pos = 0;
            if self.buffering {
                if self.ring.len() >= self.ring.prebuffer_len || self.ring.is_closed() {
                    self.buffering = false;
                    self.link.set_phase(RadioPhase::Live);
                } else {
                    self.silent_frame();
                    return;
                }
            }
            self.ring.take_into(&mut self.local, CHUNK);
            if self.local.is_empty() {
                if !self.ring.is_closed() {
                    self.buffering = true;
                    self.link.set_phase(RadioPhase::Buffering);
                }
                self.silent_frame();
                return;
            }
            let sum: f32 = self.local.iter().map(|s| s * s).sum();
            let rms = (sum / self.local.len() as f32).sqrt();
            let shown = if self.target_gain() > 0.001 {
                (rms * 2.5).min(1.0)
            } else {
                0.0
            };
            self.link.level.store(shown.to_bits(), Ordering::Relaxed);
        }

        fn silent_frame(&mut self) {
            self.local.clear();
            self.local.resize(usize::from(self.channels.get()), 0.0);
            self.link.level.store(0, Ordering::Relaxed);
        }

        fn target_gain(&self) -> f32 {
            f32::from_bits(self.gain.load(Ordering::Relaxed))
        }
    }

    impl Iterator for RadioSource {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            if self.link.stopped() {
                return None;
            }
            if self.pos >= self.local.len() {
                if self.ring.is_closed() && self.ring.len() == 0 && !self.buffering {
                    return None;
                }
                self.refill();
            }
            let sample = self.local.get(self.pos).copied().unwrap_or(0.0);
            self.pos += 1;
            self.current_gain += (self.target_gain() - self.current_gain) * 0.0005;
            Some(sample * self.current_gain)
        }
    }

    impl Source for RadioSource {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> ChannelCount {
            self.channels
        }

        fn sample_rate(&self) -> SampleRate {
            self.rate
        }

        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_band_has_builtin_stations_with_unique_ids() {
        let catalog = RadioCatalog::builtin();
        for category in RadioCategory::ALL {
            assert!(!catalog.band(category).is_empty(), "{category:?} is empty");
        }
        let mut ids: Vec<_> = catalog.stations.iter().map(|s| &s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), catalog.stations.len(), "duplicate station ids");
        assert!(
            catalog
                .stations
                .iter()
                .all(|s| s.url.starts_with("https://"))
        );
    }

    #[test]
    fn user_stations_merge_and_replace_builtins() {
        let mut catalog = RadioCatalog::builtin();
        let before = catalog.stations.len();
        let warnings = catalog.merge_toml(
            r#"
            [[station]]
            id = "my_station"
            name = "My Station"
            category = "synth"
            url = "https://example.com/live.mp3"

            [[station]]
            id = "somafm_dronezone"
            name = "Drone Zone (256k)"
            category = "Ambient"
            url = "https://example.com/dronezone.pls"
            frequency_label = "94.2 FM"

            [[station]]
            id = "bad_category"
            name = "Nope"
            category = "polka"
            url = "https://example.com/x.mp3"

            [[station]]
            id = "bad_url"
            name = "Nope"
            category = "Ambient"
            url = "ftp://example.com/x.mp3"
            "#,
        );
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert_eq!(catalog.stations.len(), before + 1);
        let mine = catalog.get("my_station").unwrap();
        assert_eq!(mine.category, RadioCategory::SynthRetro);
        assert_eq!(mine.frequency_label, None);
        let replaced = catalog.get("somafm_dronezone").unwrap();
        assert_eq!(replaced.name, "Drone Zone (256k)");
        assert_eq!(replaced.frequency_label.as_deref(), Some("94.2 FM"));
    }

    #[test]
    fn broken_or_commented_files_keep_the_builtins() {
        let mut catalog = RadioCatalog::builtin();
        assert!(catalog.merge_toml(STARTER_FILE).is_empty());
        assert_eq!(catalog, RadioCatalog::builtin());
        let warnings = catalog.merge_toml("[[station]]\nid = 3\n");
        assert_eq!(warnings.len(), 1);
        assert_eq!(catalog, RadioCatalog::builtin());
    }

    #[test]
    fn categories_parse_loosely_and_cycle() {
        assert_eq!(
            RadioCategory::parse("Lofi & Chill"),
            Some(RadioCategory::LofiChill)
        );
        assert_eq!(
            RadioCategory::parse("synth-retro"),
            Some(RadioCategory::SynthRetro)
        );
        assert_eq!(
            RadioCategory::parse("CLASSICAL"),
            Some(RadioCategory::Classical)
        );
        assert_eq!(RadioCategory::parse("jazz"), None);
        assert_eq!(
            RadioCategory::SynthRetro.cycle(true),
            RadioCategory::LofiChill
        );
        assert_eq!(
            RadioCategory::LofiChill.cycle(false),
            RadioCategory::SynthRetro
        );
    }

    #[test]
    fn playlists_yield_their_stream_urls() {
        let pls = "[playlist]\nnumberofentries=2\nFile1=https://ice1.example.com/a\nTitle1=A\nFile2=http://ice2.example.com/a\n";
        assert_eq!(
            playlist_urls(pls),
            ["https://ice1.example.com/a", "http://ice2.example.com/a"]
        );
        let m3u = "#EXTM3U\n#EXTINF:-1,Station\nhttps://example.com/stream.mp3\n\n";
        assert_eq!(playlist_urls(m3u), ["https://example.com/stream.mp3"]);
        assert!(playlist_urls("nothing here").is_empty());
    }

    /// One ADTS frame: AAC-LC, 44.1 kHz, stereo, with the given header
    /// flavour, wrapping `payload`.
    fn adts_frame(mpeg2: bool, crc: bool, payload: &[u8]) -> Vec<u8> {
        let header_len = if crc { 9 } else { 7 };
        let len = header_len + payload.len();
        let mut f = vec![
            0xFF,
            0xF0 | (u8::from(mpeg2) << 3) | u8::from(!crc),
            0x50,
            0x80 | ((len >> 11) & 0x03) as u8,
            ((len >> 3) & 0xFF) as u8,
            (((len & 0x07) as u8) << 5) | 0x1F,
            0xFC,
        ];
        if crc {
            f.extend([0xAB, 0xCD]);
        }
        f.extend_from_slice(payload);
        f
    }

    #[test]
    fn adts_headers_are_normalised_to_mpeg4_without_crc() {
        use std::io::Read;
        // Payloads that themselves contain sync-like bytes must survive.
        let payloads: [&[u8]; 3] = [&[1, 2, 3, 0xFF, 0xF9, 4], &[9; 40], &[0xFF, 0xF1, 0]];
        let mut input = vec![0x00, 0x42]; // junk before the first sync
        input.extend(adts_frame(true, false, payloads[0]));
        input.extend(adts_frame(true, true, payloads[1]));
        input.extend(adts_frame(false, false, payloads[2]));
        let mut out = Vec::new();
        AdtsNormalizer::new(input.as_slice())
            .read_to_end(&mut out)
            .unwrap();
        let mut expected = Vec::new();
        for payload in payloads {
            expected.extend(adts_frame(false, false, payload));
        }
        assert_eq!(out, expected);
        // A truncated final frame just ends the stream.
        let mut cut = adts_frame(true, false, &[1; 30]);
        cut.truncate(20);
        let mut out = Vec::new();
        AdtsNormalizer::new(cut.as_slice())
            .read_to_end(&mut out)
            .unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn starter_file_is_written_once_and_never_clobbered() {
        let dir = std::env::temp_dir().join(format!(
            "termquarium-radio-test-{}-{}",
            std::process::id(),
            crate::sim::storage::unix_now()
        ));
        let path = dir.join("radio.toml");
        write_starter(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), STARTER_FILE);
        fs::write(&path, "# mine\n").unwrap();
        assert!(write_starter(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "# mine\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
