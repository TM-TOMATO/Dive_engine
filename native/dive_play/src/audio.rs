//! Speakers (M3-3): mixes the synthesizer's rendered sounds and music into the default output
//! device with cpal. Display only, like drawing: the window plays a sound when an event it already
//! got has one. No device, or a device that fails, means silence and a notice, never a stop.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};

use crate::look::Look;
use crate::synth;

/// One playing sound: its samples, where it is (a fraction, for pitch), how fast and how loud.
struct Voice {
    s: Arc<Vec<f32>>,
    pos: f64,
    step: f64,
    vol: f32,
    /// it started in the game's own pause, and is heard in it
    in_pause: bool,
}

impl Voice {
    fn new(s: Arc<Vec<f32>>, vol: f32, pitch: f32) -> Voice {
        Voice { s, pos: 0.0, step: pitch.clamp(0.25, 4.0) as f64, vol: vol.clamp(0.0, 2.0), in_pause: false }
    }

    /// Adds this voice to `out`; false when it has ended (never, when looping).
    fn add(&mut self, out: &mut [f32], looping: bool) -> bool {
        let n = self.s.len();
        if n == 0 {
            return false;
        }
        for o in out.iter_mut() {
            if self.pos >= n as f64 {
                if !looping {
                    return false;
                }
                self.pos %= n as f64;
            }
            let (a, f) = (self.pos as usize, (self.pos - self.pos.floor()) as f32);
            let x0 = self.s[a];
            let x1 = if a + 1 < n { self.s[a + 1] } else if looping { self.s[0] } else { 0.0 };
            *o += (x0 + (x1 - x0) * f) * self.vol;
            self.pos += self.step;
        }
        looping || self.pos < n as f64
    }
}

/// What the output callback reads. Kept small so the lock is short.
pub struct Mixer {
    voices: Vec<Voice>,
    /// looping sounds the game's sound hook holds, by its id
    holds: Vec<(String, Voice)>,
    music: Option<(Voice, bool)>,
    /// the hook's music volume (1.0 = as look.json says); approached smoothly, without clicks
    music_gain: f32,
    music_now: f32,
    /// all of it waits
    pub paused: bool,
    /// the game's own pause: the music, the held sounds and what sounded before it wait
    waiting: bool,
    pub muted: bool,
    /// the player's volume for everything, 0..=1
    pub volume: f32,
}

impl Default for Mixer {
    fn default() -> Self {
        Mixer { voices: Vec::new(), holds: Vec::new(), music: None, music_gain: 1.0, music_now: 1.0, paused: false, waiting: false, muted: false, volume: 1.0 }
    }
}

pub const MAX_VOICES: usize = 16;
pub const MAX_HOLDS: usize = 8;

impl Mixer {
    /// The next `n` mono samples, summed and softly limited.
    pub fn fill(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        if self.paused {
            return;
        }
        let waiting = self.waiting;
        self.voices.retain_mut(|v| (waiting && !v.in_pause) || v.add(out, false));
        for (_, v) in self.holds.iter_mut().filter(|_| !waiting) {
            v.add(out, true);
        }
        if let Some((v, looping)) = self.music.as_mut().filter(|_| !waiting) {
            // the music in its own buffer, so its gain can glide
            let mut m = vec![0.0f32; out.len()];
            v.add(&mut m, *looping); // (nothing, once a song that does not loop is over)
            for (o, x) in out.iter_mut().zip(&m) {
                self.music_now += (self.music_gain - self.music_now) * 0.0005;
                *o += x * self.music_now;
            }
        }
        let gain = if self.muted { 0.0 } else { self.volume };
        for o in out.iter_mut() {
            *o = (*o * gain).tanh(); // many sounds at once stay inside -1..1 without clicks
        }
    }

    /// `all`: everything waits (the tools' stop, an open report: no ticks run). `game`: the game's own
    /// pause. Its ticks go on and may bring sounds (an order given in it): those are heard.
    pub fn hold(&mut self, all: bool, game: bool) {
        if game && !self.waiting {
            for v in &mut self.voices {
                v.in_pause = false; // (it begins: what sounds now is from before)
            }
        }
        (self.paused, self.waiting) = (all, game);
    }

