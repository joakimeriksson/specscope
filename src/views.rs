//! The pictures: spectrogram panels with axes, A/B comparisons with a difference, a track's section map, and
//! notes or a pitch curve drawn over a spectrogram.

use crate::audio::Audio;
use crate::features as fx;
use crate::notes::Note;
use crate::render::{diverge, heat, series, Canvas};
use crate::stft::{stft, Spectrogram};
use serde::Serialize;

pub const LEFT: usize = 44; // the frequency labels' margin
pub const BOTTOM: usize = 14; // the time labels' strip

#[derive(Clone)]
pub struct Opts {
    pub width: usize,
    pub height: usize,
    pub fmin: f64,
    pub fmax: f64,
    /// dB shown below the top
    pub range: f32,
    pub nfft: usize,
    /// None: each panel's own loudest point is its top; Some(d): an absolute top (dBFS)
    pub top: Option<f32>,
    pub bpm: Option<f64>,
    /// the first downbeat, seconds (bar lines from it)
    pub downbeat: f64,
    pub beats_per_bar: u32,
}

pub fn spec_of(a: &Audio, o: &Opts) -> (Spectrogram, f64) {
    let x = a.mono();
    // a hop that gives about two frames a pixel column, so long files stay fast and short ones sharp
    let hop = ((x.len() / (o.width * 2)).max(32)).min(o.nfft / 2);
    (stft(&x, a.rate, o.nfft, hop), a.seconds())
}

/// rows x columns of dB on the panel's grid (log frequency, top row the highest)
pub fn grid(s: &Spectrogram, o: &Opts, cols: usize) -> Vec<Vec<f32>> {
    let rows = s.log_rows(o.fmin, o.fmax, o.height);
    let n = rows.len().max(1);
    (0..o.height)
        .map(|r| {
            (0..cols)
                .map(|c| {
                    // the column's frames: their max (a transient stays visible however long the file)
                    let a = c * n / cols;
                    let b = ((c + 1) * n / cols).max(a + 1).min(n);
                    rows[a..b].iter().map(|f| f[r]).fold(f32::MIN, f32::max)
                })
                .collect()
        })
        .collect()
}

fn freq_axis(cv: &mut Canvas, y0: usize, o: &Opts) {
    for &(hz, lab) in &[
        (50.0, "50"),
        (100.0, "100"),
        (200.0, "200"),
        (500.0, "500"),
        (1000.0, "1K"),
        (2000.0, "2K"),
        (5000.0, "5K"),
        (10000.0, "10K"),
        (16000.0, "16K"),
    ] {
        if hz < o.fmin || hz > o.fmax {
            continue;
        }
        let y = y0 + ((1.0 - (hz / o.fmin).ln() / (o.fmax / o.fmin).ln()) * (o.height - 1) as f64) as usize;
        cv.hline(y, LEFT, cv.w, [110, 110, 110], true);
        cv.text(2, y.saturating_sub(3), lab, [200, 200, 200], 1);
    }
}

fn time_axis(cv: &mut Canvas, y0: usize, h: usize, secs: f64, start: f64, o: &Opts) {
    let w = (cv.w - LEFT) as f64;
    let px = |t: f64| LEFT + ((t - start) / secs * w) as usize;
    if let Some(bpm) = o.bpm {
        let bar = 60.0 / bpm * o.beats_per_bar as f64;
        let first = ((start - o.downbeat) / bar).ceil() as i64;
        let every = ((secs / bar) / 24.0).ceil().max(1.0) as i64;
        let mut k = first;
        while o.downbeat + k as f64 * bar < start + secs {
            let t = o.downbeat + k as f64 * bar;
            let x = px(t);
            let major = k % every == 0;
            cv.vline(x, y0, y0 + h, if major { [150, 150, 150] } else { [60, 60, 60] }, !major);
            if major {
                cv.text(x + 2, y0 + h + 3, &format!("{}", k + 1), [220, 220, 160], 1);
            }
            k += 1;
        }
    } else {
        let steps = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0];
        let step = *steps.iter().find(|&&s| secs / s <= 14.0).unwrap_or(&60.0);
        let mut t = (start / step).ceil() * step;
        while t < start + secs {
            let x = px(t);
            cv.vline(x, y0, y0 + h, [90, 90, 90], true);
            let lab = if step >= 1.0 {
                format!("{}:{:02}", (t / 60.0) as u32, (t % 60.0).round() as u32)
            } else {
                format!("{t:.2}")
            };
            cv.text(x + 2, y0 + h + 3, &lab, [200, 200, 200], 1);
            t += step;
        }
    }
}

