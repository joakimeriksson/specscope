//! Timeline comparisons use seconds relative to the selected clips. B = A * rate + offset.
use crate::{features as fx, open, pitch, stft::stft, write_json, Audio, RawFmt};
use anyhow::{ensure, Context, Result};
use clap::Args;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Args)]
struct Pair {
    /// Reference clip
    a: String,
    /// Render to compare
    b: String,
    #[command(flatten)]
    raw: RawFmt,
    #[arg(long)]
    json: Option<PathBuf>,
}

impl Pair {
    fn load(&self) -> Result<(Audio, Audio)> {
        ensure!(self.raw.raw_rate > 0 && self.raw.raw_channels > 0, "invalid raw format");
        let read = |s: &str| -> Result<Audio> {
            let a = open(s, &self.raw)?.0;
            ensure!((8000..=192000).contains(&a.rate) && a.seconds() >= 0.1, "{s}: need >=100 ms at 8–192 kHz");
            ensure!(a.ch.iter().flatten().all(|v| v.is_finite()), "non-finite sample");
            Ok(a)
        };
        Ok((read(&self.a)?, read(&self.b)?))
    }
}

#[derive(Args)]
pub struct Align {
    #[command(flatten)]
    pair: Pair,
    /// Largest delay to search in either direction, seconds
    #[arg(long, default_value_t = 2.0)]
    max_lag: f64,
}

#[derive(Args)]
pub struct Compare {
    #[command(flatten)]
    align: Align,
    /// Grid tempo in A
    #[arg(long)]
    bpm: f64,
    /// First beat in A, relative to the clip start
    #[arg(long, default_value_t = 0.0)]
    downbeat: f64,
    /// Use a fixed delay instead of estimating alignment (positive when B is late)
    #[arg(long, allow_hyphen_values = true)]
    offset_ms: Option<f64>,
}

#[derive(Args)]
pub struct Timbre {
    #[command(flatten)]
    pair: Pair,
    /// Fundamental of A, in Hz
    #[arg(long)]
    hz: f64,
    /// Fundamental of B if different
    #[arg(long)]
    hz_b: Option<f64>,
}

const FPS: f64 = 200.0;

#[derive(Debug, Serialize)]
struct Match {
    time_s: f64,
    delay_ms: f64,
    correlation: f64,
    margin: f64,
}

#[derive(Debug, Serialize)]
struct Alignment {
    offset_ms: f64,
    drift_ms_per_min: f64,
    windows: Vec<Match>,
}

impl Alignment {
    fn rate(&self) -> f64 {
        1. + self.drift_ms_per_min / 60000.
    }
    fn at(&self, t: f64) -> f64 {
        t * self.rate() + self.offset_ms / 1000.
    }
    fn print(&self) {
        println!("B relative to A: {:+.1} ms, drift {:+.1} ms/min", self.offset_ms, self.drift_ms_per_min);
        for m in &self.windows {
            println!(
                "{:7.2}s  {:+8.1} ms  correlation {:.2}  margin {:.2}",
                m.time_s, m.delay_ms, m.correlation, m.margin
            );
        }
    }
}

