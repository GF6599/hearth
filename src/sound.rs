//! The cues a scene sends, the mixer that turns them into the recordings
//! they stand for, and the speaker that plays them.

use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::Instant;

/// What happened in a scene on its last tick, for the mixer to sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cue {
    /// The scene typed at least one key.
    Typing,
    Fire,
    River,
    Tide {
        /// How far the wave on screen has run up the sand, from 0 at the
        /// bottom of a draw back to 1 at the top of the strongest run up.
        swell: f32,
    },
    Ink,
    Aquarium,
    Embers,
    Constellations,
    Bonsai,
    Murmuration,
    City,
    Drive,
    Study,
    Hourglass,
    Matrix,
    Pipes,
    Life,
    Noise,
    Solar,
    /// The weather scene shows a clear sky by day. Each sky of the weather
    /// has a cue of its own.
    ClearDay,
    ClearNight,
    Cloud,
    Rain,
    Snow,
    Storm,
    /// A bolt struck in the storm.
    Thunder,
    Fog,
    /// A horn sounded far off in the fog.
    Foghorn,
    Wind {
        /// How strongly the gust lines on screen show, from 0 to 1.
        gust: f32,
    },
}

/// Seconds the sound keeps playing after its last cue, longer than the
/// longest pause at the end of a line at the default speed, so the sound
/// does not stutter at each line.
const HOLD: f32 = 0.3;
const FADE_IN: f32 = 0.1;
const FADE_OUT: f32 = 0.4;

/// The gains of the tide at the bottom of a draw back and at the top of the
/// strongest run up. The tide was recorded close to the sand, and its cut
/// copies the stream with no re-encode, so these bring it down to the level
/// of the fire. A wave's mean swell is about one half.
const SWELL_QUIET: f32 = 0.1;
const SWELL_LOUD: f32 = 0.25;
/// The gains of the wind in its weakest gust and in its strongest. A mean
/// gust is about one half, which plays at the level of the fire.
const GUST_QUIET: f32 = 0.5;
const GUST_LOUD: f32 = 2.3;
/// Seconds over which the gain follows the swell or the gust, so its step
/// on each tick is not heard.
const SWELL_GLIDE: f32 = 0.1;

/// The times a shot can sound at once. A storm at its own speed strikes
/// often enough for four rolls of thunder to overlap, and no more.
const VOICES: usize = 4;
/// Seconds over which a shot fades in at the start of its recording and
/// out at its end. The thunder starts on its clap. The foghorn is cut from
/// the middle of a recording of the sea, which would start and stop with a
/// step.
const THUNDER_EDGES: (f32, f32) = (0.02, 1.0);
const FOGHORN_EDGES: (f32, f32) = (1.5, 2.0);

/// How loud hearth plays, on top of the system volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume(u8);

impl Default for Volume {
    fn default() -> Self {
        Self::FULL
    }
}

impl Volume {
    pub const FULL: Volume = Volume(100);
    const STEP: u8 = 10;

    pub fn from_percent(percent: i64) -> Result<Volume, String> {
        u8::try_from(percent)
            .ok()
            .filter(|percent| *percent <= Self::FULL.0 && percent % Self::STEP == 0)
            .map(Volume)
            .ok_or_else(Self::range_message)
    }

    pub fn louder(self) -> Volume {
        Volume((self.0 + Self::STEP).min(Self::FULL.0))
    }

    pub fn quieter(self) -> Volume {
        Volume(self.0.saturating_sub(Self::STEP))
    }

    pub fn percent(self) -> u8 {
        self.0
    }

    pub fn range_message() -> String {
        format!(
            "a volume is a percent from 0 to {} in steps of {}",
            Self::FULL.0,
            Self::STEP
        )
    }

    fn gain(self) -> f32 {
        f32::from(self.0) / f32::from(Self::FULL.0)
    }
}

#[derive(Debug)]
struct Recording {
    samples: Vec<f32>,
    channels: usize,
    rate: u32,
}