/// one panel: (canvas, the dB grid) titled, with axes
pub fn panel(a: &Audio, start: f64, o: &Opts, title: &str) -> (Canvas, Vec<Vec<f32>>) {
    let (s, secs) = spec_of(a, o);
    let cols = o.width - LEFT;
    let g = grid(&s, o, cols);
    let top = o.top.unwrap_or_else(|| g.iter().flat_map(|r| r.iter()).copied().fold(f32::MIN, f32::max));
    let mut cv = Canvas::new(o.width, o.height + BOTTOM, [0, 0, 0]);
    for (y, row) in g.iter().enumerate() {
        for (x, &d) in row.iter().enumerate() {
            cv.set(LEFT + x, y, heat((d - (top - o.range)) / o.range));
        }
    }
    freq_axis(&mut cv, 0, o);
    time_axis(&mut cv, 0, o.height, secs, start, o);
    cv.text(LEFT + 6, 4, title, [255, 255, 255], 2);
    (cv, g)
}

pub fn stack(panels: Vec<Canvas>) -> Canvas {
    let w = panels.iter().map(|p| p.w).max().unwrap_or(1);
    let h: usize = panels.iter().map(|p| p.h + 4).sum();
    let mut cv = Canvas::new(w, h, [255, 255, 255]);
    let mut y = 0;
    for p in panels {
        cv.blit(&p, 0, y);
        y += p.h + 4;
    }
    cv
}

/// A, B (each on its own loudest point unless an absolute top is given) and B - A in dB
pub fn ab(
    a: &Audio,
    a_start: f64,
    b: &Audio,
    b_start: f64,
    (o, ob): (&Opts, &Opts),
    ta: &str,
    tb: &str,
) -> (Canvas, AbStats) {
    // both on A's duration: the time axes line up
    let secs = a.seconds().min(b.seconds());
    let a2 = a.slice(0.0, Some(secs));
    let b2 = b.slice(0.0, Some(secs));
    let (pa, ga) = panel(&a2, a_start, o, ta);
    let (pb, gb) = panel(&b2, b_start, ob, tb);
    let top_a = ga.iter().flat_map(|r| r.iter()).copied().fold(f32::MIN, f32::max);
    let top_b = gb.iter().flat_map(|r| r.iter()).copied().fold(f32::MIN, f32::max);
    let mut d = Canvas::new(o.width, o.height + BOTTOM, [0, 0, 0]);
    let half = o.range / 4.0;
    let mut stats = AbStats::default();
    let floor = o.range;
    let mut sum2 = 0f64;
    let mut n = 0usize;
    for y in 0..o.height {
        for x in 0..ga[0].len().min(gb[0].len()) {
            let (va, vb) = (ga[y][x] - top_a, gb[y][x] - top_b);
            if va < -floor && vb < -floor {
                continue;
            }
            let diff = vb.max(-floor) - va.max(-floor);
            sum2 += (diff as f64).powi(2);
            n += 1;
            d.set(LEFT + x, y, diverge(diff / half));
        }
    }
    stats.rms_diff_db = (sum2 / n.max(1) as f64).sqrt();
    freq_axis(&mut d, 0, o);
    time_axis(&mut d, 0, o.height, secs, a_start, o);
    d.text(LEFT + 6, 4, &format!("{tb} - {ta}: RED LOUDER, BLUE QUIETER (+-{half:.0} DB)"), [255, 255, 255], 2);
    // per band, B - A in dB (each normalised to its own total)
    let sa = spec_of(&a2, o).0;
    let sb = spec_of(&b2, o).0;
    for &(lo, hi) in BANDS.iter() {
        let m = |s: &Spectrogram| -> f64 {
            let all: f64 = s.band_db(20.0, 20000.0).iter().map(|&v| 10f64.powf(v as f64 / 10.0)).sum();
            let band: f64 = s.band_db(lo, hi).iter().map(|&v| 10f64.powf(v as f64 / 10.0)).sum();
            fx::db(band / all.max(1e-20))
        };
        stats.bands.push(BandDiff { lo, hi, a_db: m(&sa), b_db: m(&sb), diff_db: m(&sb) - m(&sa) });
    }
    (stack(vec![pa, pb, d]), stats)
}

