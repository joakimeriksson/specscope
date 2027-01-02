//! A single voice's pitch (YIN), its tuning, vibrato and drift, its harmonics, and its amplitude envelope (ADSR).

use crate::features::{db, hz_to_midi, note_name};
use rayon::prelude::*;
use rustfft::{num_complex::Complex, FftPlanner};
use serde::Serialize;

#[derive(Serialize, Clone, Copy)]
pub struct PitchFrame {
    pub t: f64,
    /// 0 where unvoiced
    pub hz: f64,
    /// YIN's aperiodicity (0 a pure tone .. 1 noise)
    pub aperiodicity: f64,
    pub rms_db: f64,
}

/// YIN (de Cheveigné & Kawahara 2002) with parabolic interpolation; frames of `win` samples every `hop`
pub fn yin(x: &[f32], rate: u32, fmin: f64, fmax: f64, hop: usize, threshold: f64) -> Vec<PitchFrame> {
    let tau_max = (rate as f64 / fmin).ceil() as usize;
    let tau_min = (rate as f64 / fmax).floor().max(2.0) as usize;
    let win = tau_max * 2;
    if x.len() < win + tau_max {
        return vec![];
    }
    let n = (x.len() - win - tau_max) / hop;
    (0..n)
        .into_par_iter()
        .map(|i| {
            let s = &x[i * hop..i * hop + win + tau_max];
            let rms = db(s[..win].iter().map(|&v| (v * v) as f64).sum::<f64>() / win as f64);
            let mut d = vec![0f64; tau_max + 1];
            for tau in 1..=tau_max {
                let mut acc = 0f64;
                for j in 0..win {
                    let e = (s[j] - s[j + tau]) as f64;
                    acc += e * e;
                }
                d[tau] = acc;
            }
            // the cumulative mean normalised difference
            let mut cm = vec![1f64; tau_max + 1];
            let mut run = 0f64;
            for tau in 1..=tau_max {
                run += d[tau];
                cm[tau] = d[tau] * tau as f64 / run.max(1e-20);
            }
            let mut tau = 0;
            for t in tau_min..tau_max {
                if cm[t] < threshold {
                    // the deepest dip near there: a resonance puts smaller ones on the way down to it
                    let end = (t + t / 5 + 2).min(tau_max);
                    let t = (t..end).min_by(|&a, &b| cm[a].total_cmp(&cm[b])).unwrap_or(t);
                    tau = t;
                    break;
                }
            }
            let t = i as f64 * hop as f64 / rate as f64 + win as f64 / 2.0 / rate as f64;
            if tau == 0 || rms < -70.0 {
                let ap = cm[tau_min..tau_max].iter().copied().fold(1.0, f64::min);
                return PitchFrame { t, hz: 0.0, aperiodicity: ap, rms_db: rms };
            }
            let (a, b, c) = (cm[tau - 1], cm[tau], cm[(tau + 1).min(tau_max)]);
            let den = a - 2.0 * b + c;
            let shift = if den.abs() > 1e-12 { 0.5 * (a - c) / den } else { 0.0 };
            PitchFrame { t, hz: rate as f64 / (tau as f64 + shift), aperiodicity: b, rms_db: rms }
        })
        .collect()
}

#[derive(Serialize)]
pub struct Tuning {
    pub voiced_frames: usize,
    pub median_hz: f64,
    pub note: String,
    /// the median's distance from the nearest equal-tempered note (A4 = `a4`), cents
    pub cents: f64,
    /// the pitch's spread (inter-quartile range), cents
    pub spread_cents: f64,
    /// the trend from the first voiced third to the last, cents
    pub drift_cents: f64,
    /// vibrato: the strongest modulation 2..12 Hz of the pitch, and its depth (peak, cents)
    pub vibrato_hz: f64,
    pub vibrato_cents: f64,
}