    pub fn start(&mut self, s: Arc<Vec<f32>>) {
        self.start_with(s, 1.0, 1.0);
    }

    pub fn start_with(&mut self, s: Arc<Vec<f32>>, vol: f32, pitch: f32) {
        if self.voices.len() >= MAX_VOICES {
            self.voices.remove(0);
        }
        self.voices.push(Voice { in_pause: self.waiting, ..Voice::new(s, vol, pitch) });
    }

    /// The held sounds are exactly these now: new ids start, known ones follow, the rest stop.
    pub fn set_holds(&mut self, mut want: Vec<(String, Arc<Vec<f32>>, f32, f32)>) {
        want.truncate(MAX_HOLDS);
        self.holds.retain(|(id, _)| want.iter().any(|w| &w.0 == id));
        for (id, s, vol, pitch) in want.into_iter().take(MAX_HOLDS) {
            match self.holds.iter_mut().find(|(i, _)| *i == id) {
                Some((_, v)) => {
                    v.vol = vol.clamp(0.0, 2.0);
                    v.step = pitch.clamp(0.25, 4.0) as f64;
                    if !Arc::ptr_eq(&v.s, &s) {
                        *v = Voice::new(s, vol, pitch);
                    }
                }
                None => self.holds.push((id, Voice::new(s, vol, pitch))),
            }
        }
    }

    pub fn set_music(&mut self, m: Option<(Arc<Vec<f32>>, bool)>) {
        self.music = m.map(|(s, l)| (Voice::new(s, 1.0, 1.0), l));
    }

    pub fn set_music_gain(&mut self, g: f32) {
        self.music_gain = g.clamp(0.0, 2.0);
    }

    /// A level starts: the music from its beginning, as loud as look.json says, and nothing left
    /// of the play before.
    pub fn begin(&mut self) {
        self.voices.clear();
        self.holds.clear();
        (self.music_gain, self.music_now) = (1.0, 1.0);
        if let Some((v, _)) = &mut self.music {
            v.pos = 0.0;
        }
    }
}

pub struct Audio {
    /// (None: nobody hears it, a test does)
    _stream: Option<cpal::Stream>,
    pub mixer: Arc<Mutex<Mixer>>,
    rate: f32,
    sounds: HashMap<String, Arc<Vec<f32>>>,
    /// the music as last set (Debug text), to keep playing on a look reload that did not change it
    music_src: String,
}

