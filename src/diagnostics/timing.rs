//! Onsets and how sharp they are, their distance from a beat grid, and their distance from a reference.

use super::report::{Confidence, GridTiming, Onset, Origin, ReferenceTiming, TempoSource};
use super::stats::{mad, mean, median, quantile, robust_line};
use crate::features;
use crate::stft::stft;

/// two onsets are at least this far apart, seconds
const MIN_GAP: f64 = 0.03;

/// Spectral flux over a threshold that follows its surroundings, then each onset placed on the waveform itself: the
/// flux alone is only good to half a window, and early in front of silence.
pub fn onsets(x: &[f32], rate: u32) -> Vec<Onset> {
    let fs = rate as f64;
    let nfft = 1usize << (fs * 0.0107).log2().round().max(6.0) as u32;
    let hop = nfft / 4;
    // silence before it, so that a sound the file starts with is an onset too
    let pad = nfft * 2;
    let mut padded = vec![0f32; pad];
    padded.extend_from_slice(x);
    padded.resize(padded.len() + nfft, 0.0);
    let s = stft(&padded, rate, nfft, hop);
    let flux: Vec<f64> = features::flux(&s, 60.0, (fs * 0.45).min(12000.0)).iter().map(|&v| v as f64).collect();
    let (wide, near) = ((0.15 * fs / hop as f64) as usize, ((MIN_GAP * fs / hop as f64) as usize).max(1));
    let mut peaks: Vec<(f64, f64)> = vec![];
    for i in 1..flux.len() {
        let w = &flux[i.saturating_sub(near)..(i + near + 1).min(flux.len())];
        // (a steady noise's flux is steady too: the median takes it up. 1 dB a bin is the least that counts)
        if flux[i] < 1.0 || w.iter().any(|&v| v > flux[i]) {
            continue;
        }
        let w = &flux[i.saturating_sub(wide)..(i + wide + 1).min(flux.len())];
        let over = flux[i] - (median(w) + 4.0 * mad(w) + 1.0);
        let t = s.frame_time(i) - pad as f64 / fs;
        if over > 0.0 && peaks.last().is_none_or(|p| t - p.0 >= MIN_GAP) {
            peaks.push((t, flux[i]));
        }
    }
    place(x, fs, &peaks, (nfft / 2 + hop) as f64 / fs)
}

