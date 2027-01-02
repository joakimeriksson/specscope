//! Polyphonic note transcription: the spectrogram on a third-of-a-semitone log axis explained as a non-negative
//! mix of one template a key (KL-divergence multiplicative updates, templates fixed), as Scintilla's
//! demo/tour/transcribe.py does. Templates are synthetic harmonic combs, or a synth's own notes rendered one at a
//! time (a directory of 60.wav / C4.wav ...), which carries its timbre, footages and detune into the fit.

use crate::audio::{load, Audio};
use crate::stft::{stft, Spectrogram};
use anyhow::{bail, Result};
use rayon::prelude::*;
use serde::Serialize;
use std::path::Path;

pub const BINS_PER_SEMI: usize = 3;
pub const LO_MIDI: i32 = 21; // A0
pub const HI_MIDI: i32 = 108; // C8

pub fn n_bins() -> usize {
    ((HI_MIDI - LO_MIDI + 12) as usize) * BINS_PER_SEMI // up an octave past the top for the partials
}

fn bin_of_midi(m: f64) -> f64 {
    (m - LO_MIDI as f64) * BINS_PER_SEMI as f64
}

/// the power spectrogram (linear) on the log axis: frames x n_bins
pub fn logspec(s: &Spectrogram) -> Vec<Vec<f32>> {
    let nb = n_bins();
    let map: Vec<Option<usize>> = (0..=s.nfft / 2)
        .map(|k| {
            let f = s.bin_hz(k);
            if f < 20.0 {
                return None;
            }
            let b = bin_of_midi(69.0 + 12.0 * (f / 440.0).log2()).round();
            (b >= 0.0 && (b as usize) < nb).then_some(b as usize)
        })
        .collect();
    s.db.par_iter()
        .map(|f| {
            let mut out = vec![0f32; nb];
            for (k, b) in map.iter().enumerate() {
                if let Some(b) = b {
                    out[*b] += 10f32.powf(f[k] / 10.0);
                }
            }
            out
        })
        .collect()
}

pub struct Templates {
    pub keys: Vec<i32>,
    /// one column a key, n_bins long, each summing to 1
    pub w: Vec<Vec<f32>>,
}

/// harmonic combs: partial h at 1 / h^rolloff, a Gaussian a third of a semitone wide
pub fn synthetic(lo: i32, hi: i32, partials: usize, rolloff: f32) -> Templates {
    let nb = n_bins();
    let mut keys = vec![];
    let mut w = vec![];
    for m in lo..=hi {
        let mut t = vec![0f32; nb];
        for h in 1..=partials {
            let b = bin_of_midi(m as f64 + 12.0 * (h as f64).log2());
            if b >= nb as f64 - 1.0 {
                break;
            }
            let amp = 1.0 / (h as f32).powf(rolloff);
            for d in -2i32..=2 {
                let i = b.round() as i32 + d;
                if i >= 0 && (i as usize) < nb {
                    let x = (i as f64 - b) / 0.7;
                    t[i as usize] += amp * (-0.5 * x * x).exp() as f32;
                }
            }
        }
        let s: f32 = t.iter().sum();
        t.iter_mut().for_each(|v| *v /= s.max(1e-20));
        keys.push(m);
        w.push(t);
    }
    Templates { keys, w }
}

fn parse_key(stem: &str) -> Option<i32> {
    if let Ok(m) = stem.parse::<i32>() {
        return Some(m);
    }
    let s = stem.to_ascii_uppercase();
    let names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let (name, oct) = if s.len() >= 3 && &s[1..2] == "#" { (&s[..2], &s[2..]) } else { (&s[..1], &s[1..]) };
    let pc = names.iter().position(|n| *n == name)? as i32;
    let o: i32 = oct.parse().ok()?;
    Some((o + 1) * 12 + pc)
}

/// a template a WAV in `dir` (named by MIDI number or note name): the mean log spectrum of its first `span` s
pub fn from_dir(dir: &Path, nfft: usize, span: f64) -> Result<Templates> {
    let mut items: Vec<(i32, std::path::PathBuf)> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map_or(false, |e| e.eq_ignore_ascii_case("wav")))
        .filter_map(|p| parse_key(p.file_stem()?.to_str()?).map(|k| (k, p)))
        .collect();
    items.sort();
    if items.is_empty() {
        bail!("{}: no 60.wav / C4.wav style files", dir.display());
    }
    let w: Vec<Vec<f32>> = items
        .par_iter()
        .map(|(_, p)| -> Result<Vec<f32>> {
            let a: Audio = load(p, 44100, 2)?.slice(0.0, Some(span));
            let s = stft(&a.mono(), a.rate, nfft, nfft / 4);
            let ls = logspec(&s);
            let mut t = vec![0f32; n_bins()];
            for f in &ls {
                for (i, v) in f.iter().enumerate() {
                    t[i] += v;
                }
            }
            let sum: f32 = t.iter().sum();
            t.iter_mut().for_each(|v| *v /= sum.max(1e-20));
            Ok(t)
        })
        .collect::<Result<_>>()?;
    Ok(Templates { keys: items.iter().map(|i| i.0).collect(), w })
}