pub const BANDS: [(f64, f64); 8] = [
    (20.0, 60.0),
    (60.0, 150.0),
    (150.0, 400.0),
    (400.0, 1000.0),
    (1000.0, 2500.0),
    (2500.0, 6000.0),
    (6000.0, 12000.0),
    (12000.0, 20000.0),
];

#[derive(Serialize, Default)]
pub struct BandDiff {
    pub lo: f64,
    pub hi: f64,
    pub a_db: f64,
    pub b_db: f64,
    pub diff_db: f64,
}

#[derive(Serialize, Default)]
pub struct AbStats {
    /// the difference image's RMS over the pixels either side shows (dB): 0 identical
    pub rms_diff_db: f64,
    /// each band's share of the whole, A and B (dB) and B - A
    pub bands: Vec<BandDiff>,
}

// ---- the section map ---------------------------------------------------------------------------------------
#[derive(Serialize, Clone)]
pub struct Unit {
    pub index: usize,
    pub start: f64,
    pub end: f64,
    pub rms_db: f32,
    pub low_db: f32,
    pub mid_db: f32,
    pub high_db: f32,
    pub width_db: f32,
    /// beats with a strong low onset on them (a kick); without a tempo, strong low onsets
    pub kicks: usize,
    /// beats whose low end (30..150 Hz) falls 15 dB or more under the track's typical while the rest plays
    pub lowcut_beats: usize,
    pub onsets: usize,
    pub label: String,
}

#[derive(Serialize)]
pub struct Section {
    pub label: String,
    pub start: f64,
    pub end: f64,
    /// bars (1-based) when a tempo is known, else seconds
    pub first: usize,
    pub last: usize,
}

#[derive(Serialize)]
pub struct MapResult {
    pub bpm: Option<f64>,
    pub downbeat: f64,
    pub unit: String,
    pub units: Vec<Unit>,
    pub sections: Vec<Section>,
}

