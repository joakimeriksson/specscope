//! Measurements over time: loudness, bands, stereo width, spectral centroid, onsets, tempo, chroma, key and chords.

use crate::audio::Audio;
use crate::stft::Spectrogram;
use rayon::prelude::*;

pub const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

pub fn note_name(midi: i32) -> String {
    format!("{}{}", NOTE_NAMES[midi.rem_euclid(12) as usize], midi.div_euclid(12) - 1)
}

pub fn hz_to_midi(f: f64) -> f64 {
    69.0 + 12.0 * (f / 440.0).log2()
}

pub fn db(p: f64) -> f64 {
    10.0 * (p + 1e-20).log10()
}

/// RMS in dB per block of `hop` samples (all channels)
#[allow(dead_code)]
pub fn rms_db(a: &Audio, hop: usize) -> Vec<f32> {
    let n = a.len() / hop;
    (0..n)
        .into_par_iter()
        .map(|i| {
            let mut s = 0.0f64;
            for c in &a.ch {
                for &x in &c[i * hop..(i + 1) * hop] {
                    s += (x * x) as f64;
                }
            }
            db(s / (hop * a.ch.len()) as f64) as f32
        })
        .collect()
}

pub fn peak_db(a: &Audio) -> f64 {
    let p = a.ch.iter().flat_map(|c| c.iter()).fold(0f32, |m, &x| m.max(x.abs()));
    20.0 * (p as f64 + 1e-12).log10()
}

pub fn rms_total_db(a: &Audio) -> f64 {
    let n = (a.len() * a.ch.len()).max(1);
    db(a.ch.iter().flat_map(|c| c.iter()).map(|&x| (x * x) as f64).sum::<f64>() / n as f64)
}

/// side / mid energy in dB per block (stereo width; -inf for mono): 0 dB as wide as it is loud
pub fn width_db(a: &Audio, hop: usize) -> Vec<f32> {
    if a.ch.len() < 2 {
        return vec![-120.0; a.len() / hop];
    }
    let (l, r) = (&a.ch[0], &a.ch[1]);
    (0..a.len() / hop)
        .into_par_iter()
        .map(|i| {
            let (mut m, mut s) = (0f64, 0f64);
            for j in i * hop..(i + 1) * hop {
                let (a, b) = (l[j] as f64, r[j] as f64);
                m += (a + b).powi(2);
                s += (a - b).powi(2);
            }
            (db(s) - db(m)) as f32
        })
        .collect()
}

/// the spectral centroid (Hz) per frame: brightness
pub fn centroid(s: &Spectrogram) -> Vec<f32> {
    s.db.par_iter()
        .map(|f| {
            let (mut num, mut den) = (0f64, 0f64);
            for (k, &d) in f.iter().enumerate().skip(1) {
                let p = 10f64.powf(d as f64 / 10.0);
                num += p * s.bin_hz(k);
                den += p;
            }
            (num / (den + 1e-20)) as f32
        })
        .collect()
}

// ---- loudness (ITU-R BS.1770: K-weighting, 400 ms blocks, gated) -------------------------------------------
struct Biquad {
    b: [f64; 3],
    a: [f64; 3],
}

fn k_filters(rate: f64) -> [Biquad; 2] {
    // the high shelf (+4 dB above ~1.5 kHz) and the high-pass (~38 Hz), by the standard's analogue prototypes
    let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (std::f64::consts::PI * f0 / rate).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
        a: [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    };
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (std::f64::consts::PI * f0 / rate).tan();
    let a0 = 1.0 + k / q + k * k;
    let hp = Biquad { b: [1.0, -2.0, 1.0], a: [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0] };
    [shelf, hp]
}

fn filt(x: &[f32], f: &Biquad) -> Vec<f64> {
    let (mut x1, mut x2, mut y1, mut y2) = (0f64, 0f64, 0f64, 0f64);
    x.iter()
        .map(|&v| {
            let v = v as f64;
            let y = f.b[0] * v + f.b[1] * x1 + f.b[2] * x2 - f.a[1] * y1 - f.a[2] * y2;
            x2 = x1;
            x1 = v;
            y2 = y1;
            y1 = y;
            y
        })
        .collect()
}

