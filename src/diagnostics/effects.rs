//! Signs of effects, read from the sound alone. Each is an estimate with other explanations, which its caveats name.

use super::report::*;
use super::stats::{fit, mad, mean, median, periodic, quantile};
use crate::audio::Audio;
use crate::features;
use crate::pitch;
use crate::stft::{stft, Spectrogram};
use rayon::prelude::*;
use rustfft::{num_complex::Complex, FftPlanner};

const BANDS: [(&str, f64, f64); 3] = [("low", 40.0, 250.0), ("mid", 250.0, 2000.0), ("high", 2000.0, 12000.0)];

// ---- decay -------------------------------------------------------------------------------------------------
pub fn decay(s: &Spectrogram, on: &[Onset], seconds: f64) -> Decay {
    let dt = s.hop as f64 / s.rate as f64;
    let frame = |t: f64| ((t * s.rate as f64 - s.nfft as f64 / 2.0) / s.hop as f64).round().max(0.0) as usize;
    let bands: Vec<BandDecay> = BANDS
        .iter()
        .filter(|b| b.1 < s.rate as f64 * 0.45)
        .map(|&(band, lo, hi)| {
            let hi = hi.min(s.rate as f64 * 0.45);
            let e: Vec<f64> = s.band_db(lo, hi).iter().map(|&v| v as f64).collect();
            let loudest = e.iter().copied().fold(f64::MIN, f64::max);
            let floor = quantile(&e, 0.05).max(-90.0);
            let (mut rt, mut late, mut r2) = (vec![], vec![], vec![]);
            for (i, o) in on.iter().enumerate() {
                let end = on.get(i + 1).map_or(seconds, |n| n.time_s - 0.02);
                if end - o.time_s < 0.2 {
                    continue; // the next sound comes too soon to hear this one die
                }
                let (a, b) = (frame(o.time_s).min(e.len()), frame(end).min(e.len()));
                let head = &e[a..b.min(a + (0.1 / dt) as usize + 1)];
                let Some(p) = (0..head.len()).max_by(|&i, &j| head[i].total_cmp(&head[j])).map(|k| a + k) else {
                    continue;
                };
                if e[p] < loudest - 40.0 {
                    continue; // nothing of this sound in this band
                }
                // from 5 dB under the peak until 35 dB under it, or near the noise
                let stop = (e[p] - 35.0).max(floor + 6.0);
                let from = (p..b).find(|&i| e[i] < e[p] - 5.0).unwrap_or(b);
                let to = (from..b).find(|&i| e[i] < stop).unwrap_or(b);
                let pts: Vec<(f64, f64)> = (from..to).map(|i| (i as f64 * dt, e[i])).collect();
                if pts.len() < 4 || pts[0].1 - pts[pts.len() - 1].1 < 8.0 {
                    continue;
                }
                let (slope, r) = fit(&pts);
                if slope >= 0.0 || r < 0.6 {
                    continue;
                }
                rt.push(-60.0 / slope);
                r2.push(r);
                let split = (p + (0.05 / dt).round() as usize).min(b);
                let sum = |r: std::ops::Range<usize>| e[r].iter().map(|v| 10f64.powf(v / 10.0)).sum::<f64>();
                late.push(features::db(sum(split..b)) - features::db(sum(p..split)));
            }
            let some = !rt.is_empty();
            BandDecay {
                band,
                lo_hz: lo,
                hi_hz: hi,
                rt60_like_s: some.then(|| median(&rt)),
                late_to_early_db: some.then(|| median(&late)),
                decays_used: rt.len(),
                mean_r2: mean(&r2),
            }
        })
        .collect();
    let most = bands.iter().map(|b| b.decays_used).max().unwrap_or(0);
    let r2 = bands.iter().map(|b| b.mean_r2).fold(0.0, f64::max);
    let mut caveats =
        vec!["a long release, an open hat or a held note decays like a reverb: compare with the same notes dry"
            .to_string()];
    if most == 0 {
        caveats.push("no sound was left alone long enough to hear it die away".into());
    } else if most < 3 {
        caveats.push("only one or two decays were clean enough to read".into());
    }
    let window = s.nfft as f64 / s.rate as f64;
    if bands.iter().any(|b| b.rt60_like_s.is_some_and(|t| t < 4.0 * window)) {
        caveats.push(format!(
            "decays under {:.0} ms are near this analysis's own window and read too long",
            4000.0 * window
        ));
    }
    Decay { bands, confidence: Confidence::new(0.7 * r2 * (0.4 + most as f64 / 5.0).min(1.0), caveats) }
}