/// the track in units (bars when the tempo is known, else seconds), each labelled:
/// silence, lowcut (the low end gone while the rest plays), drop (low end and a steady kick), beat (a kick, less
/// low end), break (no kick, held material) or quiet
pub fn map(a: &Audio, o: &Opts) -> MapResult {
    let x = a.mono();
    let s = stft(&x, a.rate, 4096, 512);
    let fr = |t: f64| ((t * a.rate as f64 - 2048.0) / 512.0).max(0.0) as usize;
    let (low, mid, high) = (s.band_db(30.0, 150.0), s.band_db(150.0, 2500.0), s.band_db(4000.0, 16000.0));
    let all = s.band_db(20.0, 20000.0);
    let kicks_all = fx::onsets(&s, 30.0, 150.0, 0.5);
    // a kick: a low onset at least as strong as the track's median low onset
    let mut ks: Vec<f32> = kicks_all.iter().map(|k| k.1).collect();
    ks.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let kmed = ks.get(ks.len() / 2).copied().unwrap_or(0.0);
    let kicks: Vec<(f64, f32)> = kicks_all.into_iter().filter(|k| k.1 >= kmed).collect();
    let beat = 60.0 / o.bpm.unwrap_or(120.0);
    let mut lows: Vec<f32> = low.clone();
    lows.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let low_typ = lows.get(lows.len() * 3 / 4).copied().unwrap_or(-120.0);
    let ons = fx::onsets(&s, 150.0, 12000.0, 0.5);
    let wid = fx::width_db(a, 512);
    let (unit, len, t0) = match o.bpm {
        Some(b) => ("bar", 60.0 / b * o.beats_per_bar as f64, o.downbeat.rem_euclid(60.0 / b * o.beats_per_bar as f64)),
        None => ("second", 1.0, 0.0),
    };
    let mut units = vec![];
    let mut t = t0;
    // a lead-in before the first full unit
    if t0 > 0.05 {
        t = t0 - len;
    }
    let mean_db = |v: &[f32], a: usize, b: usize| -> f32 {
        let b = b.min(v.len()).max(a + 1).min(v.len());
        if a >= b {
            return -120.0;
        }
        (10.0 * (v[a..b].iter().map(|&d| 10f64.powf(d as f64 / 10.0)).sum::<f64>() / (b - a) as f64 + 1e-20).log10())
            as f32
    };
    while t < a.seconds() - 0.25 * len {
        let (ts, te) = (t.max(0.0), (t + len).min(a.seconds()));
        let (fa, fb) = (fr(ts), fr(te));
        let (wa, wb) = ((ts * a.rate as f64 / 512.0) as usize, (te * a.rate as f64 / 512.0) as usize);
        units.push(Unit {
            index: units.len() + 1,
            start: ts,
            end: te,
            rms_db: mean_db(&all, fa, fb),
            low_db: mean_db(&low, fa, fb),
            mid_db: mean_db(&mid, fa, fb),
            high_db: mean_db(&high, fa, fb),
            width_db: if wb > wa && wb <= wid.len() {
                wid[wa..wb].iter().sum::<f32>() / (wb - wa) as f32
            } else {
                -120.0
            },
            kicks: if o.bpm.is_some() {
                // kicks in the unit with another a beat before or after (+-35 ms): a pulse, not a chord change
                kicks
                    .iter()
                    .filter(|k| k.0 >= ts && k.0 < te)
                    .filter(|k| kicks.iter().any(|j| ((j.0 - k.0).abs() - beat).abs() < 0.035))
                    .count()
            } else {
                kicks.iter().filter(|k| k.0 >= ts && k.0 < te).count()
            },
            lowcut_beats: {
                let mut n = 0;
                let mut b = t;
                while b < te - 0.01 {
                    let (x0, x1) = (fr(b.max(0.0) + 0.05), fr(b.max(0.0) + beat - 0.05));
                    if b >= ts - 0.01
                        && x1 > x0
                        && mean_db(&low, x0, x1) < low_typ - 15.0
                        && mean_db(&mid, x0, x1) > mean_db(&low, x0, x1)
                    {
                        n += 1;
                    }
                    b += beat;
                }
                n
            },
            onsets: ons.iter().filter(|k| k.0 >= ts && k.0 < te).count(),
            label: String::new(),
        });
        t += len;
    }
    // labels, relative to the track's own levels
    let pct = |f: &dyn Fn(&Unit) -> f32, p: f64| -> f32 {
        let mut v: Vec<f32> = units.iter().map(f).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v.get(((v.len().max(1) - 1) as f64 * p) as usize).copied().unwrap_or(-120.0)
    };
    let (low_hi, all_hi) = (pct(&|u: &Unit| u.low_db, 0.9), pct(&|u: &Unit| u.rms_db, 0.9));
    let per_beat = |u: &Unit| u.kicks as f64 / ((u.end - u.start) / beat).max(1.0);
    for u in units.iter_mut() {
        let steady_kick = per_beat(u) >= 0.7;
        u.label = if u.rms_db < all_hi - 40.0 {
            "silence"
        } else if u.lowcut_beats >= 1
            || (u.low_db < low_hi - 18.0 && u.mid_db > u.low_db + 6.0 && u.rms_db > all_hi - 25.0)
        {
            "lowcut"
        } else if steady_kick && u.low_db > low_hi - 5.0 {
            "drop"
        } else if steady_kick {
            "beat"
        } else if u.rms_db > all_hi - 15.0 {
            "break"
        } else {
            "quiet"
        }
        .into();
    }
    // sections: runs of a label; a lone unit between two equal runs joins them (a fill, a stop)
    let mut sections: Vec<Section> = vec![];
    for (i, u) in units.iter().enumerate() {
        let n = if unit == "bar" { u.index } else { u.start as usize };
        match sections.last_mut() {
            Some(s) if s.label == u.label => {
                s.end = u.end;
                s.last = n;
            }
            _ => {
                let _ = i;
                sections.push(Section { label: u.label.clone(), start: u.start, end: u.end, first: n, last: n });
            }
        }
    }
    MapResult { bpm: o.bpm, downbeat: o.downbeat, unit: unit.into(), units, sections }
}