pub fn tuning(frames: &[PitchFrame], a4: f64, hop_s: f64) -> Option<Tuning> {
    let v: Vec<&PitchFrame> = frames.iter().filter(|f| f.hz > 0.0 && f.aperiodicity < 0.3).collect();
    if v.len() < 5 {
        return None;
    }
    let mut hz: Vec<f64> = v.iter().map(|f| f.hz).collect();
    hz.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = hz[hz.len() / 2];
    let m = 69.0 + 12.0 * (med / a4).log2();
    let near = m.round();
    let cents_of = |f: f64| 1200.0 * (f / med).log2();
    let q = |p: f64| hz[((hz.len() - 1) as f64 * p) as usize];
    let third = v.len() / 3;
    let mean_c = |s: &[&PitchFrame]| s.iter().map(|f| cents_of(f.hz)).sum::<f64>() / s.len().max(1) as f64;
    // vibrato: a DFT of the (detrended) cents curve over 2..12 Hz
    let c: Vec<f64> = v.iter().map(|f| cents_of(f.hz)).collect();
    let mc = c.iter().sum::<f64>() / c.len() as f64;
    let (mut best_f, mut best_a) = (0.0, 0.0);
    let dur = c.len() as f64 * hop_s;
    let mut f = 2.0;
    while f <= 12.0 && dur > 0.5 {
        let (mut re, mut im) = (0f64, 0f64);
        for (i, &x) in c.iter().enumerate() {
            let ph = 2.0 * std::f64::consts::PI * f * i as f64 * hop_s;
            re += (x - mc) * ph.cos();
            im += (x - mc) * ph.sin();
        }
        let amp = 2.0 * (re * re + im * im).sqrt() / c.len() as f64;
        if amp > best_a {
            best_a = amp;
            best_f = f;
        }
        f += 0.05;
    }
    Some(Tuning {
        voiced_frames: v.len(),
        median_hz: med,
        note: note_name(near as i32),
        cents: (m - near) * 100.0,
        spread_cents: cents_of(q(0.75)) - cents_of(q(0.25)),
        drift_cents: mean_c(&v[v.len() - third..]) - mean_c(&v[..third]),
        vibrato_hz: best_f,
        vibrato_cents: best_a,
    })
}

#[derive(Serialize)]
pub struct Partial {
    pub n: usize,
    pub hz: f64,
    /// the harmonic's expected frequency (n x f0) and how far the measured peak is from it
    pub expected_hz: f64,
    pub deviation_cents: f64,
    /// level relative to the strongest partial, dB
    pub level_db: f64,
}

#[derive(Serialize)]
pub struct Partials {
    pub f0: f64,
    pub partials: Vec<Partial>,
    /// even partials' energy vs odd's (dB): square-like waves are strongly negative
    pub even_odd_db: f64,
    /// a fit of the levels' fall in dB per octave (saw ~ -6, triangle ~ -12)
    pub slope_db_per_octave: f64,
    /// harmonic vs everything else in the spectrum (dB): noise and inharmonic content
    pub harmonic_to_noise_db: f64,
}