// ---- echo --------------------------------------------------------------------------------------------------
/// the mean power cepstrum of the sounding stretches of six seconds. An echo of gain g after d seconds is a peak near g
/// at d
fn cepstrum(x: &[f32], rate: u32, longest: f64) -> Vec<f64> {
    let six = rate as usize * 6;
    let whole = x.len() <= six;
    let (len, hop) = if whole { (x.len(), x.len().max(1)) } else { (six, six / 2) };
    // room for the echoes' own echoes: what does not fit folds back as peaks at wrong delays. The fade (20 % in
    // `longest`, taken out again below) makes the late ones small
    let n = (2 * len + (longest * rate as f64) as usize).next_power_of_two();
    let fade = -(0.8f64.ln()) / (longest * rate as f64);
    let energy = |a: &[f32]| a.iter().map(|&v| (v * v) as f64).sum::<f64>() / a.len().max(1) as f64;
    let starts: Vec<usize> = (0..).map(|i| i * hop).take_while(|a| a + len <= x.len()).collect();
    let loud = starts.iter().map(|&a| energy(&x[a..a + len])).fold(0.0, f64::max);
    let starts: Vec<usize> =
        starts.into_iter().filter(|&a| loud > 0.0 && energy(&x[a..a + len]) > loud * 1e-3).take(64).collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let keep = ((longest * rate as f64) as usize + 2).min(n / 2);
    let sums = starts
        .par_iter()
        .map(|&a| {
            let mut b = vec![Complex::new(0f32, 0.0); n];
            for (i, (o, &v)) in b.iter_mut().zip(&x[a..a + len]).enumerate() {
                let w = if whole { 1.0 } else { 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / len as f64).cos() };
                o.re = v * (w * (-fade * i as f64).exp()) as f32;
            }
            fft.process(&mut b);
            let p: Vec<f64> = b.iter().map(|c| c.norm_sqr() as f64).collect();
            // (where there is next to nothing its log would be all noise: hold it at 50 dB under the mean)
            let hold = mean(&p) * 1e-5 + 1e-30;
            for (c, &v) in b.iter_mut().zip(&p) {
                *c = Complex::new((v + hold).ln() as f32, 0.0);
            }
            fft.process(&mut b);
            b[..keep].iter().map(|c| c.re as f64 / n as f64).collect::<Vec<f64>>()
        })
        .reduce(|| vec![0.0; keep], |a, b| a.iter().zip(&b).map(|(x, y)| x + y).collect());
    sums.iter().enumerate().map(|(i, v)| v * (fade * i as f64).exp() / starts.len().max(1) as f64).collect()
}

fn subdivision(delay: f64, bpm: f64) -> Subdivision {
    const D: [(&str, f64); 13] = [
        ("1/32", 0.125),
        ("1/16 triplet", 1.0 / 6.0),
        ("1/16", 0.25),
        ("1/8 triplet", 1.0 / 3.0),
        ("dotted 1/16", 0.375),
        ("1/8", 0.5),
        ("1/4 triplet", 2.0 / 3.0),
        ("dotted 1/8", 0.75),
        ("1/4", 1.0),
        ("dotted 1/4", 1.5),
        ("1/2", 2.0),
        ("dotted 1/2", 3.0),
        ("1/1", 4.0),
    ];
    let beat = 60.0 / bpm;
    let (name, b) = D
        .into_iter()
        .min_by(|a, b| (delay / beat / a.1).ln().abs().total_cmp(&(delay / beat / b.1).ln().abs()))
        .unwrap();
    Subdivision { name, exact_ms: b * beat * 1000.0, error_ms: (delay - b * beat) * 1000.0 }
}

