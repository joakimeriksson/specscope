//! Small robust statistics shared by the diagnostics.

pub fn sorted(v: &[f64]) -> Vec<f64> {
    let mut v: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    v.sort_by(f64::total_cmp);
    v
}

/// the p-quantile (0..1), linear between samples; 0 for nothing
pub fn quantile(v: &[f64], p: f64) -> f64 {
    let v = sorted(v);
    if v.is_empty() {
        return 0.0;
    }
    let at = (v.len() - 1) as f64 * p.clamp(0.0, 1.0);
    let i = at as usize;
    let j = (i + 1).min(v.len() - 1);
    v[i] + (v[j] - v[i]) * (at - i as f64)
}

pub fn median(v: &[f64]) -> f64 {
    quantile(v, 0.5)
}

pub fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

/// the median absolute deviation, scaled to a normal distribution's sigma
pub fn mad(v: &[f64]) -> f64 {
    let m = median(v);
    1.4826 * median(&v.iter().map(|x| (x - m).abs()).collect::<Vec<_>>())
}

/// a line through (x, y) by the median of the pairwise slopes (Theil-Sen): (slope, value at x = 0)
pub fn robust_line(p: &[(f64, f64)]) -> (f64, f64) {
    // at most ~400 points make the pairs: a long recording does not need them all
    let p: Vec<(f64, f64)> = p.iter().step_by(p.len() / 400 + 1).copied().collect();
    let mut s = vec![];
    for (i, a) in p.iter().enumerate() {
        for b in &p[i + 1..] {
            if (b.0 - a.0).abs() > 1e-9 {
                s.push((b.1 - a.1) / (b.0 - a.0));
            }
        }
    }
    let k = median(&s);
    (k, median(&p.iter().map(|q| q.1 - k * q.0).collect::<Vec<_>>()))
}

/// least squares of y on x: (slope, r squared)
pub fn fit(p: &[(f64, f64)]) -> (f64, f64) {
    let n = p.len().max(1) as f64;
    let (mx, my) = (p.iter().map(|q| q.0).sum::<f64>() / n, p.iter().map(|q| q.1).sum::<f64>() / n);
    let (mut xy, mut xx, mut yy) = (0.0, 0.0, 0.0);
    for q in p {
        xy += (q.0 - mx) * (q.1 - my);
        xx += (q.0 - mx).powi(2);
        yy += (q.1 - my).powi(2);
    }
    if xx <= 0.0 || yy <= 0.0 {
        return (0.0, 0.0);
    }
    (xy / xx, xy * xy / (xx * yy))
}

/// the strongest periodic movement in lo..hi Hz of an evenly sampled curve, its trend removed:
/// (rate Hz, peak amplitude, the share of the curve's variance it explains)
pub fn periodic(v: &[f64], dt: f64, lo: f64, hi: f64) -> Option<(f64, f64, f64)> {
    let dur = v.len() as f64 * dt;
    let lo = lo.max(2.0 / dur.max(1e-9)); // at least two cycles seen
    let hi = hi.min(0.45 / dt);
    if v.len() < 16 || lo >= hi {
        return None;
    }
    let pts: Vec<(f64, f64)> = v.iter().enumerate().map(|(i, &y)| (i as f64 * dt, y)).collect();
    let (k, _) = fit(&pts);
    let (mx, my) = (dur * 0.5 - dt * 0.5, mean(v));
    let y: Vec<f64> = pts.iter().map(|q| q.1 - my - k * (q.0 - mx)).collect();
    let var = mean(&y.iter().map(|a| a * a).collect::<Vec<_>>());
    if var < 1e-12 {
        return None;
    }
    let step = (0.1 / dur).max((hi - lo) / 4000.0);
    let mut best = (0.0, 0.0);
    let mut f = lo;
    while f <= hi {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &a) in y.iter().enumerate() {
            let ph = std::f64::consts::TAU * f * i as f64 * dt;
            re += a * ph.cos();
            im += a * ph.sin();
        }
        let amp = 2.0 * (re * re + im * im).sqrt() / y.len() as f64;
        if amp > best.1 {
            best = (f, amp);
        }
        f += step;
    }
    Some((best.0, best.1, (best.1 * best.1 / 2.0 / var).min(1.0)))
}
