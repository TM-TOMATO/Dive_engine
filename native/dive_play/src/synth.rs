//! A small built-in synthesizer (M3-3): sound effects and music from look.json text, no sound
//! files. Display only: sounds follow events the window already got, so the rules, recordings and
//! hashes never hear them.
//!
//!   sound  {"wave": "square", "freq": [300, 900], "secs": 0.15, "env": [0.01, 0.05, 0.6, 0.1]}
//!          {"wave": "square", "notes": "E6 B6", "step": 0.06}          a little tune
//!          {"wave": "noise", "secs": 0.2, "lowpass": 2000}
//!   music  {"tempo": 120, "steps_per_beat": 2, "loop": true, "volume": 0.3,
//!           "tracks": [{"wave": "triangle", "notes": "C4 E4 G4 ~ | A3 - C4 -"}]}
//!
//! waves: square (with "duty"), saw, triangle, sine, noise. env: attack, decay (seconds), sustain
//! level (0-1), release (seconds). notes: C4, F#3, Bb5 ... one per step; "-" rest, "~" hold the last
//! note, "|" is only for reading. freq: Hz, or [from, to] slid over the sound. vibrato: [Hz,
//! semitones]. lowpass / highpass: Hz. volume: 0-1. Everything renders to f32 samples once
//! (`render`, `render_music`); the mixer (audio.rs) only adds them up.

