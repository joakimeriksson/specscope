//! Reading audio: WAV (16/24/32-bit integer or 32-bit float), FLAC, and raw interleaved 16-bit little-endian.

use anyhow::{bail, Context, Result};
use std::path::Path;

pub struct Audio {
    pub rate: u32,
    /// one Vec per channel, samples in -1..1
    pub ch: Vec<Vec<f32>>,
}

impl Audio {
    pub fn len(&self) -> usize {
        self.ch.first().map_or(0, |c| c.len())
    }
    pub fn seconds(&self) -> f64 {
        self.len() as f64 / self.rate as f64
    }
    /// the channels' mean
    pub fn mono(&self) -> Vec<f32> {
        let n = self.ch.len() as f32;
        (0..self.len()).map(|i| self.ch.iter().map(|c| c[i]).sum::<f32>() / n).collect()
    }
    /// a stretch, in seconds (end None: to the end)
    pub fn slice(&self, start: f64, end: Option<f64>) -> Audio {
        let a = ((start * self.rate as f64) as usize).min(self.len());
        let b = end.map_or(self.len(), |e| ((e * self.rate as f64) as usize).min(self.len())).max(a);
        Audio { rate: self.rate, ch: self.ch.iter().map(|c| c[a..b].to_vec()).collect() }
    }
}

pub fn load(path: &Path, raw_rate: u32, raw_channels: u16) -> Result<Audio> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "wav" | "wave" => load_wav(path),
        "flac" => load_flac(path),
        "raw" | "pcm" | "s16" => load_raw(path, raw_rate, raw_channels),
        _ => bail!("{}: unknown audio type (wav, flac, raw)", path.display()),
    }
    .with_context(|| format!("reading {}", path.display()))
}

fn deinterleave(v: Vec<f32>, n: usize) -> Vec<Vec<f32>> {
    let frames = v.len() / n;
    (0..n).map(|c| (0..frames).map(|i| v[i * n + c]).collect()).collect()
}

fn load_wav(path: &Path) -> Result<Audio> {
    let mut r = hound::WavReader::open(path)?;
    let s = r.spec();
    let v: Vec<f32> = match s.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let k = 1.0 / (1u64 << (s.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|x| x.map(|x| x as f32 * k)).collect::<Result<_, _>>()?
        }
    };
    Ok(Audio { rate: s.sample_rate, ch: deinterleave(v, s.channels as usize) })
}

fn load_flac(path: &Path) -> Result<Audio> {
    let mut r = claxon::FlacReader::open(path)?;
    let info = r.streaminfo();
    let k = 1.0 / (1u64 << (info.bits_per_sample - 1)) as f32;
    let v: Vec<f32> = r.samples().map(|x| x.map(|x| x as f32 * k)).collect::<Result<_, _>>()?;
    Ok(Audio { rate: info.sample_rate, ch: deinterleave(v, info.channels as usize) })
}

fn load_raw(path: &Path, rate: u32, channels: u16) -> Result<Audio> {
    let b = std::fs::read(path)?;
    let v: Vec<f32> = b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
    Ok(Audio { rate, ch: deinterleave(v, channels.max(1) as usize) })
}

/// "FILE" or "FILE:START:END" (seconds; either may be empty) -> the file and the stretch
pub fn parse_spec(s: &str) -> (String, f64, Option<f64>) {
    let parts: Vec<&str> = s.rsplitn(3, ':').collect();
    if parts.len() == 3 {
        if let (Ok(a), b) =
            (parts[1].parse::<f64>().or_else(|_| if parts[1].is_empty() { Ok(0.0) } else { Err(()) }), parts[0])
        {
            let end = if b.is_empty() { Some(None) } else { b.parse::<f64>().ok().map(Some) };
            if let Some(end) = end {
                return (parts[2].to_string(), a, end);
            }
        }
    }
    (s.to_string(), 0.0, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn specs() {
        assert_eq!(parse_spec("a.wav"), ("a.wav".into(), 0.0, None));
        assert_eq!(parse_spec("a.wav:10:20"), ("a.wav".into(), 10.0, Some(20.0)));
        assert_eq!(parse_spec("a.wav:10:"), ("a.wav".into(), 10.0, None));
        assert_eq!(parse_spec("dir:x/a.wav:1.5:2"), ("dir:x/a.wav".into(), 1.5, Some(2.0)));
    }
}
