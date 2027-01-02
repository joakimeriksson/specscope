//! Timing is on A's clock. Drum decay is in real milliseconds on each clock.
use crate::{
    diagnostics::stats::median,
    open,
    song::drums::{self, Drum},
    stft::stft,
    write_json, Audio, RawFmt,
};
use anyhow::{ensure, Result};
use clap::Args;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Args)]
pub struct Pocket {
    /// Reference drum stem
    a: String,
    /// Rendered drum stem
    b: String,
    /// A's tempo
    #[arg(long)]
    bpm: f64,
    /// B's tempo, when it is another
    #[arg(long)]
    bpm_b: Option<f64>,
    /// A's first downbeat, seconds into the clip
    #[arg(long, default_value_t = 0.)]
    downbeat: f64,
    /// B's first downbeat, seconds into the clip
    #[arg(long, default_value_t = 0.)]
    downbeat_b: f64,
    /// Match within this many milliseconds on A's clock
    #[arg(long, default_value_t = 45.)]
    window_ms: f64,
    /// The number of the bar the clips start with
    #[arg(long, default_value_t = 1)]
    first_bar: usize,
    /// Every strike as JSON
    #[arg(long)]
    json: Option<PathBuf>,
    #[command(flatten)]
    raw: RawFmt,
}

#[derive(Serialize, Clone, Copy, Debug)]
struct Strike {
    ms: f64,
    hold_ms: Option<f64>,
    fall_ms: Option<f64>,
}

fn shape(db: &[f32], dt: f64) -> (Option<f64>, Option<f64>) {
    let Some((peak, &top)) = db.iter().take((40. / dt).ceil() as usize).enumerate().max_by(|a, b| a.1.total_cmp(b.1))
    else {
        return (None, None);
    };
    // Require a sustained crossing so a single trough cannot end the hit.
    let drop =
        |depth| db[peak..].windows(3).position(|w| w.iter().all(|v| *v < top - depth)).map(|k| (k + peak) as f64 * dt);
    let hold = drop(6f32);
    (hold, hold.zip(drop(18f32)).map(|(a, b)| b - a))
}
fn extract(a: &Audio, t0: f64, scale: f64, limit: f64) -> Vec<Vec<Strike>> {
    let x = a.mono();
    let hits = drums::hits(&x, a.rate);
    let mut pad = vec![0.; 512];
    pad.extend(x);
    let s = stft(&pad, a.rate, 1024, 128);
    let dt = 128000. / a.rate as f64;
    let mut out = vec![];
    for d in Drum::ALL {
        let (lo, hi) = match d {
            Drum::Kick => (35., 155.),
            Drum::Snare => (800., 4500.),
            _ => (7500., 15000.),
        };
        let db = s.band_db(lo, hi);
        let mut lane = vec![];
        for (i, h) in hits.iter().enumerate().filter(|(_, h)| h.drum == d) {
            let ms = (h.start - t0) * 1000. * scale;
            if ms < -15. || ms >= limit {
                continue;
            }
            // Cap at the next strike in the same frequency region.
            let region = |v: Drum| match v {
                Drum::Kick => 0,
                Drum::Snare => 1,
                _ => 2,
            };
            let end = hits[i + 1..]
                .iter()
                .take_while(|q| q.start < h.start + 0.5)
                .find(|q| region(q.drum) == region(d))
                .map_or(h.start + 0.5, |q| q.start);
            let idx = |t: f64| ((t * 1000. / dt).round() as usize).min(db.len());
            let (hold_ms, fall_ms) = shape(&db[idx(h.start)..idx(end)], dt);
            lane.push(Strike { ms, hold_ms, fall_ms });
        }
        out.push(lane)
    }
    out
}