impl Audio {
    /// The default output device, or why there is none.
    pub fn open() -> Result<Audio, String> {
        let device = cpal::default_host().default_output_device().ok_or("no sound output device")?;
        let config = device.default_output_config().map_err(|e| format!("sound device: {e}"))?;
        let rate = config.sample_rate() as f32;
        let mixer = Arc::new(Mutex::new(Mixer::default()));
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&device, config.into(), mixer.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&device, config.into(), mixer.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, config.into(), mixer.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&device, config.into(), mixer.clone()),
            f => return Err(format!("sound device: sample format {f} is not supported")),
        }?;
        stream.play().map_err(|e| format!("sound device: {e}"))?;
        Ok(Audio { _stream: Some(stream), mixer, rate, sounds: HashMap::new(), music_src: String::new() })
    }

    /// Without a device: a test reads the mixer.
    #[cfg(test)]
    pub fn silent() -> Audio {
        Audio { _stream: None, mixer: Default::default(), rate: 8000.0, sounds: HashMap::new(), music_src: String::new() }
    }

    /// Renders the look's sounds (files are read from `dir`, the game folder); restarts the music
    /// only if it changed. Returns what could not be loaded (those sounds stay silent).
    pub fn set_look(&mut self, look: &Look, dir: &std::path::Path) -> Vec<String> {
        let mut errors = Vec::new();
        self.sounds.clear();
        for (k, s) in &look.sounds {
            let samples = match &s.file {
                Some(f) => crate::audiofile::load(&dir.join(f), self.rate, s.gain, synth::MAX_SECS * 3.0),
                None => Ok(synth::render(s, self.rate)),
            };
            match samples {
                Ok(v) => {
                    self.sounds.insert(k.clone(), Arc::new(v));
                }
                Err(e) => errors.push(format!("sounds.{k}: {e}")),
            }
        }
        // (a file put in place of another by the same name is another song)
        let made = look.music.as_ref().and_then(|m| m.file.as_ref()).and_then(|f| std::fs::metadata(dir.join(f)).and_then(|m| m.modified()).ok());
        let src = format!("{:?} {made:?}", look.music);
        if src != self.music_src {
            let m = look.music.as_ref().and_then(|m| {
                let samples = match &m.file {
                    Some(f) => crate::audiofile::load(&dir.join(f), self.rate, m.gain, synth::MAX_MUSIC_SECS),
                    None => Ok(synth::render_music(m, self.rate)),
                };
                match samples {
                    Ok(v) => Some((Arc::new(v), m.looping)),
                    Err(e) => {
                        errors.push(format!("music: {e}"));
                        None
                    }
                }
            });
            // a file that did not load is tried again at the next reload (it may be fixed by then)
            self.music_src = if m.is_none() && look.music.is_some() { String::new() } else { src };
            self.mixer.lock().unwrap().set_music(m);
        }
        errors
    }

    /// What the game's sound hook asked for (dive_core::sound): one shots, held sounds, the music
    /// volume. Unknown names are returned.
    pub fn apply(&self, ops: &serde_json::Value) -> Vec<String> {
        let (mut holds, mut unknown) = (Vec::new(), Vec::new());
        let mut m = self.mixer.lock().unwrap();
        for o in ops.as_array().into_iter().flatten() {
            let f = |k: &str, d: f32| o[k].as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(d);
            let name = o["name"].as_str().unwrap_or("");
            match (o["op"].as_str(), self.sounds.get(name)) {
                (Some("music"), _) => m.set_music_gain(f("volume", 1.0)),
                (Some("play"), Some(s)) => m.start_with(s.clone(), f("volume", 1.0), f("pitch", 1.0)),
                (Some("hold"), Some(s)) => holds.push((o["id"].as_str().unwrap_or(name).to_string(), s.clone(), f("volume", 1.0), f("pitch", 1.0))),
                (Some("play" | "hold"), None) => unknown.push(name.to_string()),
                _ => {}
            }
        }
        m.set_holds(holds);
        unknown
    }

    pub fn play(&self, name: &str) {
        if let Some(s) = self.sounds.get(name) {
            self.mixer.lock().unwrap().start(s.clone());
        }
    }

    /// What waits now (see Mixer::hold).
    pub fn set_paused(&self, all: bool, game: bool) {
        self.mixer.lock().unwrap().hold(all, game);
    }

    /// The player's volume for everything, 0..=1.
    pub fn set_volume(&self, v: f32) {
        self.mixer.lock().unwrap().volume = v.clamp(0.0, 1.0);
    }

    pub fn toggle_mute(&self) -> bool {
        let mut m = self.mixer.lock().unwrap();
        m.muted = !m.muted;
        m.muted
    }
}