/// the harmonics of a steady stretch: one long windowed FFT, a peak searched near each n x f0
pub fn partials(x: &[f32], rate: u32, f0: f64, count: usize) -> Partials {
    let n = x.len().next_power_of_two().min(1 << 20).max(4096);
    let w: Vec<f32> = (0..x.len().min(n))
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / x.len().min(n) as f32).cos())
        .collect();
    let mut buf: Vec<Complex<f32>> =
        (0..n).map(|i| Complex::new(if i < w.len() { x[i] * w[i] } else { 0.0 }, 0.0)).collect();
    FftPlanner::<f32>::new().plan_fft_forward(n).process(&mut buf);
    let p: Vec<f64> = buf[..n / 2].iter().map(|c| c.norm_sqr() as f64).collect();
    let bin = rate as f64 / n as f64;
    let mut out = Vec::new();
    let mut harm = 0f64;
    let mut used = vec![false; p.len()];
    for h in 1..=count {
        let e = f0 * h as f64;
        if e >= rate as f64 / 2.0 - bin * 4.0 {
            break;
        }
        // search +-35 cents
        let a = ((e * 2f64.powf(-0.35 / 12.0)) / bin) as usize;
        let b = (((e * 2f64.powf(0.35 / 12.0)) / bin) as usize + 1).min(p.len() - 2);
        let k = (a..=b).max_by(|&i, &j| p[i].partial_cmp(&p[j]).unwrap()).unwrap_or(a);
        let (y0, y1, y2) = (p[k - 1].max(1e-30).ln(), p[k].max(1e-30).ln(), p[k + 1].max(1e-30).ln());
        let den = y0 - 2.0 * y1 + y2;
        let d = if den.abs() > 1e-12 { 0.5 * (y0 - y2) / den } else { 0.0 };
        let hz = (k as f64 + d) * bin;
        // the peak's energy: its +-3 bins (the window's main lobe)
        let lo = k.saturating_sub(3);
        let hi = (k + 3).min(p.len() - 1);
        let en: f64 = p[lo..=hi].iter().sum();
        for u in used.iter_mut().take(hi + 1).skip(lo) {
            *u = true;
        }
        harm += en;
        out.push(Partial { n: h, hz, expected_hz: e, deviation_cents: 1200.0 * (hz / e).log2(), level_db: db(en) });
    }
    let top = out.iter().map(|p| p.level_db).fold(f64::MIN, f64::max);
    for q in out.iter_mut() {
        q.level_db -= top;
    }
    let lin = |pp: &Partial| 10f64.powf(pp.level_db / 10.0);
    let even: f64 = out.iter().filter(|q| q.n % 2 == 0).map(lin).sum();
    let odd: f64 = out.iter().filter(|q| q.n % 2 == 1).map(lin).sum();
    // slope: least squares of level vs log2(n) over the partials above -60 dB
    let pts: Vec<(f64, f64)> =
        out.iter().filter(|q| q.level_db > -60.0).map(|q| ((q.n as f64).log2(), q.level_db)).collect();
    let slope = if pts.len() >= 3 {
        let (mx, my) = (
            pts.iter().map(|p| p.0).sum::<f64>() / pts.len() as f64,
            pts.iter().map(|p| p.1).sum::<f64>() / pts.len() as f64,
        );
        pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>()
            / pts.iter().map(|p| (p.0 - mx).powi(2)).sum::<f64>().max(1e-12)
    } else {
        0.0
    };
    let lo_k = (f0 * 0.5 / bin) as usize;
    let rest: f64 = p.iter().enumerate().filter(|(k, _)| *k > lo_k && !used[*k]).map(|(_, v)| v).sum();
    Partials {
        f0,
        partials: out,
        even_odd_db: db(even) - db(odd),
        slope_db_per_octave: slope,
        harmonic_to_noise_db: db(harm) - db(rest),
    }
}

#[derive(Serialize)]
pub struct Envelope {
    pub onset_s: f64,
    pub peak_db: f64,
    /// 10 % -> 90 % of the peak (amplitude), ms
    pub attack_ms: f64,
    /// from the peak to within 1 dB of the sustain level, ms
    pub decay_ms: f64,
    /// the level held after the decay (dB below the peak); None if the note dies away (no plateau)
    pub sustain_db: Option<f64>,
    /// from the release's start to -40 dB under where it began, ms (None if no release is seen)
    pub release_ms: Option<f64>,
    /// the whole curve, dB, every `step_ms`
    pub step_ms: f64,
    pub curve_db: Vec<f32>,
}