impl Recording {
    /// The decoder trims the encoder's delay and padding, so the recording
    /// loops with no gap.
    fn decode(mp3: &[u8]) -> Self {
        let decoded = nanomp3::decode_all::<f32>(mp3);
        let channels = decoded
            .channels
            .map_or(1, |channels| usize::from(channels.num()));
        Self {
            samples: decoded.samples,
            channels,
            rate: decoded.sample_rate,
        }
    }

    fn len(&self) -> usize {
        self.samples.len() / self.channels
    }

    fn stereo(&self, frame: usize) -> [f32; 2] {
        let first = frame * self.channels;
        [self.samples[first], self.samples[first + self.channels - 1]]
    }
}

/// An mp3 in the binary, and its recording once a cue has asked for it. A
/// decoded recording takes up to 17 MB, so a scene that never runs costs
/// nothing.
#[derive(Debug)]
struct Track {
    mp3: &'static [u8],
    /// What brings the recording to the loudness of the fire. The tide and
    /// the wind take their gains from their scenes.
    gain: f32,
    recording: Mutex<Weak<Recording>>,
}

impl Track {
    const fn new(mp3: &'static [u8], gain: f32) -> Self {
        Self {
            mp3,
            gain,
            recording: Mutex::new(Weak::new()),
        }
    }

    fn load(&self) -> Arc<Recording> {
        let mut cached = self.recording.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(recording) = cached.upgrade() {
            return recording;
        }
        let recording = Arc::new(Recording::decode(self.mp3));
        *cached = Arc::downgrade(&recording);
        recording
    }

    fn cached(&self) -> Option<Arc<Recording>> {
        self.recording.try_lock().ok()?.upgrade()
    }
}

#[derive(Debug)]
struct Recordings {
    main: Arc<Recording>,
    // Keep thunder or foghorn ready for as long as its weather bed plays.
    _overlay: Option<Arc<Recording>>,
}

impl Recordings {
    fn load(cue: Cue) -> Self {
        let (main, overlay) = tracks(cue);
        Self {
            main: main.load(),
            _overlay: overlay.map(Track::load),
        }
    }

    fn cached(cue: Cue) -> Option<Self> {
        let (main, overlay) = tracks(cue);
        Some(Self {
            main: main.cached()?,
            _overlay: match overlay {
                Some(track) => Some(track.cached()?),
                None => None,
            },
        })
    }
}

static TYPING: Track = Track::new(include_bytes!("../sounds/typing.mp3"), 1.0);
static FIRE: Track = Track::new(include_bytes!("../sounds/fire.mp3"), 1.0);
static RIVER: Track = Track::new(include_bytes!("../sounds/river.mp3"), 1.0);
static TIDE: Track = Track::new(include_bytes!("../sounds/tide.mp3"), 1.0);
// At full gain, the ink and the aquarium play over the level of the others.
static INK: Track = Track::new(include_bytes!("../sounds/ink.mp3"), 0.6);
static AQUARIUM: Track = Track::new(include_bytes!("../sounds/aquarium.mp3"), 0.4);
static EMBERS: Track = Track::new(include_bytes!("../sounds/embers.mp3"), 1.2);
static CONSTELLATIONS: Track = Track::new(include_bytes!("../sounds/constellations.mp3"), 2.2);
static BONSAI: Track = Track::new(include_bytes!("../sounds/bonsai.mp3"), 2.8);
static MURMURATION: Track = Track::new(include_bytes!("../sounds/murmuration.mp3"), 1.0);
static CITY: Track = Track::new(include_bytes!("../sounds/city.mp3"), 1.0);
static DRIVE: Track = Track::new(include_bytes!("../sounds/drive.mp3"), 1.2);
static STUDY: Track = Track::new(include_bytes!("../sounds/study.mp3"), 0.86);
static HOURGLASS: Track = Track::new(include_bytes!("../sounds/hourglass.mp3"), 5.7);
static MATRIX: Track = Track::new(include_bytes!("../sounds/matrix.mp3"), 6.6);
static PIPES: Track = Track::new(include_bytes!("../sounds/pipes.mp3"), 0.26);
static LIFE: Track = Track::new(include_bytes!("../sounds/life.mp3"), 0.38);
static NOISE: Track = Track::new(include_bytes!("../sounds/noise.mp3"), 0.17);
static SOLAR: Track = Track::new(include_bytes!("../sounds/solar.mp3"), 0.11);
// The meadow and the cave of the fog were recorded more than 30 dB under
// the storm and the wind of the snow.
static CLEAR_DAY: Track = Track::new(include_bytes!("../sounds/clear_day.mp3"), 8.8);
static CLEAR_NIGHT: Track = Track::new(include_bytes!("../sounds/clear_night.mp3"), 2.0);
static CLOUD: Track = Track::new(include_bytes!("../sounds/cloud.mp3"), 4.6);
static RAIN: Track = Track::new(include_bytes!("../sounds/rain.mp3"), 0.56);
static SNOW: Track = Track::new(include_bytes!("../sounds/snow.mp3"), 0.2);
static STORM: Track = Track::new(include_bytes!("../sounds/storm.mp3"), 0.2);
static THUNDER: Track = Track::new(include_bytes!("../sounds/thunder.mp3"), 0.5);
static FOG: Track = Track::new(include_bytes!("../sounds/fog.mp3"), 5.4);
// The horn is far off, so it plays under the level of the others.
static FOGHORN: Track = Track::new(include_bytes!("../sounds/foghorn.mp3"), 0.15);
static WIND: Track = Track::new(include_bytes!("../sounds/wind.mp3"), 1.0);