pub struct Loudness {
    pub integrated_lufs: f64,
    /// short-term (3 s) loudness every 100 ms
    #[allow(dead_code)]
    pub short_term: Vec<f32>,
    pub max_short_term: f64,
    /// loudness range (LRA), LU
    pub range_lu: f64,
}

pub fn loudness(a: &Audio) -> Loudness {
    let fs = k_filters(a.rate as f64);
    let chans: Vec<Vec<f64>> =
        a.ch.par_iter()
            .take(2)
            .map(|c| {
                let y = filt(c, &fs[0]);
                let y32: Vec<f32> = y.iter().map(|&v| v as f32).collect();
                filt(&y32, &fs[1])
            })
            .collect();
    let step = a.rate as usize / 10; // 100 ms
    let n = a.len() / step;
    let ms: Vec<f64> = (0..n)
        .map(|i| {
            chans.iter().map(|c| c[i * step..(i + 1) * step].iter().map(|v| v * v).sum::<f64>() / step as f64).sum()
        })
        .collect();
    let block = |w: usize| -> Vec<f64> {
        (0..n.saturating_sub(w - 1)).map(|i| -0.691 + db(ms[i..i + w].iter().sum::<f64>() / w as f64)).collect()
    };
    let m400 = block(4);
    let gated: Vec<f64> = m400.iter().copied().filter(|&l| l > -70.0).collect();
    let mean_l =
        |v: &[f64]| -0.691 + db(v.iter().map(|l| 10f64.powf((l + 0.691) / 10.0)).sum::<f64>() / v.len().max(1) as f64);
    let rel = mean_l(&gated) - 10.0;
    let g2: Vec<f64> = gated.iter().copied().filter(|&l| l > rel).collect();
    let integrated = if g2.is_empty() { -70.0 } else { mean_l(&g2) };
    let st = block(30);
    let mut st_g: Vec<f64> = st.iter().copied().filter(|&l| l > -70.0 && l > mean_l(&st) - 20.0).collect();
    st_g.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| st_g.get(((st_g.len() as f64 - 1.0) * p) as usize).copied().unwrap_or(-70.0);
    Loudness {
        integrated_lufs: integrated,
        max_short_term: st.iter().copied().fold(-120.0, f64::max),
        range_lu: pct(0.95) - pct(0.10),
        short_term: st.iter().map(|&v| v as f32).collect(),
    }
}

// ---- onsets and tempo --------------------------------------------------------------------------------------
/// spectral flux (the log magnitude's rise, summed over lo..hi Hz) per frame
pub fn flux(s: &Spectrogram, lo: f64, hi: f64) -> Vec<f32> {
    let a = (lo * s.nfft as f64 / s.rate as f64) as usize;
    let b = ((hi * s.nfft as f64 / s.rate as f64) as usize).min(s.nfft / 2);
    let mut out = vec![0f32; s.db.len()];
    for i in 1..s.db.len() {
        let (p, q) = (&s.db[i - 1], &s.db[i]);
        out[i] = (a..=b).map(|k| (q[k].max(-80.0) - p[k].max(-80.0)).max(0.0)).sum::<f32>() / (b - a + 1) as f32;
    }
    out
}

/// peaks of the flux above its local mean (times, seconds; strength)
pub fn onsets(s: &Spectrogram, lo: f64, hi: f64, sens: f32) -> Vec<(f64, f32)> {
    let f = flux(s, lo, hi);
    let w = ((0.1 * s.rate as f64 / s.hop as f64) as usize).max(2);
    let min_gap = ((0.05 * s.rate as f64 / s.hop as f64) as usize).max(1);
    let mut out: Vec<(f64, f32)> = Vec::new();
    let mut last = 0usize;
    for i in 1..f.len().saturating_sub(1) {
        let lo_i = i.saturating_sub(w);
        let hi_i = (i + w).min(f.len());
        let mean = f[lo_i..hi_i].iter().sum::<f32>() / (hi_i - lo_i) as f32;
        let max = f[lo_i..hi_i].iter().copied().fold(0f32, f32::max);
        if f[i] == max && f[i] > mean * (1.0 + sens) + 0.3 && (out.is_empty() || i - last >= min_gap) {
            out.push((s.frame_time(i), f[i]));
            last = i;
        }
    }
    out
}

