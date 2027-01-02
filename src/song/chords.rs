//! Several voices at once: Basic Pitch (Spotify, Apache-2.0; see basic_pitch/README.md), its network and its notes.
use rayon::prelude::*;

const RATE: u32 = 22050;
const HOP: usize = 256;
/// samples in a window, and the frames the network makes of them
const WINDOW: usize = 2 * RATE as usize - HOP;
const FRAMES: usize = 172;
/// frames two windows share; half of them are dropped at each end
const OVERLAP: usize = 30;
const STRIDE: usize = WINDOW - OVERLAP * HOP;
const KEYS: usize = 88;
const LOWEST: i32 = 21;
/// the filter bank: nine octaves, three bins a semitone, the highest 309 kept
const TAPS: usize = 256;
const OCTAVE: usize = 36;
const OCTAVES: usize = 9;
const BINS: usize = 309;
/// bins the network sees, and how far up each of its eight layers looks: an octave below, then harmonics 1 to 7
const SEEN: usize = 264;
const HARMONICS: [isize; 8] = [-36, 0, 36, 57, 72, 84, 93, 101];
/// the input's own scale
const GAIN: f32 = 2.480_741;
const OFFSET: f32 = -0.876_918_3;

const ONSET: f32 = 0.5;
const SOUNDS: f32 = 0.3;
/// frames: a note shorter is none, and a gap as long ends one
const SHORTEST: usize = 11;
const GAP: usize = 11;

pub struct Found {
    pub start: f64,
    pub end: f64,
    pub midi: i32,
    /// 0..1
    pub level: f32,
}

impl Found {
    pub fn velocity(&self) -> u8 {
        (self.level * 127.0).clamp(1.0, 127.0) as u8
    }
}

pub fn notes(x: &[f32], rate: u32) -> Vec<Found> {
    let (onsets, frames) = listen(&resample(x, rate, RATE));
    let mut out: Vec<Found> = pick(&onsets, frames)
        .into_iter()
        .map(|n| Found { start: seconds(n.from), end: seconds(n.to), midi: n.key as i32 + LOWEST, level: n.level })
        .collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.midi.cmp(&b.midi)));
    out
}

/// A window's frames reach a little past the next one's start: Basic Pitch's own correction.
fn seconds(frame: usize) -> f64 {
    let hop = HOP as f64 / RATE as f64;
    let late = hop * (FRAMES as f64 - WINDOW as f64 / HOP as f64) + 0.0018;
    frame as f64 * hop - late * (frame / FRAMES) as f64
}

/// one key's or bin's row after another's, a frame at a time
struct Map {
    wide: usize,
    v: Vec<f32>,
}

impl Map {
    fn new(tall: usize, wide: usize) -> Self {
        Map { wide, v: vec![0.0; tall * wide] }
    }
    fn row(&self, t: usize) -> &[f32] {
        &self.v[t * self.wide..(t + 1) * self.wide]
    }
    fn row_mut(&mut self, t: usize) -> &mut [f32] {
        &mut self.v[t * self.wide..(t + 1) * self.wide]
    }
    fn tall(&self) -> usize {
        self.v.len() / self.wide
    }
}

/// Band-limited, for any two rates.
fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return x.to_vec();
    }
    let (mut a, mut b) = (from as usize, to as usize);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let (up, down) = (to as usize / a, from as usize / a);
    let cut = 0.95 * (to as f64 / from as f64).min(1.0);
    let half = (48.0 / cut).ceil() as isize;
    // one filter for each place an output sample can have between two input samples
    let filters: Vec<Vec<f32>> = (0..up)
        .map(|p| {
            let f: Vec<f64> = (1 - half..=half)
                .map(|k| {
                    let d = k as f64 - p as f64 / up as f64;
                    let u = std::f64::consts::PI * cut * d;
                    let sinc = if u.abs() < 1e-9 { 1.0 } else { u.sin() / u };
                    let w = (std::f64::consts::PI * d / (half as f64 + 1.0)).cos();
                    sinc * (0.42 + 0.5 * w + 0.08 * (2.0 * w * w - 1.0))
                })
                .collect();
            let sum: f64 = f.iter().sum();
            f.into_iter().map(|v| (v / sum) as f32).collect()
        })
        .collect();
    (0..(x.len() * up).div_ceil(down))
        .into_par_iter()
        .map(|i| {
            let (at, p) = ((i * down / up) as isize, i * down % up);
            let first = at + 1 - half;
            filters[p]
                .iter()
                .enumerate()
                .filter_map(|(k, w)| Some(w * x.get(usize::try_from(first + k as isize).ok()?)?))
                .sum()
        })
        .collect()
}