/// The recording of `cue`, and the recording of the shot that sounds over
/// it. The two decode together, so the first roll of thunder in a storm is
/// not lost to its decode.
fn tracks(cue: Cue) -> (&'static Track, Option<&'static Track>) {
    match cue {
        Cue::Typing => (&TYPING, None),
        Cue::Fire => (&FIRE, None),
        Cue::River => (&RIVER, None),
        Cue::Tide { .. } => (&TIDE, None),
        Cue::Ink => (&INK, None),
        Cue::Aquarium => (&AQUARIUM, None),
        Cue::Embers => (&EMBERS, None),
        Cue::Constellations => (&CONSTELLATIONS, None),
        Cue::Bonsai => (&BONSAI, None),
        Cue::Murmuration => (&MURMURATION, None),
        Cue::City => (&CITY, None),
        Cue::Drive => (&DRIVE, None),
        Cue::Study => (&STUDY, None),
        Cue::Hourglass => (&HOURGLASS, None),
        Cue::Matrix => (&MATRIX, None),
        Cue::Pipes => (&PIPES, None),
        Cue::Life => (&LIFE, None),
        Cue::Noise => (&NOISE, None),
        Cue::Solar => (&SOLAR, None),
        Cue::ClearDay => (&CLEAR_DAY, None),
        Cue::ClearNight => (&CLEAR_NIGHT, None),
        Cue::Cloud => (&CLOUD, None),
        Cue::Rain => (&RAIN, None),
        Cue::Snow => (&SNOW, None),
        Cue::Storm => (&STORM, Some(&THUNDER)),
        Cue::Thunder => (&THUNDER, None),
        Cue::Fog => (&FOG, Some(&FOGHORN)),
        Cue::Foghorn => (&FOGHORN, None),
        Cue::Wind { .. } => (&WIND, None),
    }
}

/// The cues whose bed plays at one gain, with no swell or gust to follow
/// and no shot over it.
const STEADY: [Cue; 23] = [
    Cue::Typing,
    Cue::Fire,
    Cue::River,
    Cue::Ink,
    Cue::Aquarium,
    Cue::Embers,
    Cue::Constellations,
    Cue::Bonsai,
    Cue::Murmuration,
    Cue::City,
    Cue::Drive,
    Cue::Study,
    Cue::Hourglass,
    Cue::Matrix,
    Cue::Pipes,
    Cue::Life,
    Cue::Noise,
    Cue::Solar,
    Cue::ClearDay,
    Cue::ClearNight,
    Cue::Cloud,
    Cue::Rain,
    Cue::Snow,
];

/// Seconds a cue can go unasked before its decode belongs to a scene that
/// is gone. A scene sends its cue on each tick it plays.
const STALE: f32 = HOLD + FADE_OUT;