fn build<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: cpal::StreamConfig, mixer: Arc<Mutex<Mixer>>)
    -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    let mut mono: Vec<f32> = Vec::new();
    device.build_output_stream(config, move |data: &mut [T], _| {
        let frames = data.len() / channels.max(1);
        mono.resize(frames, 0.0);
        match mixer.try_lock() {
            Ok(mut m) => m.fill(&mut mono),
            Err(_) => mono.fill(0.0), // never wait in the sound thread
        }
        for (frame, v) in data.chunks_mut(channels.max(1)).zip(&mono) {
            let s = T::from_sample(*v);
            frame.fill(s);
        }
    }, |e| eprintln!("sound: {e}"), None).map_err(|e| format!("sound device: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mixer_adds_voices_loops_music_and_pauses() {
        let mut m = Mixer::default();
        m.start(Arc::new(vec![0.5; 3]));
        m.start(Arc::new(vec![0.25; 5]));
        m.set_music(Some((Arc::new(vec![0.1, 0.2]), true)));
        let mut out = [0.0f32; 4];
        m.fill(&mut out);
        let want = [0.85f32, 0.95, 0.85, 0.45];
        for (o, w) in out.iter().zip(want) {
            assert!((o - w.tanh()).abs() < 1e-3, "{out:?}");
        }
        assert_eq!(m.voices.len(), 1, "the short voice ended");
        m.paused = true;
        m.fill(&mut out);
        assert_eq!(out, [0.0; 4]);
        m.paused = false;
        m.muted = true;
        m.fill(&mut out);
        assert_eq!(out, [0.0; 4]);
        for _ in 0..40 {
            m.start(Arc::new(vec![0.0; 100]));
        }
        assert_eq!(m.voices.len(), MAX_VOICES);
    }

    #[test]
    fn pitch_volume_and_held_sounds() {
        let ramp: Arc<Vec<f32>> = Arc::new((0..8).map(|i| i as f32 * 0.1).collect());
        let mut m = Mixer::default();
        m.start_with(ramp.clone(), 0.5, 2.0); // twice as fast, half as loud
        let mut out = [0.0f32; 6];
        m.fill(&mut out);
        for (o, w) in out.iter().zip([0.0f32, 0.1, 0.2, 0.3, 0.0, 0.0]) {
            assert!((o - w.tanh()).abs() < 1e-6, "{out:?}");
        }
        assert!(m.voices.is_empty());
        // a held sound loops until a call leaves it out; its volume follows the latest call
        let one: Arc<Vec<f32>> = Arc::new(vec![0.2, 0.2]);
        m.set_holds(vec![("hum".into(), one.clone(), 1.0, 1.0)]);
        m.fill(&mut out);
        assert!(out.iter().all(|o| (o - 0.2f32.tanh()).abs() < 1e-6), "{out:?}");
        m.set_holds(vec![("hum".into(), one.clone(), 0.5, 1.0)]);
        m.fill(&mut out);
        assert!(out.iter().all(|o| (o - 0.1f32.tanh()).abs() < 1e-6), "{out:?}");
        m.set_holds(vec![]);
        m.fill(&mut out);
        assert_eq!(out, [0.0; 6]);
    }

    #[test]
    fn in_the_games_own_pause_only_what_starts_in_it_is_heard() {
        let flat = |v: f32, n: usize| Arc::new(vec![v; n]);
        let mut m = Mixer::default();
        let hear = |m: &mut Mixer, want: [f32; 4]| {
            let mut out = [0.0f32; 4];
            m.fill(&mut out);
            assert!(out.iter().zip(want).all(|(o, w)| (o - w.tanh()).abs() < 1e-3), "{out:?} is not {want:?}");
        };
        m.start(flat(0.5, 12));
        m.set_holds(vec![("hum".into(), flat(0.25, 2), 1.0, 1.0)]);
        m.set_music(Some((flat(0.125, 2), true)));
        hear(&mut m, [0.875; 4]);
        m.hold(false, true);
        hear(&mut m, [0.0; 4]);
        // an order given in the pause sounds at once, and does not wait for its end
        m.start(flat(0.3, 10));
        m.hold(false, true); // (said again every frame)
        hear(&mut m, [0.3; 4]);
        // the tools' stop holds that one too
        m.hold(true, true);
        hear(&mut m, [0.0; 4]);
        // the pause ends: all goes on from where it was
        m.hold(false, false);
        hear(&mut m, [1.175; 4]);
        // in the next pause that order's sound is one from before
        m.hold(false, true);
        hear(&mut m, [0.0; 4]);
        m.hold(false, false);
        hear(&mut m, [1.175, 1.175, 0.875, 0.875]);
        assert!(m.voices.is_empty(), "both have ended");
    }

    #[test]
    fn the_sound_device_opens_or_says_why() {
        // silence only: no sounds are set. Machines without a device get a reason, not a panic.
        match Audio::open() {
            Ok(a) => {
                a.play("nothing");
                assert!(a.rate >= 8000.0);
            }
            Err(e) => assert!(e.contains("sound"), "{e}"),
        }
    }
}