/// a note's ADSR from its RMS envelope (2 ms steps, 5 ms windows); `release_at` the key-up time if known
pub fn envelope(x: &[f32], rate: u32, release_at: Option<f64>) -> Envelope {
    let step = (rate as f64 * 0.002) as usize;
    let win = (rate as f64 * 0.005) as usize;
    let n = x.len().saturating_sub(win) / step;
    let e: Vec<f64> = (0..n)
        .map(|i| (x[i * step..i * step + win].iter().map(|&v| (v * v) as f64).sum::<f64>() / win as f64).sqrt())
        .collect();
    // the slower curve (25 ms windows, longer than a low note's cycle) for the decay, the sustain and the release
    let win2 = (rate as f64 * 0.025) as usize;
    let curve: Vec<f32> = (0..n)
        .map(|i| {
            let c = i * step + win / 2;
            let (a, b) = (c.saturating_sub(win2 / 2), (c + win2 / 2).min(x.len()));
            let p = x[a..b].iter().map(|&v| (v * v) as f64).sum::<f64>() / (b - a).max(1) as f64;
            (10.0 * (p + 1e-18).log10()) as f32
        })
        .collect();
    let peak = e.iter().copied().fold(0.0, f64::max).max(1e-9);
    let ms = |i: usize| i as f64 * 2.0;
    let onset = e.iter().position(|&v| v > peak * 0.01).unwrap_or(0);
    let pk = (onset..e.len()).max_by(|&a, &b| e[a].partial_cmp(&e[b]).unwrap()).unwrap_or(onset);
    let a10 = (onset..=pk).find(|&i| e[i] >= 0.1 * peak).unwrap_or(onset);
    let a90 = (onset..=pk).find(|&i| e[i] >= 0.9 * peak).unwrap_or(pk);
    let rel_i = release_at.map(|t| ((t * rate as f64) as usize / step).min(e.len().saturating_sub(1)));
    let end = rel_i.unwrap_or(e.len());
    // sustain: the median level of the last third before the release, if the level there is flat (+-1.5 dB)
    let span = &curve[pk..end.max(pk + 1).min(curve.len())];
    let tail = &span[span.len() * 2 / 3..];
    let (sustain, decay_end) = if tail.len() > 10 {
        let mut s: Vec<f32> = tail.to_vec();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = s[s.len() / 2];
        let flat = s[s.len() * 9 / 10] - s[s.len() / 10] < 3.0;
        let pkdb = curve[pk..(pk + 25).min(curve.len())].iter().copied().fold(f32::MIN, f32::max);
        if flat && med > pkdb - 60.0 {
            let d = (pk..end).find(|&i| (curve[i] - med).abs() < 1.0).unwrap_or(pk);
            (Some((med - pkdb) as f64), d)
        } else {
            let d = (pk..e.len()).find(|&i| curve[i] < pkdb - 40.0).unwrap_or(e.len() - 1);
            (None, d)
        }
    } else {
        (None, pk)
    };
    let release_ms = rel_i.and_then(|r| {
        let start = curve.get(r).copied()?;
        (r..curve.len()).find(|&i| curve[i] < start - 40.0).map(|i| ms(i - r))
    });
    Envelope {
        onset_s: ms(onset) / 1000.0,
        peak_db: 20.0 * peak.log10(),
        attack_ms: ms(a90.saturating_sub(a10)),
        decay_ms: ms(decay_end.saturating_sub(pk)),
        sustain_db: sustain,
        release_ms,
        step_ms: 2.0,
        curve_db: curve,
    }
}

pub fn midi_of(hz: f64) -> f64 {
    hz_to_midi(hz)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn saw(f: f64, rate: u32, secs: f64) -> Vec<f32> {
        (0..(rate as f64 * secs) as usize)
            .map(|i| ((f * i as f64 / rate as f64).fract() * 2.0 - 1.0) as f32 * 0.5)
            .collect()
    }
    #[test]
    fn yin_finds_a_saw() {
        let x = saw(220.0, 48000, 1.0);
        let fr = yin(&x, 48000, 40.0, 2000.0, 480, 0.15);
        let t = tuning(&fr, 440.0, 0.01).unwrap();
        assert_eq!(t.note, "A3");
        assert!(t.cents.abs() < 2.0, "{}", t.cents);
    }
    #[test]
    fn saw_partials() {
        let x = saw(110.0, 48000, 1.0);
        let p = partials(&x, 48000, 110.0, 16);
        assert!((p.slope_db_per_octave + 6.0).abs() < 1.5, "slope {}", p.slope_db_per_octave);
        assert!((p.partials[1].level_db + 6.0).abs() < 1.0);
    }
}