/// The decodes that the scenes in view still ask for. Each result waits
/// for its own cue, so two scenes that start together both get theirs.
struct Preparation {
    /// Cues that wait for a decode, with the last time each was asked for.
    wanted: Vec<(Cue, Instant)>,
    /// The cue whose decode runs now. It cannot go stale, because a decode
    /// that started finishes.
    decoding: Option<Cue>,
    /// Decoded recordings that no cue has taken yet.
    ready: Vec<(Cue, Recordings, Instant)>,
    running: bool,
}

static PREPARATION: Mutex<Preparation> = Mutex::new(Preparation {
    wanted: Vec::new(),
    decoding: None,
    ready: Vec::new(),
    running: false,
});

impl Preparation {
    fn lock() -> MutexGuard<'static, Self> {
        PREPARATION.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn forget_stale(&mut self) {
        let asked = |at: &Instant| at.elapsed().as_secs_f32() <= STALE;
        self.wanted.retain(|(_, at)| asked(at));
        self.ready.retain(|(_, _, at)| asked(at));
    }
}

fn same_track(one: Cue, other: Cue) -> bool {
    std::ptr::eq(tracks(one).0, tracks(other).0)
}

/// Says if `wanted` decodes the recording of `cue`, as the storm does for
/// its thunder.
fn covers(wanted: Cue, cue: Cue) -> bool {
    let (main, overlay) = tracks(wanted);
    let track = tracks(cue).0;
    std::ptr::eq(main, track) || overlay.is_some_and(|shot| std::ptr::eq(shot, track))
}

/// Says if the recordings of `cue` are decoded, so the cue plays with no
/// wait.
pub fn decoded(cue: Cue) -> bool {
    Recordings::cached(cue).is_some()
}

/// Asks for the recordings of `cue` on a thread of its own, and returns at
/// once. A thread that does not start leaves the next call to try again.
pub fn prepare(cue: Cue) {
    if decoded(cue) {
        return;
    }
    let mut state = Preparation::lock();
    state.forget_stale();
    let now = Instant::now();
    if let Some((_, _, at)) = state
        .ready
        .iter_mut()
        .find(|(held, ..)| same_track(*held, cue))
    {
        *at = now;
        return;
    }
    if state.decoding.is_some_and(|decoding| covers(decoding, cue)) {
        return;
    }
    match state
        .wanted
        .iter_mut()
        .find(|(wanted, _)| covers(*wanted, cue))
    {
        Some((_, at)) => *at = now,
        None => state.wanted.push((cue, now)),
    }
    if !state.running {
        state.running = thread::Builder::new()
            .name("sound".into())
            .spawn(decode_wanted)
            .is_ok();
    }
}

/// Decodes the last cue asked for first, so the scene that came into view
/// last sounds first.
fn decode_wanted() {
    let mut state = Preparation::lock();
    while let Some((cue, _)) = state.wanted.pop() {
        state.decoding = Some(cue);
        drop(state);
        let recordings = Recordings::load(cue);
        state = Preparation::lock();
        state.decoding = None;
        state.ready.push((cue, recordings, Instant::now()));
    }
    state.running = false;
}

fn ready(cue: Cue) -> Option<Recordings> {
    let mut state = Preparation::lock();
    state.forget_stale();
    if let Some(place) = state
        .ready
        .iter()
        .position(|(held, ..)| same_track(*held, cue))
    {
        return Some(state.ready.swap_remove(place).1);
    }
    let recordings = Recordings::cached(cue)?;
    state.wanted.retain(|(wanted, _)| !same_track(*wanted, cue));
    Some(recordings)
}

/// A recording that loops while its cue keeps coming, and fades out when
/// the cue stops. It keeps its place while silent, so it goes on where it
/// left off. It is silent until its recording is decoded, and it never
/// decodes in `frame`, which runs on the audio thread.
#[derive(Debug)]
struct Bed {
    recordings: Option<Recordings>,
    track: &'static Track,
    /// The place in the recording, in its frames.
    place: f64,
    /// Output frames a second.
    rate: f64,
    level: f32,
    rise: f32,
    fall: f32,
    /// Output frames left before the bed fades out.
    held: u32,
    hold: u32,
}