struct Filter {
    /// out, in, frames, bins
    shape: [usize; 4],
    w: Vec<f32>,
    bias: Vec<f32>,
}

struct Net {
    bank: [Vec<f32>; 2],
    halve: Vec<f32>,
    scale: Vec<f32>,
    onset_a: Filter,
    contour_a: Filter,
    contour_b: Filter,
    note_a: Filter,
    note_b: Filter,
    onset_b: Filter,
}

impl Net {
    fn load() -> Self {
        let all: Vec<f32> = include_bytes!("basic_pitch/weights.f32")
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let mut rest = all.into_iter();
        let mut take = |n: usize| -> Vec<f32> { rest.by_ref().take(n).collect() };
        let (bank, halve, scale) = ([take(OCTAVE * TAPS), take(OCTAVE * TAPS)], take(TAPS), take(BINS));
        let mut filter = |shape: [usize; 4]| Filter { shape, w: take(shape.iter().product()), bias: take(shape[0]) };
        Net {
            bank,
            halve,
            scale,
            onset_a: filter([32, 8, 5, 5]),
            contour_a: filter([8, 8, 3, 39]),
            contour_b: filter([1, 8, 5, 5]),
            note_a: filter([32, 1, 7, 7]),
            note_b: filter([1, 32, 7, 3]),
            onset_b: filter([1, 33, 3, 3]),
        }
    }

    /// one window's onsets and sounding keys
    fn window(&self, x: &[f32]) -> (Map, Map) {
        let layers = harmonics(&self.spectrum(x));
        let mut contour = self.contour_a.over(&layers, 1, 19);
        contour.iter_mut().for_each(relu);
        let mut contour = self.contour_b.over(&contour, 1, 2);
        contour.iter_mut().for_each(sigmoid);
        let mut notes = self.note_a.over(&contour, 3, 2);
        notes.iter_mut().for_each(relu);
        let mut notes = self.note_b.over(&notes, 1, 1);
        notes.iter_mut().for_each(sigmoid);
        let mut onsets = self.onset_a.over(&layers, 3, 1);
        onsets.iter_mut().for_each(relu);
        onsets.insert(0, notes.remove(0));
        let mut out = self.onset_b.over(&onsets, 1, 1);
        out.iter_mut().for_each(sigmoid);
        (out.remove(0), onsets.remove(0))
    }

    /// Loudness, bin by bin, 0 for the window's faintest and 1 for its loudest.
    fn spectrum(&self, x: &[f32]) -> Map {
        let mut bins = Map::new(FRAMES, OCTAVE * OCTAVES);
        let mut x = x.to_vec();
        for octave in 0..OCTAVES {
            if octave > 0 {
                // (silence outside)
                let edge = vec![0.0; TAPS / 2 - 1];
                let wide = [&edge[..], &x, &edge].concat();
                x = wide.windows(TAPS).step_by(2).map(|w| dot(w, &self.halve)).collect();
            }
            let (n, half) = (x.len(), TAPS / 2);
            let wide: Vec<f32> = (1..=half)
                .rev()
                .map(|i| x[i])
                .chain(x.iter().copied())
                .chain((1..=half).map(|i| x[n - 1 - i]))
                .collect();
            let first = OCTAVE * (OCTAVES - 1 - octave);
            for (t, w) in wide.windows(TAPS).step_by(HOP >> octave).take(FRAMES).enumerate() {
                let row = &mut bins.row_mut(t)[first..first + OCTAVE];
                for (b, v) in row.iter_mut().enumerate() {
                    let at = b * TAPS..(b + 1) * TAPS;
                    *v = dot(w, &self.bank[0][at.clone()]).powi(2) + dot(w, &self.bank[1][at]).powi(2);
                }
            }
        }
        let mut out = Map::new(FRAMES, BINS);
        for t in 0..FRAMES {
            let from = &bins.row(t)[OCTAVE * OCTAVES - BINS..];
            for ((v, p), s) in out.row_mut(t).iter_mut().zip(from).zip(&self.scale) {
                *v = 10.0 * (p * s * s + 1e-10).log10();
            }
        }
        let low = out.v.iter().copied().fold(f32::INFINITY, f32::min);
        let span = out.v.iter().copied().fold(f32::NEG_INFINITY, f32::max) - low;
        out.v.iter_mut().for_each(|v| *v = if span > 0.0 { (*v - low) / span } else { 0.0 });
        out
    }
}

fn harmonics(spectrum: &Map) -> Vec<Map> {
    let layer = |up: isize| {
        let mut m = Map::new(FRAMES, SEEN);
        for t in 0..FRAMES {
            let from = spectrum.row(t);
            for (b, v) in m.row_mut(t).iter_mut().enumerate() {
                *v = from.get((b as isize + up) as usize).map_or(0.0, |p| p * GAIN + OFFSET);
            }
        }
        m
    };
    HARMONICS.into_iter().map(layer).collect()
}