/// activations: frames x keys, by KL multiplicative updates with the templates fixed (each frame on its own)
pub fn activations(v: &[Vec<f32>], t: &Templates, iters: usize) -> Vec<Vec<f32>> {
    let k = t.w.len();
    let colsum: Vec<f32> = t.w.iter().map(|c| c.iter().sum()).collect();
    v.par_iter()
        .map(|f| {
            let total: f32 = f.iter().sum();
            if total <= 1e-14 {
                return vec![0f32; k];
            }
            let mut h = vec![total / k as f32; k];
            let mut wh = vec![0f32; f.len()];
            for _ in 0..iters {
                wh.iter_mut().for_each(|x| *x = 1e-20);
                for (j, c) in t.w.iter().enumerate() {
                    if h[j] > 0.0 {
                        for (i, &w) in c.iter().enumerate() {
                            wh[i] += w * h[j];
                        }
                    }
                }
                for (j, c) in t.w.iter().enumerate() {
                    let num: f32 = c.iter().zip(f.iter().zip(&wh)).map(|(&w, (&v, &x))| w * v / x).sum();
                    h[j] *= num / colsum[j].max(1e-20);
                }
            }
            h
        })
        .collect()
}

#[derive(Serialize, Clone)]
pub struct Note {
    pub start: f64,
    pub end: f64,
    pub midi: i32,
    pub name: String,
    pub velocity: u8,
}

/// notes from activations: a key starts where its activation rises above `rel` of the stretch's strongest
/// (and of its frame's strongest key x `frame_rel`), and ends when it falls under half of that
pub fn pick(h: &[Vec<f32>], t: &Templates, frame_s: f64, rel: f32, frame_rel: f32, min_len: f64) -> Vec<Note> {
    let k = t.keys.len();
    let gmax = h.iter().flat_map(|f| f.iter()).copied().fold(0f32, f32::max).max(1e-20);
    let mut notes = vec![];
    for j in 0..k {
        let mut on: Option<(usize, f32)> = None;
        for (i, f) in h.iter().enumerate() {
            let fmax = f.iter().copied().fold(0f32, f32::max);
            let a = f[j];
            let up = a > rel * gmax && a > frame_rel * fmax;
            let down = a < 0.5 * rel * gmax || a < 0.5 * frame_rel * fmax;
            match on {
                None if up => on = Some((i, a)),
                Some((s, pk)) if down || i == h.len() - 1 => {
                    let (st, en) = (s as f64 * frame_s, i as f64 * frame_s);
                    if en - st >= min_len {
                        let vel = (127.0 * (pk / gmax).sqrt()).clamp(1.0, 127.0) as u8;
                        notes.push(Note {
                            start: st,
                            end: en,
                            midi: t.keys[j],
                            name: crate::features::note_name(t.keys[j]),
                            velocity: vel,
                        });
                    }
                    on = if up { Some((i, a)) } else { None };
                }
                Some((s, pk)) => on = Some((s, pk.max(a))),
                None => {}
            }
        }
    }
    notes.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap().then(a.midi.cmp(&b.midi)));
    notes
}

/// the notes of a stretch with the synthetic templates and the `notes` command's own defaults
pub fn transcribe(a: &Audio) -> Vec<Note> {
    let hop = (a.rate as usize / 100).max(64);
    let s = crate::stft::harmonic(&stft(&a.mono(), a.rate, 8192, hop), 31, 31);
    if s.db.is_empty() {
        return vec![];
    }
    let t = synthetic(28, 96, 10, 1.0);
    let h = activations(&logspec(&s), &t, 120);
    let mut n = pick(&h, &t, hop as f64 / a.rate as f64, 0.06, 0.25, 0.06);
    for n in &mut n {
        n.start += s.frame_time(0);
        n.end += s.frame_time(0);
    }
    n
}