impl Bed {
    fn new(track: &'static Track, rate: f32) -> Self {
        Self {
            track,
            recordings: None,
            place: 0.0,
            rate: f64::from(rate),
            level: 0.0,
            rise: 1.0 / (FADE_IN * rate),
            fall: 1.0 / (FADE_OUT * rate),
            held: 0,
            hold: (HOLD * rate) as u32,
        }
    }

    fn cue(&mut self, recordings: Recordings) {
        self.recordings = Some(recordings);
        self.held = self.hold;
    }

    fn silence(&mut self) {
        self.held = 0;
        self.level = 0.0;
        self.recordings = None;
    }

    fn frame(&mut self) -> [f32; 2] {
        if self.held > 0 {
            self.held -= 1;
            self.level = (self.level + self.rise).min(1.0);
        } else {
            self.level = (self.level - self.fall).max(0.0);
        }
        if self.level == 0.0 {
            self.recordings = None;
            return [0.0; 2];
        }
        let Some(recordings) = &self.recordings else {
            return [0.0; 2];
        };
        let recording = &recordings.main;
        let frames = recording.len();
        if frames == 0 {
            return [0.0; 2];
        }
        let step = f64::from(recording.rate) / self.rate;
        let index = self.place as usize;
        let share = (self.place - index as f64) as f32;
        let (now, next) = (
            recording.stereo(index),
            recording.stereo((index + 1) % frames),
        );
        self.place = (self.place + step) % frames as f64;
        let gain = self.level * self.track.gain;
        [0, 1].map(|c| (now[c] + (next[c] - now[c]) * share) * gain)
    }
}

/// A recording that plays through once on each cue, such as the thunder of
/// a bolt. Cues close together overlap, each in a voice of its own. A cue
/// that finds every voice in use is dropped, so no roll that sounds is cut.
/// Like a bed, it is silent until its recording is decoded.
#[derive(Debug)]
struct Shot {
    recording: Option<Arc<Recording>>,
    track: &'static Track,
    /// The place of each voice that sounds, in the recording's frames.
    voices: [Option<f64>; VOICES],
    /// Output frames a second.
    rate: f64,
    /// Seconds of the fade in and of the fade out.
    edges: (f64, f64),
}

impl Shot {
    fn new(track: &'static Track, rate: f32, edges: (f32, f32)) -> Self {
        Self {
            track,
            recording: None,
            voices: [None; VOICES],
            rate: f64::from(rate),
            edges: (f64::from(edges.0), f64::from(edges.1)),
        }
    }

    fn cue(&mut self, recording: Arc<Recording>) {
        self.recording = Some(recording);
        if let Some(free) = self.voices.iter_mut().find(|voice| voice.is_none()) {
            *free = Some(0.0);
        }
    }

    fn silence(&mut self) {
        self.voices = [None; VOICES];
        self.recording = None;
    }

    fn frame(&mut self) -> [f32; 2] {
        let mut sum = [0.0; 2];
        let Some(recording) = &self.recording else {
            return sum;
        };
        let frames = recording.len();
        let rate = f64::from(recording.rate);
        for voice in &mut self.voices {
            let Some(place) = *voice else {
                continue;
            };
            let index = place as usize;
            if index + 1 >= frames {
                *voice = None;
                continue;
            }
            let left = (frames - 1) as f64 - place;
            let edge = (place / (self.edges.0 * rate))
                .min(left / (self.edges.1 * rate))
                .min(1.0);
            let share = (place - index as f64) as f32;
            let (now, next) = (recording.stereo(index), recording.stereo(index + 1));
            let gain = edge as f32 * self.track.gain;
            sum = [0, 1].map(|c| sum[c] + (now[c] + (next[c] - now[c]) * share) * gain);
            *voice = Some(place + rate / self.rate);
        }
        if self.voices.iter().all(Option::is_none) {
            self.recording = None;
        }
        sum
    }
}