// Interpolate onto a common clock. Rounding the hop alone accumulates 136 ms/min at 44.1 kHz.
fn attacks(a: &Audio) -> Vec<f64> {
    let hop = (a.rate as f64 / FPS).round() as usize;
    let n = (a.rate as f64 * 0.04644).round() as usize;
    let mono = a.mono();
    let rms = (mono.iter().map(|x| x * x).sum::<f32>() / mono.len() as f32).sqrt().max(1e-6);
    let s = stft(&mono, a.rate, n, hop);
    // Compress magnitude before differencing so that quiet bins don't dominate the onset curve.
    let mut prev = vec![0.; (4000. * n as f64 / a.rate as f64) as usize];
    let mut flux: Vec<f32> =
        s.db.iter()
            .map(|frame| {
                frame
                    .iter()
                    .zip(&mut prev)
                    .map(|(db, last)| {
                        let value = (10f32.powf(db / 20.) * 16. / rms).ln_1p();
                        let delta = value - *last;
                        *last = value;
                        delta.max(0.)
                    })
                    .sum()
            })
            .collect();
    flux[0] = 0.;
    (0..(a.seconds() * FPS) as usize)
        .map(|i| {
            let p = (i as f64 / FPS - s.frame_time(0)) * a.rate as f64 / hop as f64;
            if p < 0. || p >= (flux.len() - 1) as f64 {
                return 0.;
            }
            let k = p as usize;
            flux[k] as f64 * (1. - p.fract()) + flux[k + 1] as f64 * p.fract()
        })
        .collect()
}

fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let (mut x, mut y, mut xx, mut yy, mut xy) = (0., 0., 0., 0., 0.);
    for (&u, &v) in a.iter().zip(b) {
        x += u;
        y += v;
        xx += u * u;
        yy += v * v;
        xy += u * v;
    }
    let n = a.len() as f64;
    let norm = ((xx - x * x / n) * (yy - y * y / n)).max(0.).sqrt();
    if norm < 1e-10 {
        0.
    } else {
        (xy - x * y / n) / norm
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2] + v[(v.len() - 1) / 2]) / 2.
}

fn estimate(a: &[f64], b: &[f64], limit: f64) -> Result<Alignment> {
    ensure!((0.005..=30.).contains(&limit), "--max-lag must be 0.005 to 30 seconds");
    let reach = (limit * FPS).round() as isize;
    let len = a.len().min(b.len());
    ensure!(len >= 200, "automatic alignment needs at least one second");
    let mut windows = vec![];
    // At most 60 approximately eight-second windows. Do not compare a short sliver at the edge.
    let width = len.min(1600);
    let count = (len / width).clamp(1, 60);
    for j in 0..count {
        let start = (len - width) * j / (count - 1).max(1);
        let mut scores = Vec::new();
        for lag in -reach..=reach {
            let lo = start.max((-lag).max(0) as usize);
            let hi = (start + width).min((b.len() as isize - lag).max(0) as usize);
            if hi < lo + width / 2 {
                continue;
            }
            let k = (lo as isize + lag) as usize;
            scores.push((lag, correlation(&a[lo..hi], &b[k..k + hi - lo])));
        }
        let &(lag, score) = scores.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        let other = scores.iter().filter(|(k, _)| (lag - k).abs() > 5).map(|s| s.1).fold(0., f64::max);
        windows.push(Match {
            time_s: (start + width / 2) as f64 / FPS,
            delay_ms: lag as f64 * 1000. / FPS,
            correlation: score,
            margin: score - other,
        });
    }
    let good: Vec<_> = windows.iter().filter(|m| m.correlation >= 0.18 && m.margin >= 0.02).collect();
    ensure!(
        good.len() >= count.div_ceil(3),
        "no distinct shared attacks; narrow --max-lag or use compare/review --offset-ms"
    );
    // Median pairwise slopes tolerate windows matched to the wrong beat.
    let mut slopes = vec![];
    for (i, p) in good.iter().enumerate() {
        for q in &good[..i] {
            slopes.push((p.delay_ms - q.delay_ms) / (p.time_s - q.time_s));
        }
    }
    let slope = if good.len() >= 3 { median(slopes) } else { 0. };
    let offset_ms = median(good.iter().map(|m| m.delay_ms - slope * m.time_s).collect());
    let consistent = good.iter().filter(|m| (m.delay_ms - offset_ms - slope * m.time_s).abs() <= 25.).count();
    ensure!(consistent * 3 >= good.len() * 2 && slope.abs() < 50., "inconsistent alignment; check tempo and --max-lag");
    Ok(Alignment { offset_ms, drift_ms_per_min: slope * 60., windows })
}