/// the onsets' times and rise on the waveform; `slack`: how far off the flux may be, seconds
fn place(x: &[f32], fs: f64, peaks: &[(f64, f64)], slack: f64) -> Vec<Onset> {
    if x.is_empty() {
        return vec![];
    }
    // differences rather than samples: a held bass hides less of what starts over it
    let d: Vec<f64> = (0..x.len()).map(|i| (x[i] - if i > 0 { x[i - 1] } else { 0.0 }).abs() as f64).collect();
    let mut sum = vec![0f64; x.len() + 1];
    for (i, v) in d.iter().enumerate() {
        sum[i + 1] = sum[i] + v * v;
    }
    let half = (fs * 0.0015) as usize;
    let over = |a: usize, b: usize| {
        let (a, b) = (a.min(d.len()), b.min(d.len()));
        ((sum[b.max(a)] - sum[a]).max(0.0) / b.saturating_sub(a).max(1) as f64).sqrt()
    };
    let rms = |i: usize| over(i.saturating_sub(half), i + half + 1);
    let step = (fs * 0.00025).max(1.0) as usize;
    let at = |t: f64| ((t * fs).max(0.0) as usize).min(d.len() - 1);
    let loudest = (0..d.len()).step_by(step).map(rms).fold(0.0, f64::max);
    let mut out: Vec<Onset> = vec![];
    for (k, &(t, strength)) in peaks.iter().enumerate() {
        let next = peaks.get(k + 1).map_or(f64::MAX, |p| p.0 - slack);
        let (a, b) = (at(t - slack), at((t + 0.15).min(next)));
        if b <= a {
            continue;
        }
        let curve: Vec<f64> = (a..b).step_by(step).map(rms).collect();
        let top = curve.iter().copied().fold(0.0, f64::max);
        if top < loudest * 0.003 {
            continue; // 50 dB under the loudest: a tail's last noise, not an attack
        }
        // a tail's own unrest and a note cut off move the spectrum too, but bring no energy: 1 dB over 10 ms is asked for
        let ten = (fs * 0.01) as usize;
        let was = over(a.saturating_sub(ten), a);
        let last = b.min(a + 5 * ten).min(d.len().saturating_sub(ten)).max(a + 1); // (whole windows only)
        let most = (a..last).step_by(step).map(|i| over(i, i + ten)).fold(0.0, f64::max);
        if most < was * 1.12 {
            continue;
        }
        let before = &d[a.saturating_sub(ten)..a];
        let floor = before.iter().copied().fold(0.0, f64::max);
        let base = if a > 0 { rms(a) } else { 0.0 };
        // clear of what sounded before it: its time and rise can be read from the waveform
        let clear = top > base * 1.5;
        let peak = d[a..b].iter().copied().fold(0.0, f64::max);
        let start = (a..b).find(|&i| d[i] > (floor * 1.2).max(peak * 0.1)).filter(|_| clear);
        let rise = clear.then(|| {
            let cross = |p: f64| curve.iter().position(|&v| v >= base + p * (top - base)).unwrap_or(0);
            (cross(0.9).saturating_sub(cross(0.1)) * step) as f64 / fs * 1000.0
        });
        let time_s = start.map_or(t.max(0.0), |i| i as f64 / fs);
        if out.last().is_some_and(|o| time_s - o.time_s < MIN_GAP * 0.5) {
            continue;
        }
        let peak_x = x[a..b].iter().fold(0f32, |m, v| m.max(v.abs())) as f64;
        out.push(Onset {
            time_s,
            strength,
            rise_ms: rise,
            peak_dbfs: 20.0 * (peak_x + 1e-9).log10(),
            on_waveform: start.is_some(),
        });
    }
    out
}

/// v folded to -m/2..m/2
fn wrap(v: f64, m: f64) -> f64 {
    v - (v / m).round() * m
}

pub struct GridArgs {
    pub bpm: f64,
    pub source: TempoSource,
    /// the tempo estimate's own confidence, 1 when it was given
    pub trust: f64,
    /// grid lines a beat
    pub division: u32,
    /// a beat's time, if known
    pub origin: Option<f64>,
}