/// The gain of a recording that follows a value from a scene, and glides to
/// it because the value changes only on a tick.
#[derive(Debug)]
struct Swell {
    now: f32,
    target: f32,
    glide: f32,
    /// The gains at a value of 0 and at a value of 1.
    gains: (f32, f32),
}

impl Swell {
    fn new(rate: f32, gains: (f32, f32)) -> Self {
        Self {
            now: 0.0,
            target: 0.0,
            glide: 1.0 / (SWELL_GLIDE * rate),
            gains,
        }
    }

    fn gain(&mut self) -> f32 {
        self.now += (self.target - self.now) * self.glide;
        self.gains.0 + (self.gains.1 - self.gains.0) * self.now
    }
}

/// Turns cues into stereo frames at one rate. It holds no device, so a
/// test renders it offline.
#[derive(Debug)]
pub struct Mixer {
    /// One bed for each cue of `STEADY`, in its order.
    steady: [Bed; STEADY.len()],
    tide: Bed,
    swell: Swell,
    storm: Bed,
    thunder: Shot,
    fog: Bed,
    foghorn: Shot,
    wind: Bed,
    gust: Swell,
    on: bool,
    gain: f32,
}

impl Mixer {
    pub fn new(rate: u32) -> Self {
        let rate = rate as f32;
        Self {
            steady: STEADY.map(|cue| Bed::new(tracks(cue).0, rate)),
            tide: Bed::new(&TIDE, rate),
            swell: Swell::new(rate, (SWELL_QUIET, SWELL_LOUD)),
            storm: Bed::new(&STORM, rate),
            thunder: Shot::new(&THUNDER, rate, THUNDER_EDGES),
            fog: Bed::new(&FOG, rate),
            foghorn: Shot::new(&FOGHORN, rate, FOGHORN_EDGES),
            wind: Bed::new(&WIND, rate),
            gust: Swell::new(rate, (GUST_QUIET, GUST_LOUD)),
            on: true,
            gain: Volume::FULL.gain(),
        }
    }

    /// A cue that arrives while the mixer is off is dropped, so it does
    /// not play late when the sound comes back. The first cue of a
    /// recording decodes it and waits for it, unless `prepare` did so before.
    pub fn play(&mut self, cue: Cue) {
        if !self.on {
            return;
        }
        let recordings = ready(cue).unwrap_or_else(|| Recordings::load(cue));
        self.play_ready(cue, recordings);
    }

    fn play_ready(&mut self, cue: Cue, recordings: Recordings) {
        match cue {
            Cue::Tide { swell } => {
                self.tide.cue(recordings);
                self.swell.target = swell;
            }
            Cue::Storm => self.storm.cue(recordings),
            Cue::Thunder => self.thunder.cue(recordings.main),
            Cue::Fog => self.fog.cue(recordings),
            Cue::Foghorn => self.foghorn.cue(recordings.main),
            Cue::Wind { gust } => {
                self.wind.cue(recordings);
                self.gust.target = gust;
            }
            steady => {
                if let Some(index) = STEADY.iter().position(|cue| *cue == steady) {
                    self.steady[index].cue(recordings);
                }
            }
        }
    }

    pub fn set_on(&mut self, on: bool) {
        self.on = on;
        if !on {
            let others = [
                &mut self.tide,
                &mut self.storm,
                &mut self.fog,
                &mut self.wind,
            ];
            for bed in self.steady.iter_mut().chain(others) {
                bed.silence();
            }
            self.thunder.silence();
            self.foghorn.silence();
        }
    }

    pub fn set_volume(&mut self, volume: Volume) {
        self.gain = volume.gain();
    }

    /// Fills `out` with interleaved left and right samples.
    pub fn render(&mut self, out: &mut [f32]) {
        for frame in out.as_chunks_mut::<2>().0 {
            *frame = self.frame();
        }
    }

