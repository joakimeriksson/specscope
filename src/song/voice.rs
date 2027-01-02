//! One voice's notes: its pitch followed by YIN, cut where it is struck again and where it moves to another key.
//! A key reached without a new attack is a slide.

use crate::diagnostics::{
    stats::{median, quantile},
    timing,
};
use crate::{features, pitch};
use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
pub struct VoiceNote {
    pub start: f64,
    pub end: f64,
    pub midi: i32,
    pub name: String,
    pub velocity: u8,
    /// reached from the note before without an attack of its own
    pub slide: bool,
}

const HOP: f64 = 0.005;

pub fn notes(x: &[f32], rate: u32, lo: f64, hi: f64) -> Vec<VoiceNote> {
    let fs = rate as f64;
    // the pitch needs no treble
    let d = ((fs / (hi * 12.0)) as usize).max(1);
    let low: Vec<f32> = x.chunks(d).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
    let fd = fs / d as f64;
    let hop = ((HOP * fd).round() as usize).max(1);
    let dt = hop as f64 / fd;
    let frames = pitch::yin(&low, fd.round() as u32, lo, hi, hop, 0.25);
    if frames.is_empty() {
        return vec![];
    }
    // the level on its own short window: YIN's is several periods long
    let w = (fs * 0.0125) as usize;
    let level: Vec<f64> = frames
        .iter()
        .map(|f| {
            let c = (f.t * fs) as usize;
            let s = &x[c.saturating_sub(w).min(x.len())..(c + w).min(x.len())];
            features::db(s.iter().map(|&v| (v * v) as f64).sum::<f64>() / s.len().max(1) as f64)
        })
        .collect();
    let top = level.iter().copied().fold(-200.0, f64::max);
    let mut key: Vec<Option<f64>> = frames
        .iter()
        .zip(&level)
        .map(|(f, &l)| (f.hz > 0.0 && l > top - 40.0).then(|| features::hz_to_midi(f.hz)))
        .collect();
    // an instrument a third of a key off is not between two keys all song long: its own tuning first
    let (mut re, mut im) = (0.0, 0.0);
    for w in key.windows(3) {
        if let [Some(a), Some(b), Some(c)] = w {
            if (a - b).abs() < 0.1 && (b - c).abs() < 0.1 {
                re += (b * std::f64::consts::TAU).cos();
                im += (b * std::f64::consts::TAU).sin();
            }
        }
    }
    let off = im.atan2(re) / std::f64::consts::TAU;
    key.iter_mut().flatten().for_each(|k| *k -= off);
    let at = |t: f64| (((t - frames[0].t) / dt).round().max(0.0) as usize).min(frames.len() - 1);
    // struck: an attack among the sharper ones here, with a jump in level. A deep note's own ripple is neither
    let on = timing::onsets(x, rate);
    let sharp = quantile(&on.iter().map(|o| o.strength).collect::<Vec<_>>(), 0.9);
    let mut struck = vec![false; frames.len()];
    for o in &on {
        let i = at(o.time_s);
        let (before, after) = (&level[i.saturating_sub(7)..=i], &level[i..(i + 7).min(level.len())]);
        let jump = after.iter().copied().fold(-200.0, f64::max) - before.iter().copied().fold(f64::INFINITY, f64::min);
        struck[i] = (o.strength > 0.3 * sharp && jump > 3.0) || (o.strength > 0.75 * sharp && jump > 1.0);
    }
    // stretches that sound, from one strike or silence to the next
    let mut out: Vec<VoiceNote> = vec![];
    let mut i = 0;
    while i < key.len() {
        if key[i].is_none() {
            i += 1;
            continue;
        }
        let (mut j, mut loud) = (i + 1, level[i]);
        while j < key.len() && key[j].is_some() && !(struck[j] && j - i > 4) && level[j] > loud - 26.0 {
            loud = loud.max(level[j]);
            j += 1;
        }
        let k: Vec<f64> = key[i..j].iter().flatten().copied().collect();
        // (one frame on the octave is not a note)
        let k: Vec<f64> = (0..k.len()).map(|q| median(&k[q.saturating_sub(2)..(q + 3).min(k.len())])).collect();
        let back = (0.03 / dt) as usize;
        let hit = (i.saturating_sub(back)..(i + back).min(struck.len())).find(|&q| struck[q]);
        for (n, (a, b, midi)) in keys(&k, (0.035 / dt) as usize).into_iter().enumerate() {
            let hit = hit.filter(|_| n == 0);
            let (start, end) = (frames[hit.unwrap_or(i + a)].t, frames[(i + b).min(frames.len() - 1)].t);
            let joined = out.last().is_some_and(|p| start - p.end < 0.05);
            let slide = joined && hit.is_none();
            let loud = level[i + a..i + b].iter().copied().fold(-200.0, f64::max);
            let velocity = (127.0 * 10f64.powf((loud - top) / 40.0)).clamp(1.0, 127.0) as u8;
            match out.last_mut() {
                Some(p) if slide && p.midi == midi => p.end = end,
                last => {
                    if let Some(p) = last.filter(|p| joined || p.end > start) {
                        p.end = start;
                    }
                    out.push(VoiceNote { start, end, midi, name: features::note_name(midi), velocity, slide });
                }
            }
        }
        i = j;
    }
    out.retain(|n| n.end - n.start > 0.025);
    out
}

/// the keys in one unbroken sound: each is a way there (in one direction) and a rest on it. (from, to, key)
fn keys(k: &[f64], long: usize) -> Vec<(usize, usize, i32)> {
    let n = k.len();
    if n < long.max(3) {
        return vec![];
    }
    let way: Vec<i32> = (0..n)
        .map(|i| {
            let d = k[(i + 3).min(n - 1)] - k[i.saturating_sub(3)];
            if d.abs() < 0.2 {
                0
            } else {
                d.signum() as i32
            }
        })
        .collect();
    let mut cuts = vec![0];
    for i in 1..n {
        if way[i] != 0 && way[i] != way[i - 1] {
            cuts.push(i);
        }
    }
    cuts.push(n);
    let mut out: Vec<(usize, usize, i32)> = vec![];
    for c in cuts.windows(2) {
        let (a, b) = (c[0], c[1]);
        let rest: Vec<f64> = (a..b).filter(|&i| way[i] == 0).map(|i| k[i]).collect();
        let midi = if rest.len() >= 4 {
            median(&rest)
        } else if b - a >= long {
            // cut off on its way: where an exponential glide through its start, middle and end was going
            let (x, y, z) = (k[a], k[(a + b) / 2], k[b - 1]);
            let bend = x + z - 2.0 * y;
            let goal = if bend.abs() > 0.05 { (x * z - y * y) / bend } else { z };
            if (goal - z) * (z - x) > 0.0 && (goal - z).abs() < 2.0 * (z - x).abs() {
                goal
            } else {
                z
            }
        } else {
            continue;
        };
        let midi = midi.round() as i32;
        match out.last_mut() {
            Some(l) if l.2 == midi => l.1 = b,
            Some(l) => {
                l.1 = a;
                out.push((a, b, midi));
            }
            None => out.push((0, b, midi)),
        }
    }
    out.retain(|o| o.1 - o.0 >= long);
    out
}