#[derive(Serialize)]
struct Pair {
    bar: usize,
    step: usize,
    late_ms: f64,
    a: Strike,
    b: Strike,
}
#[derive(Serialize)]
struct Lane {
    drum: Drum,
    matched: usize,
    median_late_ms: Option<f64>,
    median_abs_ms: Option<f64>,
    hold_pairs: usize,
    hold_delta_ms: Option<f64>,
    fall_pairs: usize,
    fall_delta_ms: Option<f64>,
    missing_ms: Vec<f64>,
    extra_ms: Vec<f64>,
    pairs: Vec<Pair>,
}
fn compare(drum: Drum, a: &[Strike], b: &[Strike], window: f64, step: f64, first: usize) -> Lane {
    let mut candidates = vec![];
    for (i, p) in a.iter().enumerate() {
        let start = b.partition_point(|q| q.ms < p.ms - window);
        for (j, q) in b.iter().enumerate().skip(start).take_while(|(_, q)| q.ms <= p.ms + window) {
            candidates.push(((p.ms - q.ms).abs(), i, j));
        }
    }
    candidates.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut ua = vec![false; a.len()];
    let mut ub = vec![false; b.len()];
    let mut pairs = vec![];
    for (_, i, j) in candidates {
        if ua[i] || ub[j] {
            continue;
        }
        ua[i] = true;
        ub[j] = true;
        let k = (a[i].ms / step).round() as usize;
        pairs.push(Pair { bar: first + k / 16, step: 1 + k % 16, late_ms: b[j].ms - a[i].ms, a: a[i], b: b[j] });
    }
    let missing = |v: &[Strike], used: &[bool]| v.iter().zip(used).filter_map(|(h, u)| (!u).then_some(h.ms)).collect();
    let mid = |v: &[f64]| (!v.is_empty()).then(|| median(v));
    let diffs = |f: fn(Strike) -> Option<f64>| pairs.iter().filter_map(|p| Some(f(p.b)? - f(p.a)?)).collect::<Vec<_>>();
    let hold = diffs(|s| s.hold_ms);
    let fall = diffs(|s| s.fall_ms);
    pairs.reverse();
    Lane {
        drum,
        matched: pairs.len(),
        median_late_ms: mid(&pairs.iter().map(|p| p.late_ms).collect::<Vec<_>>()),
        median_abs_ms: mid(&pairs.iter().map(|p| p.late_ms.abs()).collect::<Vec<_>>()),
        hold_pairs: hold.len(),
        hold_delta_ms: mid(&hold),
        fall_pairs: fall.len(),
        fall_delta_ms: mid(&fall),
        missing_ms: missing(a, &ua),
        extra_ms: missing(b, &ub),
        pairs,
    }
}

pub fn run(o: Pocket) -> Result<()> {
    let bpm_b = o.bpm_b.unwrap_or(o.bpm);
    ensure!([o.bpm, bpm_b].iter().all(|x| (20.0..=400.0).contains(x)), "invalid tempo");
    ensure!((1.0..=150.0).contains(&o.window_ms) && (1..=1_000_000).contains(&o.first_bar), "invalid window or bar");
    ensure!(o.raw.raw_channels > 0 && o.raw.raw_rate > 0, "invalid raw format");
    let (a, _, _) = open(&o.a, &o.raw)?;
    let (b, _, _) = open(&o.b, &o.raw)?;
    ensure!(a.rate.min(b.rate) >= 32000, "drum comparison needs at least 32 kHz audio");
    ensure!(
        (0.0..a.seconds()).contains(&o.downbeat) && (0.0..b.seconds()).contains(&o.downbeat_b),
        "downbeats must lie in the clips"
    );
    let scale = bpm_b / o.bpm;
    let limit = 1000. * (a.seconds() - o.downbeat).min((b.seconds() - o.downbeat_b) * scale);
    let aa = extract(&a, o.downbeat, 1., limit);
    let bb = extract(&b, o.downbeat_b, scale, limit);
    let mut lanes = vec![];
    println!("B minus A in ms    paired  missing extra   late   |error|   hold    fall");
    let fmt = |x: Option<f64>| x.map_or("--".into(), |v| format!("{v:+.1}"));
    for (i, d) in Drum::ALL.into_iter().enumerate() {
        let l = compare(d, &aa[i], &bb[i], o.window_ms, 15000. / o.bpm, o.first_bar);
        println!(
            "{:<17} {:>5} {:>7} {:>5} {:>7} {:>8} {:>7} {:>7}",
            d.name(),
            l.matched,
            l.missing_ms.len(),
            l.extra_ms.len(),
            fmt(l.median_late_ms),
            fmt(l.median_abs_ms),
            fmt(l.hold_delta_ms),
            fmt(l.fall_delta_ms)
        );
        lanes.push(l);
    }
    write_json(&o.json, &lanes)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hit(ms: f64) -> Strike {
        Strike { ms, hold_ms: None, fall_ms: None }
    }
    #[test]
    fn unique_and_signed() {
        let a = [hit(0.), hit(125.), hit(155.), hit(2000.)];
        let b = [hit(10.), hit(151.), hit(1990.), hit(2400.)];
        let lane = compare(Drum::Kick, &a, &b, 45., 125., 9);
        assert_eq!(lane.matched, 3);
        assert_eq!(lane.missing_ms, [125.]);
        assert_eq!(lane.extra_ms, [2400.]);
        assert_eq!(lane.median_late_ms, Some(-4.));
        assert_eq!(lane.median_abs_ms, Some(10.));
        assert_eq!(lane.hold_delta_ms, None);
        assert!(lane.pairs.iter().any(|p| p.bar == 10 && p.step == 1));
    }
    #[test]
    fn gate_and_truncation() {
        let mut db = vec![-3.; 60];
        db[20] = -30.;
        db.extend([-12.; 12]);
        db.extend([-25.; 30]);
        assert_eq!(shape(&db, 1.), (Some(60.), Some(12.)));
        assert_eq!(shape(&db[..67], 1.), (Some(60.), None));
        assert_eq!(shape(&db[..40], 1.), (None, None));
    }
    #[test]
    fn silent_audio_has_no_hits() {
        let a = Audio { rate: 44100, ch: vec![vec![0.; 44100]] };
        assert!(extract(&a, 0., 1., 1000.).iter().all(Vec::is_empty));
    }
}