fn detect(args: &Align, a: &Audio, b: &Audio) -> Result<Alignment> {
    estimate(&attacks(a), &attacks(b), args.max_lag)
}

pub fn align(args: Align) -> Result<()> {
    let (a, b) = args.pair.load()?;
    let result = detect(&args, &a, &b)?;
    result.print();
    write_json(&args.pair.json, &result)
}

#[derive(Serialize)]
struct Harmony {
    chord: String,
    bass: Option<String>,
    strongest: Option<String>,
    low_peak: Option<String>,
    upper_peak: Option<String>,
    chroma: [f32; 12],
    change_s: Option<f64>,
}

struct Track {
    peaks: Vec<[f32; 128]>,
    high: Vec<[f32; 12]>,
    low: Vec<[f32; 12]>,
    first: f64,
    step: f64,
}

fn dominant(v: &[f32; 12]) -> Option<String> {
    let (k, p) = v.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
    (*p > 0.).then(|| fx::NOTE_NAMES[k].to_string())
}

fn distance(a: &[f32; 12], b: &[f32; 12]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() * 0.5
}

// Keep octave information that chroma discards. Interpolate Hann peaks in dB because
// a single low-frequency FFT bin can span more than one semitone.
fn note_peaks(frame: &[f32], bin_hz: f64) -> [f32; 128] {
    let mut peaks = [0.; 128];
    for k in 1..frame.len() - 1 {
        if k as f64 * bin_hz > 1300. {
            break;
        }
        let (l, m, r) = (frame[k - 1], frame[k], frame[k + 1]);
        if m > -90. && m > l && m >= r {
            let frac = 0.5 * (l - r) / ((l - m) + (r - m));
            let midi = fx::hz_to_midi(bin_hz * (k as f64 + frac as f64)).round() as usize;
            peaks[midi] += 10f32.powf(m / 10.);
        }
    }
    peaks
}

fn peak_name(frames: &[[f32; 128]], range: std::ops::Range<usize>) -> Option<String> {
    range
        .map(|i| (i, frames.iter().map(|f| f[i]).sum::<f32>()))
        .filter(|(_, v)| *v > 0.)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| fx::note_name(i as i32))
}

impl Track {
    fn new(a: &Audio) -> Self {
        let n = (a.rate as f64 * 0.16).round() as usize;
        let hop = (a.rate / 50) as usize;
        let s = stft(&a.mono(), a.rate, n, hop);
        Self {
            peaks: s.db.iter().map(|frame| note_peaks(frame, s.bin_hz(1))).collect(),
            first: s.frame_time(0),
            step: hop as f64 / a.rate as f64,
            high: fx::chroma(&s, 140., 2500.),
            low: fx::chroma(&s, 35., 140.),
        }
    }
    fn index(&self, t: f64) -> usize {
        (((t - self.first) / self.step).ceil() as usize).min(self.high.len())
    }
    fn beat(&self, t: f64, end: f64) -> Harmony {
        let range = self.index(t)..self.index(end);
        let chroma = fx::mean_chroma(&self.high[range.clone()]);
        let peaks = &self.peaks[range.clone()];
        let bass = fx::mean_chroma(&self.low[range]);
        // Strongest pitch-class redistribution within half a beat of the boundary.
        let radius = (end - t) * 0.5;
        let w = ((radius / self.step) as usize).clamp(2, 8);
        let mut best = 0.25;
        let mut change_s = None;
        for i in self.index(t - radius).max(w)..self.index(t + radius).min(self.high.len().saturating_sub(w) + 1) {
            let delta = distance(&fx::mean_chroma(&self.high[i - w..i]), &fx::mean_chroma(&self.high[i..i + w]));
            if delta > best {
                best = delta;
                change_s = Some(self.first + i as f64 * self.step);
            }
        }
        Harmony {
            chord: if dominant(&chroma).is_some() { fx::chord(&chroma, Some(&bass)).0 } else { "N".into() },
            bass: dominant(&bass),
            low_peak: peak_name(peaks, 24..57),
            upper_peak: peak_name(peaks, 57..85),
            strongest: dominant(&chroma),
            chroma,
            change_s,
        }
    }
}