use serde::Deserialize;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Wave {
    #[default]
    Square,
    Saw,
    Triangle,
    Sine,
    Noise,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum Freq {
    Fixed(f32),
    Slide([f32; 2]),
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Sound {
    /// a recorded sound in the game folder (wav, ogg, mp3, flac) instead of a synthesized one;
    /// only "gain" applies to it
    pub file: Option<String>,
    #[serde(default = "d_gain")]
    pub gain: f32,
    #[serde(default)]
    pub wave: Wave,
    pub freq: Option<Freq>,
    pub notes: Option<String>,
    #[serde(default = "d_step")]
    pub step: f32,
    pub secs: Option<f32>,
    #[serde(default = "d_env")]
    pub env: [f32; 4],
    #[serde(default = "d_volume")]
    pub volume: f32,
    #[serde(default = "d_duty")]
    pub duty: f32,
    pub vibrato: Option<[f32; 2]>,
    pub lowpass: Option<f32>,
    pub highpass: Option<f32>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Music {
    #[serde(default = "d_tempo")]
    pub tempo: f32,
    #[serde(default = "d_spb")]
    pub steps_per_beat: f32,
    #[serde(default = "d_true", rename = "loop")]
    pub looping: bool,
    #[serde(default = "d_music_volume")]
    pub volume: f32,
    /// a recorded tune in the game folder instead of "tracks"; "gain" and "loop" apply to it
    pub file: Option<String>,
    #[serde(default = "d_gain")]
    pub gain: f32,
    #[serde(default)]
    pub tracks: Vec<Track>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Track {
    #[serde(default)]
    pub wave: Wave,
    pub notes: String,
    #[serde(default = "d_track_env")]
    pub env: [f32; 4],
    #[serde(default = "d_volume")]
    pub volume: f32,
    #[serde(default = "d_duty")]
    pub duty: f32,
    pub lowpass: Option<f32>,
}

fn d_gain() -> f32 {
    1.0
}
/// A "file" of look.json: inside the game folder, a kind the engine reads, a sane gain.
fn check_file(file: &str, gain: f32) -> Result<(), String> {
    let p = std::path::Path::new(file);
    if !crate::look::inside_folder(file) {
        return Err(format!("file {file:?} must be a path inside the game folder"));
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !crate::audiofile::EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("file {file:?}: wav, ogg, mp3 or flac"));
    }
    if !(0.0..=4.0).contains(&gain) {
        return Err("gain must be 0 to 4".into());
    }
    Ok(())
}
fn d_step() -> f32 {
    0.1
}
fn d_env() -> [f32; 4] {
    [0.005, 0.05, 0.7, 0.08]
}
fn d_track_env() -> [f32; 4] {
    [0.01, 0.08, 0.6, 0.05]
}
fn d_volume() -> f32 {
    0.5
}
fn d_music_volume() -> f32 {
    0.3
}
fn d_duty() -> f32 {
    0.5
}
fn d_tempo() -> f32 {
    120.0
}
fn d_spb() -> f32 {
    2.0
}
fn d_true() -> bool {
    true
}

pub const MAX_SECS: f32 = 10.0;
pub const MAX_MUSIC_SECS: f32 = 300.0;

/// One step of a note line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Note(f32), // Hz
    Rest,
    Hold,
}

/// "C4 E4 ~ - | F#3 Bb5" -> steps.
pub fn parse_notes(s: &str) -> Result<Vec<Step>, String> {
    let mut out = Vec::new();
    for tok in s.split_whitespace() {
        match tok {
            "|" => continue,
            "-" => out.push(Step::Rest),
            "~" => {
                if out.is_empty() {
                    return Err(format!("notes {s:?}: '~' holds a note, so it cannot come first"));
                }
                out.push(Step::Hold)
            }
            t => out.push(Step::Note(note_hz(t).ok_or_else(|| {
                format!("notes {s:?}: {t:?} is not a note (like C4, F#3, Bb5), '-' (rest) or '~' (hold)")
            })?)),
        }
    }
    if out.is_empty() {
        return Err(format!("notes {s:?}: no notes"));
    }
    Ok(out)
}

/// "A4" -> 440.0
pub fn note_hz(t: &str) -> Option<f32> {
    let mut c = t.chars();
    let base = match c.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest: String = c.collect();
    let (shift, oct) = if let Some(r) = rest.strip_prefix('#') {
        (1, r)
    } else if let Some(r) = rest.strip_prefix('b') {
        (-1, r)
    } else {
        (0, rest.as_str())
    };
    let oct: i32 = oct.parse().ok().filter(|o| (0..=8).contains(o))?;
    let midi = 12 * (oct + 1) + base + shift;
    Some(440.0 * 2f32.powf((midi as f32 - 69.0) / 12.0))
}

impl Sound {
    /// Checks everything render() relies on (look.json load time).
    pub fn check(&self) -> Result<(), String> {
        if let Some(f) = &self.file {
            return check_file(f, self.gain);
        }
        if let Some(n) = &self.notes {
            parse_notes(n)?;
            if self.freq.is_some() {
                return Err("give \"freq\" or \"notes\", not both".into());
            }
        }
        let freqs: Vec<f32> = match &self.freq {
            Some(Freq::Fixed(f)) => vec![*f],
            Some(Freq::Slide(v)) => v.to_vec(),
            None => vec![],
        };
        if freqs.iter().any(|f| !(20.0..=20000.0).contains(f)) {
            return Err("freq must be 20 to 20000 Hz".into());
        }
        if self.secs.is_some_and(|s| !(0.01..=MAX_SECS).contains(&s)) || !(0.005..=2.0).contains(&self.step) {
            return Err(format!("secs must be 0.01 to {MAX_SECS}, step 0.005 to 2"));
        }
        check_common(self.env, self.volume, self.duty, self.lowpass.into_iter().chain(self.highpass).collect())?;
        if self.vibrato.is_some_and(|[r, d]| !(0.0..=50.0).contains(&r) || !(0.0..=12.0).contains(&d)) {
            return Err("vibrato is [0-50 Hz, 0-12 semitones]".into());
        }
        Ok(())
    }

    pub fn length(&self) -> f32 {
        match (&self.notes, self.secs) {
            (_, Some(s)) => s,
            (Some(n), None) => parse_notes(n).map(|v| v.len() as f32 * self.step).unwrap_or(0.1) + self.env[3],
            (None, None) => 0.2,
        }
        .min(MAX_SECS)
    }
}

impl Music {
    pub fn check(&self) -> Result<(), String> {
        if !(20.0..=400.0).contains(&self.tempo) || !(0.25..=16.0).contains(&self.steps_per_beat) {
            return Err("tempo must be 20 to 400, steps_per_beat 0.25 to 16".into());
        }
        if let Some(f) = &self.file {
            if !self.tracks.is_empty() {
                return Err("give \"file\" or \"tracks\", not both".into());
            }
            return check_file(f, self.gain);
        }
        if self.tracks.is_empty() || self.tracks.len() > 8 {
            return Err("music needs 1 to 8 tracks".into());
        }
        if !(0.0..=1.0).contains(&self.volume) {
            return Err("music volume must be 0 to 1".into());
        }
        for (i, t) in self.tracks.iter().enumerate() {
            parse_notes(&t.notes).map_err(|e| format!("tracks[{i}]: {e}"))?;
            check_common(t.env, t.volume, t.duty, t.lowpass.into_iter().collect()).map_err(|e| format!("tracks[{i}]: {e}"))?;
        }
        if self.length() > MAX_MUSIC_SECS {
            return Err(format!("music is longer than {MAX_MUSIC_SECS} s"));
        }
        Ok(())
    }

    pub fn step_secs(&self) -> f32 {
        60.0 / self.tempo / self.steps_per_beat
    }

    pub fn length(&self) -> f32 {
        let steps = self.tracks.iter().map(|t| parse_notes(&t.notes).map(|v| v.len()).unwrap_or(0)).max().unwrap_or(0);
        steps as f32 * self.step_secs()
    }
}

fn check_common(env: [f32; 4], volume: f32, duty: f32, cutoffs: Vec<f32>) -> Result<(), String> {
    if env.iter().any(|v| !(0.0..=5.0).contains(v)) || env[2] > 1.0 {
        return Err("env is [attack s, decay s, sustain 0-1, release s]".into());
    }
    if !(0.0..=1.0).contains(&volume) || !(0.05..=0.95).contains(&duty) {
        return Err("volume must be 0 to 1, duty 0.05 to 0.95".into());
    }
    if cutoffs.iter().any(|f| !(20.0..=20000.0).contains(f)) {
        return Err("lowpass / highpass must be 20 to 20000 Hz".into());
    }
    Ok(())
}

/// An oscillator with its own phase and noise state (deterministic).
struct Osc {
    wave: Wave,
    duty: f32,
    phase: f32,
    noise: u32,
    held: f32,
}

impl Osc {
    fn new(wave: Wave, duty: f32) -> Osc {
        Osc { wave, duty, phase: 0.0, noise: 0x1234_5678, held: 0.0 }
    }

    fn next(&mut self, hz: f32, rate: f32) -> f32 {
        let p = self.phase;
        self.phase += hz / rate;
        let wrapped = self.phase >= 1.0;
        self.phase = self.phase.fract();
        match self.wave {
            Wave::Square => if p < self.duty { 1.0 } else { -1.0 },
            Wave::Saw => 2.0 * p - 1.0,
            Wave::Triangle => 1.0 - 4.0 * (p - 0.5).abs(),
            Wave::Sine => (p * std::f32::consts::TAU).sin(),
            Wave::Noise => {
                // a new random value each cycle: the pitch colours the noise
                if wrapped || self.held == 0.0 {
                    self.noise ^= self.noise << 13;
                    self.noise ^= self.noise >> 17;
                    self.noise ^= self.noise << 5;
                    self.held = (self.noise as f32 / u32::MAX as f32) * 2.0 - 1.0;
                }
                self.held
            }
        }
    }
}

/// Attack-decay-sustain envelope over `on` seconds, then release.
fn envelope(t: f32, on: f32, [a, d, s, r]: [f32; 4]) -> f32 {
    let level = |t: f32| {
        if t < a {
            t / a.max(1e-6)
        } else if t < a + d {
            1.0 - (1.0 - s) * (t - a) / d.max(1e-6)
        } else {
            s
        }
    };
    if t < on {
        level(t)
    } else if t < on + r {
        level(on) * (1.0 - (t - on) / r.max(1e-6))
    } else {
        0.0
    }
}

struct Filter {
    low: Option<f32>,
    high: Option<f32>,
    yl: f32,
    yh: f32,
}

impl Filter {
    fn new(low: Option<f32>, high: Option<f32>) -> Filter {
        Filter { low, high, yl: 0.0, yh: 0.0 }
    }
    fn run(&mut self, x: f32, rate: f32) -> f32 {
        let k = |fc: f32| 1.0 - (-std::f32::consts::TAU * fc / rate).exp();
        let mut y = x;
        if let Some(fc) = self.low {
            self.yl += k(fc) * (y - self.yl);
            y = self.yl;
        }
        if let Some(fc) = self.high {
            self.yh += k(fc) * (y - self.yh);
            y -= self.yh;
        }
        y
    }
}

/// A sound effect as mono samples at `rate` Hz.
pub fn render(s: &Sound, rate: f32) -> Vec<f32> {
    let len = s.length();
    let n = (len * rate) as usize;
    let steps = s.notes.as_deref().and_then(|t| parse_notes(t).ok());
    // (the release has at most what the attack leaves: a sound no longer than its release would be silent)
    let release = s.env[3].min((len - s.env[0]).max(len * 0.5));
    let (on, env) = (len - release, [s.env[0], s.env[1], s.env[2], release]);
    let (mut osc, mut flt) = (Osc::new(s.wave, s.duty), Filter::new(s.lowpass, s.highpass));
    let mut out = Vec::with_capacity(n);
    let mut last = 440.0;
    for i in 0..n {
        let t = i as f32 / rate;
        let mut hz = match (&steps, &s.freq) {
            (Some(v), _) => match v.get(((t / s.step) as usize).min(v.len() - 1)) {
                Some(Step::Note(f)) => {
                    last = *f;
                    Some(*f)
                }
                Some(Step::Hold) => Some(last),
                _ => None,
            },
            (None, Some(Freq::Fixed(f))) => Some(*f),
            (None, Some(Freq::Slide([a, b]))) => Some(a * (b / a).powf((t / len).min(1.0))),
            (None, None) => Some(if s.wave == Wave::Noise { 8000.0 } else { 440.0 }),
        };
        if let (Some(h), Some([vr, vd])) = (hz.as_mut(), s.vibrato) {
            *h *= 2f32.powf(vd / 12.0 * (std::f32::consts::TAU * vr * t).sin());
        }
        let x = hz.map(|h| osc.next(h, rate)).unwrap_or(0.0);
        out.push(flt.run(x, rate) * envelope(t, on, env) * s.volume);
    }
    out
}

/// The whole tune (one pass) as mono samples; the mixer loops it if "loop".
pub fn render_music(m: &Music, rate: f32) -> Vec<f32> {
    let step = m.step_secs();
    let n = (m.length() * rate) as usize;
    let mut out = vec![0.0f32; n];
    for t in &m.tracks {
        let Ok(steps) = parse_notes(&t.notes) else { continue };
        // notes with their lengths in steps (a hold extends the note before it)
        let mut notes: Vec<(usize, usize, f32)> = Vec::new();
        for (i, s) in steps.iter().enumerate() {
            match s {
                Step::Note(f) => notes.push((i, 1, *f)),
                Step::Hold => {
                    if let Some(l) = notes.last_mut().filter(|l| l.0 + l.1 == i) {
                        l.1 += 1;
                    }
                }
                Step::Rest => {}
            }
        }
        let mut osc = Osc::new(t.wave, t.duty);
        let mut flt = Filter::new(t.lowpass, None);
        for (start, len, hz) in notes {
            let release = t.env[3].min(len as f32 * step * 0.5);
            let on = len as f32 * step - release;
            let env = [t.env[0], t.env[1], t.env[2], release];
            let i0 = (start as f32 * step * rate) as usize;
            let i1 = (((start + len) as f32 * step) * rate) as usize;
            for i in i0..i1.min(n) {
                let tt = (i - i0) as f32 / rate;
                out[i] += flt.run(osc.next(hz, rate), rate) * envelope(tt, on, env) * t.volume;
            }
        }
    }
    for v in &mut out {
        *v *= m.volume;
    }
    out
}

/// 16-bit mono WAV (tests, and to listen to a sound without a window).
pub fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data: Vec<u8> = samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let mut b = Vec::with_capacity(44 + data.len());
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&data);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(j: &str) -> Sound {
        let s: Sound = serde_json::from_str(j).unwrap();
        s.check().unwrap();
        s
    }

    /// Rising zero crossings per second of the loud middle part ~ the pitch.
    fn pitch(x: &[f32], rate: f32) -> f32 {
        let mid = &x[x.len() / 4..x.len() * 3 / 4];
        let ups = mid.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        ups as f32 / (mid.len() as f32 / rate)
    }

    /// A shot of 0.05 s with the usual release of 0.08 s was silent, and nothing said so.
    #[test]
    fn a_sound_no_longer_than_its_release_is_heard() {
        let peak = |j: &str| render(&sound(j), 44100.0).into_iter().fold(0.0f32, |a, x| a.max(x.abs()));
        for secs in [0.01, 0.03, 0.05, 0.08, 0.1, 0.2] {
            let p = peak(&format!(r#"{{"freq": 440, "secs": {secs}}}"#));
            assert!((0.25..=0.5).contains(&p), "{secs} s: {p}");
        }
        assert!(peak(r#"{"wave": "noise", "secs": 0.05, "env": [0.02, 0.02, 0, 2]}"#) > 0.1, "whatever its envelope");
        // one that is long enough for its release has it as it is written
        let x = render(&sound(r#"{"wave": "sine", "freq": 440, "secs": 0.5, "env": [0, 0, 1, 0.2]}"#), 1000.0);
        let loud = |x: &[f32], a: usize, b: usize| x[a..b].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(loud(&x, 280, 300) > 0.45 && (0.2..0.3).contains(&loud(&x, 390, 410)), "{} {}", loud(&x, 280, 300), loud(&x, 390, 410));
        // ... also when the release is most of it (a plucked note)
        let x = render(&sound(r#"{"wave": "sine", "freq": 440, "secs": 0.3, "env": [0, 0, 1, 0.25]}"#), 1000.0);
        assert!(loud(&x, 40, 50) > 0.45 && (0.2..0.3).contains(&loud(&x, 170, 180)), "{} {}", loud(&x, 40, 50), loud(&x, 170, 180));
    }

    #[test]
    fn notes_are_named_pitches() {
        assert!((note_hz("A4").unwrap() - 440.0).abs() < 0.01);
        assert!((note_hz("C4").unwrap() - 261.63).abs() < 0.05);
        assert!((note_hz("F#3").unwrap() - 185.0).abs() < 0.05);
        assert!((note_hz("Bb5").unwrap() - 932.33).abs() < 0.05);
        assert!(note_hz("H4").is_none() && note_hz("C9").is_none() && note_hz("C").is_none());
        assert_eq!(parse_notes("C4 ~ - | E4").unwrap().len(), 4);
        assert!(parse_notes("~ C4").is_err() && parse_notes("C4 X").is_err() && parse_notes(" | ").is_err());
    }

    #[test]
    fn a_tone_has_its_pitch_length_and_envelope() {
        let rate = 48000.0;
        for wave in ["square", "saw", "triangle", "sine"] {
            let x = render(&sound(&format!(r#"{{"wave": "{wave}", "freq": 440, "secs": 0.5}}"#)), rate);
            assert_eq!(x.len(), 24000);
            assert!((pitch(&x, rate) - 440.0).abs() < 6.0, "{wave}: {}", pitch(&x, rate));
            assert!(x[0].abs() < 1e-3 && x.last().unwrap().abs() < 0.02, "{wave}: starts and ends quiet");
            assert!(x.iter().all(|v| v.abs() <= 0.5 + 1e-4), "{wave}: within volume");
        }
        let up = render(&sound(r#"{"freq": [200, 800], "secs": 1.0}"#), rate);
        let (a, b) = (pitch(&up[..24000], rate), pitch(&up[24000..], rate));
        assert!(a < 400.0 && b > 400.0, "a slide goes up: {a} {b}");
        let tune = sound(r#"{"notes": "A4 A5", "step": 0.2}"#);
        let x = render(&tune, rate);
        assert!((pitch(&x[2000..9000], rate) - 440.0).abs() < 15.0 && (pitch(&x[11000..18000], rate) - 880.0).abs() < 25.0);
    }

    #[test]
    fn noise_is_the_same_every_time_and_lowpass_softens_it() {
        let a = render(&sound(r#"{"wave": "noise", "secs": 0.3}"#), 48000.0);
        assert_eq!(a, render(&sound(r#"{"wave": "noise", "secs": 0.3}"#), 48000.0));
        let soft = render(&sound(r#"{"wave": "noise", "secs": 0.3, "lowpass": 500}"#), 48000.0);
        let roughness = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>();
        assert!(roughness(&soft) < roughness(&a) / 2.0, "{} {}", roughness(&soft), roughness(&a));
    }

    #[test]
    fn music_lays_tracks_over_each_other() {
        let m: Music = serde_json::from_str(r#"{"tempo": 120, "tracks": [
            {"wave": "square", "notes": "C4 E4 G4 ~"}, {"wave": "triangle", "notes": "C3 - - -"}]}"#).unwrap();
        m.check().unwrap();
        assert!((m.length() - 1.0).abs() < 1e-6, "4 steps of an eighth at 120 bpm");
        let x = render_music(&m, 8000.0);
        assert_eq!(x.len(), 8000);
        assert!(x[6000..7500].iter().any(|v| v.abs() > 0.02), "the held G4 still sounds");
        let bad: Music = serde_json::from_str(r#"{"tracks": [{"notes": "C4 Q4"}]}"#).unwrap();
        assert!(bad.check().unwrap_err().contains("tracks[0]"));
    }

    #[test]
    fn mistakes_are_refused() {
        for j in [r#"{"freq": 5}"#, r#"{"secs": 60}"#, r#"{"volume": 2}"#, r#"{"env": [0, 0, 2, 0]}"#,
                  r#"{"freq": 440, "notes": "C4"}"#, r#"{"lowpass": 1}"#, r#"{"vibrato": [5, 40]}"#] {
            let s: Sound = serde_json::from_str(j).unwrap();
            assert!(s.check().is_err(), "{j}");
        }
        assert!(serde_json::from_str::<Sound>(r#"{"wave": "organ"}"#).is_err());
        assert!(serde_json::from_str::<Sound>(r#"{"pitch": 440}"#).is_err());
    }

    #[test]
    fn wav_has_a_header_and_the_samples() {
        let w = wav(&[0.0, 1.0, -1.0], 8000);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + 6);
        assert_eq!(i16::from_le_bytes([w[46], w[47]]), 32767);
    }
}