    /// A shot plays only as loud as the bed of its weather, so the thunder
    /// fades out with its storm and the foghorn with its fog.
    pub fn frame(&mut self) -> [f32; 2] {
        let (swell, gust) = (self.swell.gain(), self.gust.gain());
        let (storm, fog) = (self.storm.frame(), self.fog.frame());
        let (stormy, foggy) = (self.storm.level, self.fog.level);
        let others = [
            self.tide.frame().map(|sample| sample * swell),
            storm,
            self.thunder.frame().map(|sample| sample * stormy),
            fog,
            self.foghorn.frame().map(|sample| sample * foggy),
            self.wind.frame().map(|sample| sample * gust),
        ];
        let mut sum = [0.0; 2];
        for part in self.steady.iter_mut().map(Bed::frame).chain(others) {
            sum[0] += part[0];
            sum[1] += part[1];
        }
        sum.map(|sample| sample * self.gain)
    }
}

pub use speaker::Speaker;
#[cfg(target_os = "macos")]
pub use speaker::stops_the_sound;

/// The mixer on the audio thread of the default output. Cues reach it
/// through a channel whose receiver takes no lock, so the audio thread
/// never waits for the draw loop.
#[cfg(target_os = "macos")]
mod speaker {
    use std::sync::Arc;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::time::Instant;

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    use super::{Cue, Mixer, Preparation, Recording, Recordings, STALE, Volume, prepare, ready};

    enum Message {
        Cue(Cue, Recordings),
        On,
        Mute(Sender<()>),
        Volume(Volume),
    }

    /// A glitch passes, and macOS moves the stream to a new default device
    /// by itself. Every other error leaves the stream silent.
    pub fn stops_the_sound(kind: cpal::ErrorKind) -> bool {
        !matches!(kind, cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged)
    }

    pub struct Speaker {
        send: Sender<Message>,
        errors: Receiver<String>,
        on: bool,
        muted: Option<Receiver<()>>,
        volume: Volume,
        stream: cpal::Stream,
        last_cue: Instant,
        retained: Vec<Arc<Recording>>,
    }

    impl std::fmt::Debug for Speaker {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Speaker")
                .field("on", &self.on)
                .finish_non_exhaustive()
        }
    }

    impl Speaker {
        pub fn open(on: bool, volume: Volume) -> Result<Self, String> {
            let device = cpal::default_host()
                .default_output_device()
                .ok_or("no output device")?;
            let supported = device.default_output_config().map_err(|e| e.to_string())?;
            if supported.sample_format() != cpal::SampleFormat::F32 {
                return Err(format!(
                    "the output takes {} samples, not f32",
                    supported.sample_format()
                ));
            }
            let config = supported.config();
            let channels = usize::from(config.channels);
            let mut mixer = Mixer::new(config.sample_rate);
            mixer.set_on(on);
            mixer.set_volume(volume);
            let (send, receive) = mpsc::channel();
            let (failed, errors) = mpsc::channel();
            let stream = device
                .build_output_stream(
                    config,
                    move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                        while let Ok(message) = receive.try_recv() {
                            match message {
                                Message::Cue(cue, recordings) => mixer.play_ready(cue, recordings),
                                Message::On => mixer.set_on(true),
                                Message::Mute(done) => {
                                    mixer.set_on(false);
                                    let _ = done.send(());
                                }
                                Message::Volume(volume) => mixer.set_volume(volume),
                            }
                        }
                        for frame in data.chunks_mut(channels) {
                            let [left, right] = mixer.frame();
                            match frame {
                                [mono] => *mono = (left + right) / 2.0,
                                [l, r, rest @ ..] => {
                                    (*l, *r) = (left, right);
                                    rest.fill(0.0);
                                }
                                [] => {}
                            }
                        }
                    },
                    move |e: cpal::Error| {
                        if stops_the_sound(e.kind()) {
                            let _ = failed.send(e.to_string());
                        }
                    },
                    None,
                )
                .map_err(|e| e.to_string())?;
            let speaker = Self {
                send,
                errors,
                on,
                muted: None,
                volume,
                stream,
                last_cue: Instant::now(),
                retained: Vec::new(),
            };
            speaker.run()?;
            Ok(speaker)
        }

        /// The stream reads no cue while the sound is off, so none is sent
        /// then and the channel does not grow. A send fails only when the
        /// audio thread has ended, and the error that ended it arrives
        /// through `take_error`. A cue whose recording is not decoded yet
        /// starts the decode and is dropped, so the audio thread never
        /// decodes.
        pub fn play(&mut self, cues: impl IntoIterator<Item = Cue>) {
            // Keep the last owner on the control thread so freeing PCM never stalls a callback.
            self.retained.retain(|clip| Arc::strong_count(clip) > 1);
            if !self.on || self.last_cue.elapsed().as_secs_f32() > STALE {
                let mut state = Preparation::lock();
                state.wanted.clear();
                state.ready.clear();
            }
            if !self.on {
                return;
            }
            for cue in cues {
                self.last_cue = Instant::now();
                if let Some(recordings) = ready(cue) {
                    for clip in std::iter::once(&recordings.main).chain(&recordings._overlay) {
                        if !self.retained.iter().any(|held| Arc::ptr_eq(held, clip)) {
                            self.retained.push(Arc::clone(clip));
                        }
                    }
                    let _ = self.send.send(Message::Cue(cue, recordings));
                } else {
                    prepare(cue);
                }
            }
        }

        pub fn set_on(&mut self, on: bool) -> Result<(), String> {
            if on != self.on {
                self.on = on;
                if on {
                    self.muted = None;
                    let _ = self.send.send(Message::On);
                    return self.run();
                }
                let (done, muted) = mpsc::channel();
                let _ = self.send.send(Message::Mute(done));
                self.muted = Some(muted);
            }
            if self
                .muted
                .as_ref()
                .is_some_and(|done| done.try_recv().is_ok())
            {
                self.muted = None;
                return self.run();
            }
            Ok(())
        }

        pub fn set_volume(&mut self, volume: Volume) {
            if volume != self.volume {
                self.volume = volume;
                let _ = self.send.send(Message::Volume(volume));
            }
        }

        /// The stream stops while the sound is off, so a muted hearth
        /// keeps the audio device idle.
        fn run(&self) -> Result<(), String> {
            if self.on {
                self.stream.play().map_err(|e| e.to_string())
            } else {
                self.stream.pause().map_err(|e| e.to_string())
            }
        }

        /// Why the sound stopped while it played, such as a device that
        /// went away.
        pub fn take_error(&self) -> Option<String> {
            self.errors.try_recv().ok()
        }
    }
}