#[derive(Serialize)]
struct Beat {
    a_s: f64,
    b_s: f64,
    a: Harmony,
    b: Harmony,
    chroma_distance: f32,
    change_delta_ms: Option<f64>,
}

#[derive(Serialize)]
struct Report {
    alignment: Alignment,
    beat_s: f64,
    beats: Vec<Beat>,
}

pub fn compare(args: Compare, out: Option<PathBuf>) -> Result<()> {
    let pair = &args.align.pair;
    ensure!(
        (20.0..=400.0).contains(&args.bpm) && args.downbeat >= 0.,
        "expected 20–400 BPM and a nonnegative downbeat"
    );
    let (a, b) = pair.load()?;
    let alignment = match args.offset_ms {
        Some(offset_ms) => Alignment { offset_ms, drift_ms_per_min: 0., windows: vec![] },
        None => detect(&args.align, &a, &b)?,
    };
    alignment.print();
    let beat_s = 60. / args.bpm;
    let (x, y) = (Track::new(&a), Track::new(&b));
    let mut beats = vec![];
    let mut t = args.downbeat;
    while t + beat_s <= a.seconds() && alignment.at(t + beat_s) <= b.seconds() {
        let u = alignment.at(t);
        if u >= 0. {
            let (left, right) = (x.beat(t, t + beat_s), y.beat(u, alignment.at(t + beat_s)));
            let change_delta_ms = left.change_s.zip(right.change_s).map(|(l, r)| (r - alignment.at(l)) * 1000.);
            let chroma_distance = distance(&left.chroma, &right.chroma);
            let delta = change_delta_ms.map_or_else(|| "—".into(), |d| format!("{d:+.0} ms"));
            let label = |h: &Harmony| {
                format!(
                    "{}/{} {}",
                    h.chord,
                    h.low_peak.as_deref().unwrap_or("-"),
                    h.upper_peak.as_deref().unwrap_or("-")
                )
            };
            println!(
                "{t:8.3}s   {:11} {:11}  distance {chroma_distance:.2}  change {delta}",
                label(&left),
                label(&right)
            );
            beats.push(Beat { a_s: t, b_s: u, a: left, b: right, chroma_distance, change_delta_ms });
        }
        t += beat_s;
    }
    ensure!(!beats.is_empty(), "no complete overlapping beats");
    let report = Report { alignment, beat_s, beats };
    write_json(&pair.json, &report)?;
    if let Some(dir) = out {
        review(&dir, &a, &b, &report)?;
    }
    Ok(())
}