pub fn echo(x: &[f32], rate: u32, on: &[Onset], bpm: Option<f64>) -> Echo {
    let fs = rate as f64;
    let (lo, hi) = (0.02, 1.5f64.min(x.len() as f64 / fs * 0.9));
    let mut caveats =
        vec!["a part that repeats itself exactly looks like an echo: compare with the same notes dry".to_string()];
    if hi <= lo {
        caveats.push("too short to look for an echo".into());
        return Echo { candidates: vec![], confidence: Confidence::new(0.0, caveats) };
    }
    let c = cepstrum(x, rate, hi);
    let (a, b) = ((lo * fs) as usize, ((hi * fs) as usize).min(c.len().saturating_sub(1)));
    // a pitch's period and its multiples are peaks too, strongest below the echoes' range
    let pitch = ((fs * 0.001) as usize..a.min(c.len())).max_by(|&i, &j| c[i].total_cmp(&c[j])).filter(|&p| c[p] > 0.05);
    let mut found: Vec<(f64, f64, f64)> = vec![];
    let near = (fs * 0.005) as usize;
    let block = (fs * 0.1) as usize;
    let noise: Vec<f64> = c[a..b].chunks(block).map(|w| mad(w).max(1e-5)).collect();
    for i in a.max(1)..b {
        let sigma = noise[((i - a) / block).min(noise.len() - 1)];
        if c[i] < 0.04 || c[i] < 8.0 * sigma || c[i] < c[i - 1] || c[i] < c[i + 1] {
            continue;
        }
        if c[i.saturating_sub(near)..(i + near).min(c.len())].iter().any(|&v| v > c[i]) {
            continue;
        }
        if let Some(p) = pitch {
            let k = (i as f64 / p as f64).round();
            if k <= 40.0 && (i as f64 - k * p as f64).abs() < 1.5 + 0.5 * k && c[p] > c[i] {
                continue;
            }
        }
        let den = c[i - 1] - 2.0 * c[i] + c[i + 1];
        let shift = if den.abs() > 1e-12 { 0.5 * (c[i - 1] - c[i + 1]) / den } else { 0.0 };
        found.push(((i as f64 + shift.clamp(-0.5, 0.5)) / fs, c[i], c[i] / sigma));
    }
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.truncate(3);
    let mut candidates: Vec<EchoCandidate> = found
        .into_iter()
        .map(|(d, strength, sigmas)| {
            let steps: Vec<f64> = on
                .iter()
                .filter_map(|o| {
                    let n = on.iter().find(|n| (n.time_s - o.time_s - d).abs() < 0.006)?;
                    Some(n.peak_dbfs - o.peak_dbfs)
                })
                .collect();
            let repeat = (!steps.is_empty()).then(|| median(&steps));
            EchoCandidate {
                delay_ms: d * 1000.0,
                strength,
                sigmas,
                repeat_level_db: repeat,
                likely_rhythm: steps.len() >= 2 && repeat.is_some_and(|r| r > -1.5),
                subdivision: bpm.map(|b| subdivision(d, b)),
            }
        })
        .collect();
    candidates.sort_by_key(|c| c.likely_rhythm); // (stable: each kind stays strongest first)
    if candidates.iter().any(|c| c.likely_rhythm) {
        caveats.push("some repeats are as loud as what they repeat: that is more likely the rhythm".into());
    }
    let best = candidates.iter().filter(|c| !c.likely_rhythm).map(|c| c.strength).fold(0.0, f64::max);
    let score = if candidates.is_empty() { 0.3 } else { 0.1 + (best * 1.5).min(0.65) };
    if candidates.is_empty() {
        caveats.push("a quiet or filtered echo, or one modulated in time, can be missed".into());
    }
    Echo { candidates, confidence: Confidence::new(score, caveats) }
}