/// Off macOS there is no speaker: `cpal` on Linux links the ALSA library,
/// and the release links its Linux builds with zig, which has no copy of it.
#[cfg(not(target_os = "macos"))]
mod speaker {
    use super::{Cue, Volume};

    #[derive(Debug)]
    pub struct Speaker;

    impl Speaker {
        pub fn open(_on: bool, _volume: Volume) -> Result<Self, String> {
            Err("sound plays on macOS only".to_string())
        }

        pub fn play(&self, _cues: impl IntoIterator<Item = Cue>) {}

        pub fn set_on(&mut self, _on: bool) -> Result<(), String> {
            Ok(())
        }

        pub fn set_volume(&mut self, _volume: Volume) {}

        pub fn take_error(&self) -> Option<String> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Cue, Recordings, prepare, ready};

    /// Two scenes that start together both get their recordings.
    /// Given: the river and the fire, neither decoded, cued in every frame.
    /// When: each frame takes the recordings that are ready and prepares the rest.
    /// Then: both recordings become ready.
    /// Why it matters: a split shows two scenes at once, and a decode that
    /// the other cue throws away leaves both scenes silent.
    #[test]
    fn two_scenes_that_start_together_both_get_their_recordings() {
        // Given:
        let cues = [Cue::River, Cue::Fire];
        let mut held: Vec<(Cue, Recordings)> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);

        // When:
        while held.len() < cues.len() && Instant::now() < deadline {
            for cue in cues {
                match ready(cue) {
                    Some(recordings) if !held.iter().any(|(got, _)| *got == cue) => {
                        held.push((cue, recordings));
                    }
                    Some(_) => {}
                    None => prepare(cue),
                }
            }
            std::thread::sleep(Duration::from_millis(33));
        }

        // Then:
        let got: Vec<Cue> = held.iter().map(|(cue, _)| *cue).collect();
        assert_eq!(got.len(), cues.len(), "ready after 10 s: {got:?}");
    }
}