pub fn grid(on: &[Onset], g: &GridArgs) -> Option<GridTiming> {
    if on.len() < 4 || g.bpm <= 0.0 || g.division == 0 {
        return None;
    }
    let beat = 60.0 / g.bpm;
    let unit = beat / g.division as f64;
    let w: Vec<f64> = on.iter().map(|o| o.strength.sqrt()).collect();
    // where the beats are: the phase that the first bars' onsets gather on, the beats themselves counting extra
    let origin = g.origin.unwrap_or_else(|| {
        let first = on[0].time_s;
        let early: Vec<(f64, f64)> =
            on.iter().zip(&w).filter(|(o, _)| o.time_s < first + 16.0 * beat).map(|(o, &w)| (o.time_s, w)).collect();
        let score = |p: f64| -> f64 {
            let near = |v: f64| (-(v / 0.008).powi(2)).exp();
            early.iter().map(|&(t, w)| w * (near(wrap(t - p, unit)) + 0.5 * near(wrap(t - p, beat)))).sum()
        };
        let n = (beat / 0.001).ceil() as usize;
        let k = (0..n).max_by(|&a, &b| score(a as f64 * 0.001).total_cmp(&score(b as f64 * 0.001))).unwrap_or(0);
        let p = k as f64 * 0.001;
        p + median(&early.iter().map(|q| wrap(q.0 - p, unit)).filter(|v| v.abs() < 0.02).collect::<Vec<_>>())
    });
    // follow the onsets from line to line, so that a slow drift is seen whole and not folded back
    let mut off = 0.0;
    let mut dev: Vec<(f64, f64)> = vec![];
    for o in on {
        let t = o.time_s - origin;
        let e = wrap(t - off, unit);
        dev.push((o.time_s, off + e));
        if e.abs() < unit * 0.3 {
            off += 0.2 * e;
        }
    }
    let (slope, at0) = robust_line(&dev);
    let rest: Vec<f64> = dev.iter().map(|p| (p.1 - at0 - slope * p.0) * 1000.0).collect();
    let abs: Vec<f64> = rest.iter().map(|v| v.abs()).collect();
    let all: Vec<f64> = dev.iter().map(|p| p.1 * 1000.0).collect();
    // how gathered the onsets are on the lines (1: all on them, 0: anywhere)
    let (c, s) = rest.iter().fold((0.0, 0.0), |(c, s), &v| {
        let a = std::f64::consts::TAU * v / (unit * 1000.0);
        (c + a.cos(), s + a.sin())
    });
    let gathered = (c * c + s * s).sqrt() / rest.len() as f64;
    let span = on[on.len() - 1].time_s - on[0].time_s;
    let on_beat = |want: bool| -> Vec<f64> {
        let near = |p: &(f64, f64)| wrap(p.0 - origin - p.1, beat).abs() < unit * 0.5;
        dev.iter().zip(&rest).filter(|(p, _)| near(p) == want).map(|(_, &v)| v).collect()
    };
    let (on_b, off_b) = (on_beat(true), on_beat(false));
    let mut caveats = vec![];
    if g.origin.is_none() {
        caveats.push(
            "the grid was fitted to the onsets themselves, so a constant offset is not visible in it: give the first beat's time for an absolute early/late reading".into(),
        );
    }
    if matches!(g.source, TempoSource::Estimated) {
        caveats.push("the tempo is an estimate and may be half or double the real one".into());
    }
    if gathered < 0.6 {
        caveats.push("the onsets do not gather on this grid: swing, triplets, a wrong tempo or free time".into());
    }
    if span < 8.0 {
        caveats.push("under 8 seconds of onsets: the drift is weakly supported".into());
    }
    Some(GridTiming {
        bpm: g.bpm,
        tempo_source: g.source,
        effective_bpm: g.bpm / (1.0 + slope),
        division: g.division,
        origin_s: origin,
        origin: if g.origin.is_some() { Origin::Given } else { Origin::Fitted },
        onsets_used: on.len(),
        gathered,
        bias_ms: median(&all),
        early_share: rest.iter().filter(|&&v| v < -3.0).count() as f64 / rest.len() as f64,
        late_share: rest.iter().filter(|&&v| v > 3.0).count() as f64 / rest.len() as f64,
        mean_abs_ms: mean(&abs),
        p95_abs_ms: quantile(&abs, 0.95),
        max_abs_ms: abs.iter().copied().fold(0.0, f64::max),
        off_beat_minus_on_beat_ms: (on_b.len() >= 3 && off_b.len() >= 3).then(|| median(&off_b) - median(&on_b)),
        drift_ms_per_min: slope * 60_000.0,
        confidence: Confidence::new(
            g.trust.clamp(0.2, 1.0) * gathered * (on.len() as f64 / 16.0).min(1.0) * (span / 8.0).clamp(0.3, 1.0),
            caveats,
        ),
    })
}