fn relu(m: &mut Map) {
    m.v.iter_mut().for_each(|v| *v = v.max(0.0));
}

fn sigmoid(m: &mut Map) {
    m.v.iter_mut().for_each(|v| *v = 1.0 / (1.0 + (-*v).exp()));
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = [0f32; 8];
    for (a, b) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for i in 0..8 {
            sum[i] += a[i] * b[i];
        }
    }
    sum.iter().sum()
}

impl Filter {
    /// Slid over every frame, and over every `step`th bin from `edge` before the first.
    fn over(&self, x: &[Map], step: usize, edge: usize) -> Vec<Map> {
        let [_, ins, high, across] = self.shape;
        let (tall, wide) = (x[0].tall(), x[0].wide);
        let keys = (wide + 2 * edge - across) / step + 1;
        let mut out: Vec<Map> = self.bias.iter().map(|&b| Map { wide: keys, v: vec![b; tall * keys] }).collect();
        let mut seen = vec![0f32; keys];
        for (i, x) in x.iter().enumerate().take(ins) {
            for t in 0..tall {
                let from = x.row(t);
                for k in 0..across {
                    for (key, v) in seen.iter_mut().enumerate() {
                        *v = (key * step + k).checked_sub(edge).and_then(|b| from.get(b)).copied().unwrap_or(0.0);
                    }
                    for (o, out) in out.iter_mut().enumerate() {
                        for h in 0..high {
                            let Some(at) = (t + high / 2).checked_sub(h).filter(|&at| at < tall) else { continue };
                            let w = self.w[((o * ins + i) * high + h) * across + k];
                            out.row_mut(at).iter_mut().zip(&seen).for_each(|(v, s)| *v += w * s);
                        }
                    }
                }
            }
        }
        out
    }
}

/// Every frame's onsets and sounding keys, 0..1
fn listen(x: &[f32]) -> (Map, Map) {
    let net = Net::load();
    let early = OVERLAP / 2 * HOP;
    let windows = (x.len() + early).div_ceil(STRIDE);
    let heard: Vec<(Map, Map)> = (0..windows)
        .into_par_iter()
        .map(|w| {
            let sample = |i: usize| (w * STRIDE + i).checked_sub(early).and_then(|i| x.get(i)).copied().unwrap_or(0.0);
            net.window(&(0..WINDOW).map(sample).collect::<Vec<_>>())
        })
        .collect();
    let frames = x.len() * (RATE as usize / HOP) / RATE as usize;
    let join = |one: fn(&(Map, Map)) -> &Map| {
        let inner = OVERLAP / 2 * KEYS..(FRAMES - OVERLAP / 2) * KEYS;
        let mut v: Vec<f32> = heard.iter().flat_map(|w| &one(w).v[inner.clone()]).copied().collect();
        v.truncate(frames * KEYS);
        Map { wide: KEYS, v }
    };
    (join(|w| &w.0), join(|w| &w.1))
}

struct Note {
    from: usize,
    to: usize,
    key: usize,
    level: f32,
}

/// Notes from their onsets, the last first; then from whatever still sounds, the strongest first.
fn pick(onsets: &Map, frames: Map) -> Vec<Note> {
    let n = frames.tall();
    if n < 3 {
        return vec![];
    }
    let onsets = climbs(onsets, &frames);
    let mut left = Map { wide: KEYS, v: frames.v.clone() };
    let mut out = vec![];
    let level =
        |from: usize, to: usize, key: usize| (from..to).map(|t| frames.row(t)[key]).sum::<f32>() / (to - from) as f32;
    // a key's neighbours are its own smear
    let hush = |left: &mut Map, t: usize, key: usize| {
        left.row_mut(t)[key.saturating_sub(1)..(key + 2).min(KEYS)].fill(0.0);
    };
    for from in (1..n - 1).rev() {
        for key in (0..KEYS).rev() {
            let v = onsets.row(from)[key];
            if v < ONSET || v <= onsets.row(from - 1)[key] || v <= onsets.row(from + 1)[key] {
                continue;
            }
            let (mut to, mut quiet) = (from + 1, 0);
            while to < n - 1 && quiet < GAP {
                quiet = if left.row(to)[key] < SOUNDS { quiet + 1 } else { 0 };
                to += 1;
            }
            to -= quiet;
            if to - from > SHORTEST {
                (from..to).for_each(|t| hush(&mut left, t, key));
                out.push(Note { from, to, key, level: level(from, to, key) });
            }
        }
    }
    // (taking away only ever lowers what is left: one sorted list serves)
    let mut loud: Vec<usize> = (0..left.v.len()).filter(|&i| left.v[i] > SOUNDS).collect();
    loud.sort_by(|&a, &b| left.v[b].total_cmp(&left.v[a]).then(a.cmp(&b)));
    for i in loud {
        if left.v[i] <= SOUNDS {
            continue;
        }
        let (middle, key) = (i / KEYS, i % KEYS);
        left.v[i] = 0.0;
        let (mut t, mut quiet) = (middle + 1, 0);
        while t < n - 1 && quiet < GAP {
            quiet = if left.row(t)[key] < SOUNDS { quiet + 1 } else { 0 };
            hush(&mut left, t, key);
            t += 1;
        }
        let to = (t - 1).saturating_sub(quiet);
        let (mut t, mut quiet) = (middle as isize - 1, 0);
        while t > 0 && quiet < GAP {
            quiet = if left.row(t as usize)[key] < SOUNDS { quiet + 1 } else { 0 };
            hush(&mut left, t as usize, key);
            t -= 1;
        }
        let from = (t + 1) as usize + quiet;
        if to > from + SHORTEST {
            out.push(Note { from, to, key, level: level(from, to, key) });
        }
    }
    out
}