pub struct Tempo {
    pub bpm: f64,
    /// the first beat's time (the grid's phase), seconds
    pub phase: f64,
    /// the first downbeat (of 4/4 bars), seconds: the beat of the four with the strongest low-band onsets
    pub downbeat: f64,
    pub confidence: f64,
}

pub fn tempo(s: &Spectrogram, lo_bpm: f64, hi_bpm: f64) -> Tempo {
    let f = flux(s, 30.0, 8000.0);
    let m = f.iter().sum::<f32>() / f.len().max(1) as f32;
    let f: Vec<f64> = f.iter().map(|&v| (v - m) as f64).collect();
    let fr = s.rate as f64 / s.hop as f64;
    let lag = |bpm: f64| 60.0 * fr / bpm;
    // autocorrelation, with its multiples (2x, 4x) to favour the beat that also makes bars
    let ac = |l: f64| -> f64 {
        let li = l as usize;
        let t = l - li as f64;
        let n = f.len().saturating_sub(li + 1);
        (0..n).map(|i| f[i] * (f[i + li] * (1.0 - t) + f[i + li + 1] * t)).sum::<f64>() / n.max(1) as f64
    };
    let mut best = (0.0, f64::MIN);
    let mut bpm = lo_bpm;
    while bpm <= hi_bpm {
        let l = lag(bpm);
        let score = ac(l) + 0.5 * ac(2.0 * l) + 0.25 * ac(4.0 * l);
        if score > best.1 {
            best = (bpm, score);
        }
        bpm += 0.05;
    }
    // refine: the tempo whose grid, folded over the whole track, gathers the flux into the sharpest peak
    // (a small tempo error drifts the grid by a beat over a few minutes, which smears the fold)
    let sharp = |bpm: f64| -> f64 {
        let period = lag(bpm);
        let mut acc = vec![0f64; 96];
        for (i, &v) in f.iter().enumerate() {
            acc[((i as f64 % period) / period * 96.0) as usize % 96] += v.max(0.0);
        }
        let mean = acc.iter().sum::<f64>() / 96.0;
        acc.iter().copied().fold(0.0, f64::max) / mean.max(1e-12)
    };
    let mut fine = (best.0, sharp(best.0));
    let mut b = best.0 - 0.15;
    while b <= best.0 + 0.15 {
        let v = sharp(b);
        if v > fine.1 {
            fine = (b, v);
        }
        b += 0.002;
    }
    let bpm = fine.0;
    let zero = ac(0.0).max(1e-12);
    // the phase: the offset whose grid collects the most flux
    let beat = lag(bpm);
    let fold = |sig: &[f64], period: f64, n: usize| -> Vec<f64> {
        let mut acc = vec![0f64; n];
        for (i, &v) in sig.iter().enumerate() {
            let p = (i as f64 % period) / period * n as f64;
            acc[(p as usize).min(n - 1)] += v.max(0.0);
        }
        acc
    };
    let acc = fold(&f, beat, 64);
    let k = acc.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).unwrap().0;
    let phase_frames = k as f64 / 64.0 * beat;
    let phase = (phase_frames * s.hop as f64 + s.nfft as f64 / 2.0) / s.rate as f64;
    // downbeat: which of the four beats has the strongest low-band (kick, bass) onsets
    let lowf = flux(s, 30.0, 150.0);
    let mut beats = [0f64; 4];
    let mut t = phase_frames;
    let mut j = 0;
    while (t as usize) < lowf.len() {
        let i = t as usize;
        beats[j % 4] += lowf[i.saturating_sub(1)..(i + 2).min(lowf.len())].iter().copied().fold(0f32, f32::max) as f64;
        t += beat;
        j += 1;
    }
    let d = (0..4).max_by(|&a, &b| beats[a].partial_cmp(&beats[b]).unwrap()).unwrap();
    Tempo { bpm, phase, downbeat: phase + d as f64 * 60.0 / bpm, confidence: best.1 / zero }
}

