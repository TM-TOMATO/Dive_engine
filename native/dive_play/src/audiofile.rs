//! Recorded sound (look.json "file"): WAV, OGG (Vorbis), MP3 or FLAC from the game folder, decoded
//! with symphonia to mono samples at the speakers' rate. Whole files are held in memory, so they
//! have the same length limits as synthesized sound.

use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub const EXTENSIONS: [&str; 4] = ["wav", "ogg", "mp3", "flac"];

/// The file as mono samples at `rate` Hz, times `gain`; at most `max_secs` of it.
pub fn load(path: &Path, rate: f32, gain: f32, max_secs: f32) -> Result<Vec<f32>, String> {
    let name = path.display().to_string();
    let file = std::io::Cursor::new(crate::pack::read(path).map_err(|e| format!("{name}: {e}"))?);
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, MediaSourceStream::new(Box::new(file), Default::default()), &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("{name}: not a sound file this engine reads (wav, ogg, mp3, flac): {e}"))?;
    let mut format = probed.format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or_else(|| format!("{name}: no sound in the file"))?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("{name}: {e}"))?;
    let (mut mono, mut src_rate) = (Vec::<f32>::new(), 0u32);
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(format!("{name}: {e}")),
        };
        if packet.track_id() != id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(Error::DecodeError(_)) => continue, // a damaged packet: skip it
            Err(e) => return Err(format!("{name}: {e}")),
        };
        let spec = *buf.spec();
        let ch = spec.channels.count().max(1);
        src_rate = spec.rate;
        let mut sb = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
        sb.copy_interleaved_ref(buf);
        mono.extend(sb.samples().chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32));
        if mono.len() as f32 > max_secs * src_rate as f32 {
            mono.truncate((max_secs * src_rate as f32) as usize);
            break;
        }
    }
    if mono.is_empty() || src_rate == 0 {
        return Err(format!("{name}: no sound in the file"));
    }
    Ok(resample(&mono, src_rate as f32, rate).into_iter().map(|v| v * gain).collect())
}

/// Linear resampling: enough for game sound.
pub fn resample(s: &[f32], from: f32, to: f32) -> Vec<f32> {
    if (from - to).abs() < 0.5 || s.is_empty() {
        return s.to_vec();
    }
    let n = (s.len() as f64 * to as f64 / from as f64) as usize;
    let k = from as f64 / to as f64;
    (0..n).map(|i| {
        let p = i as f64 * k;
        let (a, f) = (p as usize, (p - p.floor()) as f32);
        let x0 = s[a.min(s.len() - 1)];
        let x1 = s[(a + 1).min(s.len() - 1)];
        x0 + (x1 - x0) * f
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_file_comes_back_as_it_was_written() {
        // the synthesizer's own WAV writer makes the file
        let tone: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let dir = std::env::temp_dir().join(format!("dive_audiofile_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("tone.wav");
        std::fs::write(&p, crate::synth::wav(&tone, 48000)).unwrap();
        let same = load(&p, 48000.0, 1.0, 10.0).unwrap();
        assert_eq!(same.len(), tone.len());
        assert!(same.iter().zip(&tone).all(|(a, b)| (a - b).abs() < 1e-3));
        let half = load(&p, 24000.0, 2.0, 10.0).unwrap();
        assert_eq!(half.len(), tone.len() / 2);
        assert!((half[100] - tone[200] * 2.0).abs() < 1e-2);
        assert_eq!(load(&p, 48000.0, 1.0, 0.05).unwrap().len(), 2400, "cut at the limit");
        std::fs::write(dir.join("bad.wav"), b"not a sound").unwrap();
        assert!(load(&dir.join("bad.wav"), 48000.0, 1.0, 10.0).is_err());
        assert!(load(&dir.join("none.wav"), 48000.0, 1.0, 10.0).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