/// B's onsets against the times they should have: latency, jitter and drift
pub fn against(on: &[Onset], reference: &[f64], max_lag: f64) -> Option<ReferenceTiming> {
    let mut r: Vec<f64> = reference.to_vec();
    r.sort_by(f64::total_cmp);
    r.dedup_by(|b, a| *b - *a < MIN_GAP * 0.5); // a chord is one attack
    if r.is_empty() || on.is_empty() {
        return None;
    }
    let t: Vec<f64> = on.iter().map(|o| o.time_s).collect();
    // every onset votes for the lags that would explain it
    let bin = 0.002;
    let n = (2.0 * max_lag / bin).ceil() as usize + 1;
    let mut votes = vec![0f64; n];
    for &a in &r {
        for &b in &t[t.partition_point(|&b| b < a - max_lag)..] {
            if b > a + max_lag {
                break;
            }
            let c = (b - a + max_lag) / bin;
            for (i, v) in
                votes.iter_mut().enumerate().take((c as usize + 6).min(n)).skip((c as usize).saturating_sub(5))
            {
                *v += (-((i as f64 - c) / 2.5).powi(2)).exp();
            }
        }
    }
    let lag = |i: usize| i as f64 * bin - max_lag;
    // (an even pulse fits one pulse later nearly as well: of near equals, the smaller lag)
    let fair = |i: usize| votes[i] * (1.0 - 0.1 * lag(i).abs() / max_lag);
    let best = (0..n).max_by(|&a, &b| fair(a).total_cmp(&fair(b)))?;
    if votes[best] <= 0.0 {
        return None;
    }
    let apart = (0.02 / bin) as usize;
    let other = (0..n).filter(|i| i.abs_diff(best) > apart).map(|i| votes[i]).fold(0.0, f64::max) / votes[best];
    let gap = quantile(&r.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>(), 0.1);
    let reach = if r.len() > 1 { (gap * 0.45).clamp(0.01, 0.06) } else { 0.06 };
    // pair them, fit the trend, pair again along it
    let (mut k, mut c) = (0.0, lag(best));
    let mut pairs: Vec<(f64, f64)> = vec![];
    for _ in 0..3 {
        pairs.clear();
        let mut from = 0;
        for &a in &r {
            let want = a + c + k * a;
            let near = (from..t.len()).min_by(|&i, &j| (t[i] - want).abs().total_cmp(&(t[j] - want).abs()));
            if let Some(i) = near.filter(|&i| (t[i] - want).abs() <= reach) {
                pairs.push((a, t[i] - a));
                from = i + 1;
            }
        }
        if pairs.len() < 2 {
            break;
        }
        let span = pairs[pairs.len() - 1].0 - pairs[0].0;
        (k, c) = if pairs.len() >= 8 && span >= 4.0 {
            robust_line(&pairs)
        } else {
            (0.0, median(&pairs.iter().map(|p| p.1).collect::<Vec<_>>()))
        };
    }
    if pairs.is_empty() {
        return None;
    }
    let off: Vec<f64> = pairs.iter().map(|p| p.1 * 1000.0).collect();
    let rest: Vec<f64> = pairs.iter().map(|p| (p.1 - c - k * p.0) * 1000.0).collect();
    let abs: Vec<f64> = rest.iter().map(|v| v.abs()).collect();
    let m = mean(&rest);
    let matched = pairs.len() as f64 / r.len() as f64;
    let mut caveats = vec![
        "latency is from the reference's time 0 to the file's: any silence trimmed or added when recording is in it"
            .to_string(),
    ];
    if other > 0.8 {
        caveats.push("another lag fits almost as well (an even pulse): the latency may be off by a whole interval; use an uneven pattern or a smaller maximum lag".into());
    }
    if matched < 0.7 {
        caveats.push(
            "many reference events have no onset near them: quiet or slow attacks, or not the same performance".into(),
        );
    }
    if pairs.len() < 8 {
        caveats.push("fewer than 8 matched events: no drift fitted, jitter is rough".into());
    }
    Some(ReferenceTiming {
        reference_events: r.len(),
        matched: pairs.len(),
        missed: r.len() - pairs.len(),
        extra: t.len().saturating_sub(pairs.len()),
        latency_ms: median(&off),
        min_latency_ms: off.iter().copied().fold(f64::MAX, f64::min),
        max_latency_ms: off.iter().copied().fold(f64::MIN, f64::max),
        jitter_sd_ms: mean(&rest.iter().map(|v| (v - m).powi(2)).collect::<Vec<_>>()).sqrt(),
        jitter_p95_ms: quantile(&abs, 0.95),
        drift_ms_per_min: k * 60_000.0,
        drift_ppm: k * 1e6,
        next_best_lag: other.min(1.0),
        confidence: Confidence::new(
            matched * (pairs.len() as f64 / 8.0).min(1.0) * if other > 0.8 { 0.6 } else { 1.0 },
            caveats,
        ),
    })
}