/// The network's onsets, and wherever a key's own level jumps, on the same scale
fn climbs(onsets: &Map, frames: &Map) -> Map {
    let mut up = Map::new(frames.tall(), KEYS);
    for t in 2..frames.tall() {
        for key in 0..KEYS {
            let v = frames.row(t)[key];
            up.row_mut(t)[key] = (v - frames.row(t - 1)[key]).min(v - frames.row(t - 2)[key]).max(0.0);
        }
    }
    let top = |m: &Map| m.v.iter().copied().fold(0.0, f32::max);
    let scale = if top(&up) > 0.0 { top(onsets) / top(&up) } else { 0.0 };
    up.v.iter_mut().zip(&onsets.v).for_each(|(u, o)| *u = (*u * scale).max(*o));
    up
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHORD: [f64; 3] = [220.0, 277.2, 329.6];

    /// (frame, key, value)
    const NOTES: [(usize, usize, f32); 8] = [
        (20, 36, 0.09868),
        (43, 36, 0.26296),
        (44, 40, 0.47727),
        (100, 36, 0.48804),
        (100, 38, 0.09965),
        (100, 40, 0.70023),
        (100, 43, 0.7087),
        (150, 24, 0.10709),
    ];
    const ONSETS: [(usize, usize, f32); 8] = [
        (20, 36, 0.11119),
        (43, 36, 0.57108),
        (44, 40, 0.17156),
        (100, 36, 0.10575),
        (100, 38, 0.08988),
        (100, 40, 0.13974),
        (100, 43, 0.1172),
        (150, 24, 0.06571),
    ];

    fn chord(seconds: f64, rate: u32, from: f64, to: f64) -> Vec<f32> {
        (0..(seconds * rate as f64) as usize)
            .map(|i| {
                let t = i as f64 / rate as f64;
                let on = t >= from && t < to;
                let v: f64 = CHORD.iter().map(|f| (std::f64::consts::TAU * f * t).sin()).sum();
                if on {
                    (0.2 * v) as f32
                } else {
                    0.0
                }
            })
            .collect()
    }

    /// the same window through Basic Pitch's own network, in ONNX Runtime
    #[test]
    fn the_network_gives_the_original_numbers() {
        let x = chord(2.0, RATE, 0.5, 9.0);
        let (onsets, notes) = Net::load().window(&x[..WINDOW]);
        for (map, want) in [(&notes, NOTES), (&onsets, ONSETS)] {
            for (t, key, v) in want {
                assert!((map.row(t)[key] - v).abs() < 1e-3, "{t} {key}: {} for {v}", map.row(t)[key]);
            }
        }
    }

    #[test]
    fn a_chord_is_its_three_notes_at_any_rate() {
        for rate in [22050, 44100, 44117, 48000] {
            let n = notes(&chord(5.0, rate, 1.0, 3.0), rate);
            assert_eq!(n.iter().map(|n| n.midi).collect::<Vec<_>>(), [57, 61, 64], "{rate}");
            for n in n {
                assert!((n.start - 1.0).abs() < 0.06 && (n.end - 3.0).abs() < 0.2, "{rate}: {} {}", n.start, n.end);
            }
        }
    }

    #[test]
    fn nothing_makes_no_notes() {
        for n in [0, 1, 100, 5000, 90000] {
            assert!(notes(&vec![0.0; n], 44100).is_empty());
        }
    }
}