// ---- chroma, key, chords -----------------------------------------------------------------------------------
/// a 12-bin pitch-class profile per frame from lo..hi Hz (power, each frame normalised to sum 1)
pub fn chroma(s: &Spectrogram, lo: f64, hi: f64) -> Vec<[f32; 12]> {
    let a = ((lo * s.nfft as f64 / s.rate as f64) as usize).max(1);
    let b = ((hi * s.nfft as f64 / s.rate as f64) as usize).min(s.nfft / 2);
    let pc: Vec<usize> =
        (0..=s.nfft / 2).map(|k| (hz_to_midi(s.bin_hz(k).max(1.0)).round() as i64).rem_euclid(12) as usize).collect();
    s.db.par_iter()
        .map(|f| {
            let mut c = [0f32; 12];
            // peaks only: a bin counts where it is a local maximum, which keeps the noise floor out
            for k in a.max(1)..b {
                if f[k] > f[k - 1] && f[k] >= f[k + 1] && f[k] > -90.0 {
                    c[pc[k]] += 10f32.powf(f[k] / 10.0);
                }
            }
            let sum: f32 = c.iter().sum::<f32>() + 1e-20;
            c.iter_mut().for_each(|v| *v /= sum);
            c
        })
        .collect()
}

pub fn mean_chroma(c: &[[f32; 12]]) -> [f32; 12] {
    let mut m = [0f32; 12];
    for f in c {
        for k in 0..12 {
            m[k] += f[k];
        }
    }
    let s: f32 = m.iter().sum::<f32>() + 1e-20;
    m.iter_mut().for_each(|v| *v /= s);
    m
}

fn corr(a: &[f32], b: &[f32]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f32>() as f64 / n, b.iter().sum::<f32>() as f64 / n);
    let (mut c, mut va, mut vb) = (0f64, 0f64, 0f64);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (x as f64 - ma, y as f64 - mb);
        c += x * y;
        va += x * x;
        vb += y * y;
    }
    c / (va * vb).sqrt().max(1e-20)
}

/// the key (Krumhansl-Kessler profiles): the best few (name, correlation)
pub fn key(c: &[f32; 12]) -> Vec<(String, f64)> {
    const MAJ: [f32; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
    const MIN: [f32; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];
    let mut out = Vec::new();
    for r in 0..12 {
        let rot = |p: &[f32; 12]| -> Vec<f32> { (0..12).map(|k| p[(k + 12 - r) % 12]).collect() };
        out.push((format!("{} major", NOTE_NAMES[r]), corr(&rot(&MAJ), c)));
        out.push((format!("{} minor", NOTE_NAMES[r]), corr(&rot(&MIN), c)));
    }
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    out.truncate(4);
    out
}

/// chord templates: (suffix, intervals)
const CHORDS: [(&str, &[usize]); 9] = [
    ("", &[0, 4, 7]),
    ("m", &[0, 3, 7]),
    ("7", &[0, 4, 7, 10]),
    ("maj7", &[0, 4, 7, 11]),
    ("m7", &[0, 3, 7, 10]),
    ("sus4", &[0, 5, 7]),
    ("sus2", &[0, 2, 7]),
    ("dim", &[0, 3, 6]),
    ("5", &[0, 7]),
];

/// the best chord for a chroma (and, if given, a bass chroma that favours its root); with its score
pub fn chord(c: &[f32; 12], bass: Option<&[f32; 12]>) -> (String, f64) {
    let mut best = (String::from("N"), f64::MIN);
    for r in 0..12 {
        for (suf, iv) in CHORDS.iter() {
            let inside: f64 = iv.iter().map(|&i| c[(r + i) % 12] as f64).sum();
            let outside: f64 = 1.0 - inside;
            // a bigger template must earn its extra notes: a small penalty a note
            let mut s = inside - 0.6 * outside - 0.04 * iv.len() as f64;
            if let Some(b) = bass {
                s += 0.35 * b[r] as f64;
            }
            if s > best.1 {
                best = (format!("{}{}", NOTE_NAMES[r], suf), s);
            }
        }
    }
    best
}