// ---- dynamics ----------------------------------------------------------------------------------------------
pub fn dynamics(a: &Audio) -> Dynamics {
    let (peak, rms) = (features::peak_db(a), features::rms_total_db(a));
    let (mut flat, mut frames, mut at_top, mut sounding) = (0usize, 0usize, 0usize, 0usize);
    let (mut crest, mut level) = (vec![], vec![]);
    for c in &a.ch {
        let top = c.iter().fold(0f32, |m, v| m.max(v.abs()));
        if top < 1e-4 {
            continue;
        }
        // flat on the ceiling: a sine is within 0.1 % of its top for 3 % of the time at any pitch, a clipped one far more
        for w in c.chunks_exact((a.rate as usize / 50).max(8)) {
            frames += 1;
            let (mut n, mut run, mut longest) = (0usize, 0usize, 0usize);
            for v in w {
                run = if v.abs() >= top * 0.999 { run + 1 } else { 0 };
                n += (run > 0) as usize;
                longest = longest.max(run);
            }
            flat += (longest >= 3 && n * 100 >= w.len() * 8) as usize;
        }
        for w in c.chunks_exact((a.rate as usize / 20).max(8)) {
            let p = w.iter().fold(0f32, |m, v| m.max(v.abs()));
            if p < top * 0.01 {
                continue;
            }
            sounding += 1;
            at_top += (p >= top * 0.944) as usize;
            let r = (w.iter().map(|&v| (v * v) as f64).sum::<f64>() / w.len() as f64).sqrt();
            crest.push(20.0 * (p as f64 / r.max(1e-9)).log10());
            level.push(20.0 * r.max(1e-9).log10());
        }
    }
    let flat_ratio = flat as f64 / frames.max(1) as f64;
    let top_ratio = at_top as f64 / sounding.max(1) as f64;
    let frame_crest = median(&crest);
    // one unmoving tone is at its ceiling all the time without any limiter
    let steady = quantile(&level, 0.9) - quantile(&level, 0.1) < 0.5;
    let clipped = flat_ratio > 0.01;
    let limited = !steady && top_ratio > 0.5 && frame_crest < 12.0;
    let mut caveats = vec!["a square or pulse wave has flat tops and a low crest of its own".to_string()];
    if steady {
        caveats.push("the level hardly moves (a steady tone?): limiting cannot be told from it".into());
    }
    if peak < -1.0 && clipped {
        caveats.push("the flat ceiling is below full scale: clipped before a later gain, or a flat-topped wave".into());
    }
    let sure = if clipped { 0.5 + (flat_ratio * 2.0).min(0.4) } else { 0.5 };
    Dynamics {
        peak_dbfs: peak,
        rms_dbfs: rms,
        crest_db: peak - rms,
        frame_crest_db: frame_crest,
        flat_frame_ratio: flat_ratio,
        ceiling_frame_ratio: top_ratio,
        likely_clipped: clipped,
        likely_limited: limited,
        confidence: Confidence::new(if steady { sure * 0.7 } else { sure }, caveats),
    }
}

// ---- modulation --------------------------------------------------------------------------------------------
/// the longest stretch for which `ok` holds between neighbours
fn longest(n: usize, ok: impl Fn(usize) -> bool) -> std::ops::Range<usize> {
    let (mut best, mut from) = (0..0, 0);
    for i in 0..n {
        if !ok(i) {
            from = i + 1;
        } else if i + 1 - from > best.len() {
            best = from..i + 1;
        }
    }
    best
}