/// the map as a picture: the spectrogram, then lanes (low, mid, high, width, kicks) and the labels' colours
pub fn map_picture(a: &Audio, m: &MapResult, o: &Opts, title: &str) -> Canvas {
    let (top, _) = panel(a, 0.0, o, title);
    let lane_h = 34;
    let lanes: [(&str, Box<dyn Fn(&Unit) -> f32>); 5] = [
        ("LOW", Box::new(|u: &Unit| u.low_db)),
        ("MID", Box::new(|u: &Unit| u.mid_db)),
        ("HIGH", Box::new(|u: &Unit| u.high_db)),
        ("WIDTH", Box::new(|u: &Unit| u.width_db)),
        ("KICKS", Box::new(|u: &Unit| u.kicks as f32)),
    ];
    let w = o.width;
    let mut cv = Canvas::new(w, top.h + lanes.len() * (lane_h + 2) + 26, [0, 0, 0]);
    cv.blit(&top, 0, 0);
    let secs = a.seconds();
    let px = |t: f64| LEFT + (t / secs * (w - LEFT) as f64) as usize;
    let mut y = top.h + 2;
    for (li, (name, f)) in lanes.iter().enumerate() {
        let vals: Vec<f32> = m.units.iter().map(|u| f(u)).collect();
        let hi = vals.iter().copied().fold(f32::MIN, f32::max);
        let lo = if *name == "KICKS" { 0.0 } else { (hi - 40.0).max(vals.iter().copied().fold(f32::MAX, f32::min)) };
        for (u, &v) in m.units.iter().zip(&vals) {
            let hh = (((v - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0) * lane_h as f32) as usize;
            cv.rect(px(u.start), y + lane_h - hh, px(u.end).saturating_sub(px(u.start)).max(1), hh, series(li));
        }
        cv.text(2, y + 12, name, [220, 220, 220], 1);
        y += lane_h + 2;
    }
    for u in &m.units {
        let c = match u.label.as_str() {
            "drop" => [255, 80, 60],
            "beat" => [255, 170, 60],
            "break" => [80, 160, 255],
            "lowcut" => [200, 90, 255],
            "silence" => [40, 40, 40],
            _ => [90, 110, 90],
        };
        cv.rect(px(u.start), y + 2, px(u.end).saturating_sub(px(u.start)).max(1), 10, c);
    }
    for s in &m.sections {
        if px(s.end) - px(s.start) > 40 {
            cv.text(px(s.start) + 2, y + 14, &s.label, [255, 255, 255], 1);
        }
    }
    cv
}

/// notes (a piano roll) drawn on a spectrogram panel: each note a line at its fundamental
pub fn notes_over(a: &Audio, start: f64, notes: &[Note], o: &Opts, title: &str) -> Canvas {
    let (mut cv, _) = panel(a, start, o, title);
    let secs = a.seconds();
    let w = (o.width - LEFT) as f64;
    for n in notes {
        let hz = 440.0 * 2f64.powf((n.midi as f64 - 69.0) / 12.0);
        if hz < o.fmin || hz > o.fmax {
            continue;
        }
        let y = ((1.0 - (hz / o.fmin).ln() / (o.fmax / o.fmin).ln()) * (o.height - 1) as f64) as usize;
        let (x0, x1) = (LEFT + ((n.start - start) / secs * w) as usize, LEFT + ((n.end - start) / secs * w) as usize);
        for x in x0..x1.max(x0 + 1) {
            cv.set(x, y, [120, 255, 140]);
            cv.set(x, y + 1, [120, 255, 140]);
        }
        cv.vline(x0, y.saturating_sub(3), y + 4, [255, 255, 255], false);
    }
    cv
}

/// a pitch curve (Hz per time) over a spectrogram panel
pub fn pitch_over(a: &Audio, start: f64, pts: &[(f64, f64)], o: &Opts, title: &str) -> Canvas {
    let (mut cv, _) = panel(a, start, o, title);
    let secs = a.seconds();
    let w = (o.width - LEFT) as f64;
    for &(t, hz) in pts {
        if hz <= o.fmin || hz >= o.fmax {
            continue;
        }
        let y = ((1.0 - (hz / o.fmin).ln() / (o.fmax / o.fmin).ln()) * (o.height - 1) as f64) as usize;
        let x = LEFT + ((t - start) / secs * w) as usize;
        cv.rect(x, y, 2, 2, [80, 255, 255]);
    }
    cv
}