fn review(dir: &Path, a: &Audio, b: &Audio, report: &Report) -> Result<()> {
    fs::create_dir(dir).with_context(|| format!("create a new review directory {}", dir.display()))?;
    for (name, clip) in [("a.wav", a), ("b.wav", b)] {
        let spec = hound::WavSpec {
            channels: clip.ch.len() as u16,
            sample_rate: clip.rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(dir.join(name), spec)?;
        for i in 0..clip.len() {
            for c in &clip.ch {
                writer.write_sample((c[i] * 32768.).round() as i16)?;
            }
        }
        writer.finalize()?;
    }
    // Report strings are internal pitch and chord names only. Never interpolate input paths into HTML.
    let html = include_str!("review.html").replace("REPORT_JSON", &serde_json::to_string(report)?);
    fs::write(dir.join("index.html"), html)?;
    println!("Open {}", dir.join("index.html").display());
    Ok(())
}

pub fn timbre(args: Timbre) -> Result<()> {
    let (a, b) = args.pair.load()?;
    let tone = |clip: &Audio, hz: f64| -> Result<_> {
        let mono = clip.mono();
        let bin = clip.rate as f64 / clip.len().next_power_of_two().clamp(4096, 1 << 20) as f64;
        ensure!(hz >= 2. * bin && hz < clip.rate as f64 / 2. - 4. * bin, "fundamental outside the measurable range");
        ensure!(mono.iter().any(|v| v.abs() > 1e-7), "silent tone");
        Ok((pitch::partials(&mono, clip.rate, hz, 16), pitch::envelope(&mono, clip.rate, None)))
    };
    let (pa, ea) = tone(&a, args.hz)?;
    let (pb, eb) = tone(&b, args.hz_b.unwrap_or(args.hz))?;
    let deltas: Vec<_> = pa.partials.iter().zip(&pb.partials).map(|(x, y)| y.level_db - x.level_db).collect();
    println!("Attack A {:.1} ms, B {:.1} ms", ea.attack_ms, eb.attack_ms);
    for (i, d) in deltas.iter().enumerate() {
        println!("H{:02} B - A {d:+.2} dB", i + 1);
    }
    write_json(
        &args.pair.json,
        &serde_json::json!({
            "a":{"partials":pa,"envelope":ea},"b":{"partials":pb,"envelope":eb},
            "relative_partial_delta_db":deltas,"attack_delta_ms":eb.attack_ms-ea.attack_ms
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delay_and_drift_with_a_missing_window() {
        let mut a = vec![0.; 9600];
        let mut b = a.clone();
        let mut t = 31;
        while t < 9500 {
            a[t] = 1.;
            if !(3200..4800).contains(&t) {
                b[t + 18 + (t as f64 * 0.001).round() as usize] = 1.;
            }
            t += 37 + (t * 11 % 83);
        }
        let fit = estimate(&a, &b, 0.3).unwrap();
        assert!((fit.offset_ms - 90.).abs() < 5., "{fit:?}");
        assert!((fit.drift_ms_per_min - 60.).abs() < 10., "{fit:?}");
    }
    #[test]
    fn sample_rate_and_gain_do_not_shift_the_clock() {
        fn clicks(rate: u32, delay: f64, volume: f32) -> Audio {
            let mut x = vec![0.; rate as usize * 4];
            for time in [0.2, 0.51, 1.08, 1.36, 2.4, 2.74, 3.55] {
                x[((time + delay) * rate as f64) as usize] = volume;
            }
            Audio { rate, ch: vec![x] }
        }
        let a = attacks(&clicks(44100, 0.12, 0.1));
        let b = attacks(&clicks(48000, 0., 0.9));
        let fit = estimate(&a, &b, 0.5).unwrap();
        assert!((fit.offset_ms + 120.).abs() <= 5., "{fit:?}");
    }
    #[test]
    fn silence_and_periodic_clicks_are_ambiguous() {
        let mut x = vec![0.; 2000];
        assert!(estimate(&x, &x, 1.).is_err());
        for v in x.iter_mut().step_by(100) {
            *v = 1.;
        }
        assert!(estimate(&x, &x, 1.).is_err());
    }
    #[test]
    fn separate_bass_and_chord_on_shared_grid() {
        let rate = 24000;
        let x = (0..rate)
            .map(|i| {
                [110., 261.63, 329.63, 392.]
                    .iter()
                    .map(|hz| (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin() * 0.2)
                    .sum()
            })
            .collect();
        let track = Track::new(&Audio { rate, ch: vec![x] });
        let h = track.beat(0.0, 0.5);
        assert_eq!(h.bass.as_deref(), Some("A"));
        assert_eq!(h.low_peak.as_deref(), Some("A2"));
        assert!(h.chroma[0] > 0.15 && h.chroma[4] > 0.15 && h.chroma[7] > 0.15);
        assert_eq!(distance(&h.chroma, &h.chroma), 0.);
    }
}