pub fn modulation(x: &[f32], rate: u32, on: &[Onset]) -> Modulation {
    let hop = (rate as usize / 100).max(1);
    let dt = hop as f64 / rate as f64;
    let s = stft(x, rate, 1usize << (rate as f64 * 0.0427).log2().round() as u32, hop);
    let level: Vec<f64> = s.band_db(40.0, rate as f64 * 0.45).iter().map(|&v| v as f64).collect();
    let top = level.iter().copied().fold(f64::MIN, f64::max);
    let mut run = longest(level.len(), |i| level[i] > (top - 45.0).max(-80.0));
    run.end = run.end.min(run.start + (30.0 / dt) as usize); // half a minute shows any LFO
    let seconds = run.len() as f64 * dt;
    let t = |i: usize| s.frame_time(i);
    let here = if run.is_empty() {
        vec![]
    } else {
        on.iter().filter(|o| o.time_s >= t(run.start) && o.time_s <= t(run.end - 1)).map(|o| o.time_s).collect()
    };
    let gap = median(&here.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>());
    let wobble = |v: &[f64], unit: &'static str, lo: f64, min_depth: f64| -> Option<Wobble> {
        let (rate_hz, depth, share) = periodic(v, dt, lo, 15.0)?;
        let multiple = rate_hz * gap;
        let near = here.len() >= 4 && multiple > 0.2 && {
            let m = if multiple >= 1.0 { multiple } else { 1.0 / multiple };
            (m - m.round()).abs() < 0.06 && m.round() <= 4.0
        };
        (depth >= min_depth && share >= 0.25).then_some(Wobble {
            rate_hz,
            depth,
            unit,
            periodic_share: share,
            near_note_rate: near,
        })
    };
    let centre: Vec<f64> = features::centroid(&s)[run.clone()].iter().map(|&v| v as f64).collect();
    let width: Vec<f64> = s.db[run.clone()]
        .par_iter()
        .zip(&centre)
        .map(|(f, &c)| {
            let (mut num, mut den) = (0.0, 0.0);
            for (k, &d) in f.iter().enumerate().skip(1) {
                let p = 10f64.powf(d as f64 / 10.0);
                num += p * (s.bin_hz(k) - c).powi(2);
                den += p;
            }
            (num / (den + 1e-20)).sqrt()
        })
        .collect();
    let least = |v: &[f64]| (median(v) * 0.03).max(5.0);
    // the pitch: one note at a time, over at most ten seconds (YIN is the slow part)
    let from = run.start * hop;
    let part = &x[from.min(x.len())..(from + (seconds.min(10.0) * rate as f64) as usize + s.nfft).min(x.len())];
    let fr = pitch::yin(part, rate, 50.0, 2000.0, hop, 0.15);
    let heard = fr.iter().filter(|f| f.rms_db > -60.0).count();
    let voiced = fr.iter().filter(|f| f.rms_db > -60.0 && f.hz > 0.0).count();
    let share = voiced as f64 / heard.max(1) as f64;
    let note = longest(fr.len(), |i| {
        fr[i].hz > 0.0 && (i == 0 || fr[i - 1].hz <= 0.0 || (1200.0 * (fr[i].hz / fr[i - 1].hz).log2()).abs() < 80.0)
    });
    let hz: Vec<f64> = fr[note].iter().map(|f| f.hz).collect();
    let mid = median(&hz).max(1.0);
    let cents: Vec<f64> = hz.iter().map(|f| 1200.0 * (f / mid).log2()).collect();
    let pitch = if share > 0.5 && cents.len() as f64 * dt > 0.4 { wobble(&cents, "cents", 1.0, 3.0) } else { None };
    let (centroid, bandwidth) = (wobble(&centre, "Hz", 0.2, least(&centre)), wobble(&width, "Hz", 0.2, least(&width)));
    let level = wobble(&level[run], "dB", 0.2, 0.5);
    let mut caveats =
        vec!["a filter envelope on evenly played notes moves like an LFO; vibrato, chorus and a played bend are not told apart".to_string()];
    if share <= 0.5 {
        caveats.push("no single clear pitch (chords, drums or noise): pitch wobble was not measured".into());
    }
    if seconds < 1.5 {
        caveats.push("under 1.5 seconds of unbroken sound: slow movement cannot be seen".into());
    }
    let all = [&centroid, &bandwidth, &level, &pitch];
    if all.iter().any(|w| w.as_ref().is_some_and(|w| w.near_note_rate)) {
        caveats.push("some movement follows the notes' own rate".into());
    }
    let best = all
        .iter()
        .filter_map(|w| w.as_ref())
        .map(|w| w.periodic_share * if w.near_note_rate { 0.3 } else { 1.0 })
        .fold(0.0, f64::max);
    Modulation {
        centroid,
        bandwidth,
        level,
        pitch,
        voiced_share: share,
        onsets_per_s: here.len() as f64 / seconds.max(dt),
        confidence: Confidence::new((0.2 + 0.6 * best) * (seconds / 1.5).min(1.0), caveats),
    }
}
