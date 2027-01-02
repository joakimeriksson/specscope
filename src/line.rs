//! One voice, note by note: when each note starts and stops (to a fraction of a step), its pitch, its level and how
//! its filter moves inside it; the riff that repeats every few bars; and, with a second recording, what differs.
//! Levels a step can agree while one side plays short notes with holes and a wah and the other a legato drone.
use crate::{features as fx, open, pitch, render::heat, render::Canvas, write_json, Audio, RawFmt};
use anyhow::{ensure, Result};
use clap::Args;
use rayon::prelude::*;
use rustfft::{num_complex::Complex, FftPlanner};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Args)]
pub struct Line {
    /// A stem with one voice
    a: String,
    /// Another to compare with it
    b: Option<String>,
    #[arg(long)]
    bpm: f64,
    /// B's tempo if it differs
    #[arg(long)]
    bpm_b: Option<f64>,
    /// A's first downbeat, seconds in the selected clip
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    downbeat: f64,
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    downbeat_b: f64,
    /// Steps a bar
    #[arg(long, default_value_t = 16)]
    steps: usize,
    #[arg(long, default_value_t = 4)]
    beats_per_bar: u32,
    /// Bars to read (default: all)
    #[arg(long)]
    bars: Option<usize>,
    /// Number shown for the first bar
    #[arg(long, default_value_t = 1)]
    first_bar: usize,
    /// The riff's length in bars
    #[arg(long, default_value_t = 4)]
    cycle: usize,
    /// The voice's lowest and highest note, Hz
    #[arg(long, value_delimiter = ',', default_value = "35,400")]
    range: Vec<f64>,
    /// A note sounds down to this many dB below the loud ones
    #[arg(long, default_value_t = 16.0)]
    gate: f64,
    /// Every note of every bar, not only the riff
    #[arg(long)]
    notes: bool,
    /// Piano rolls: a note's height is its pitch, its colour how open its filter is
    #[arg(short, long)]
    out: Option<PathBuf>,
    #[arg(long)]
    json: Option<PathBuf>,
    #[command(flatten)]
    raw: RawFmt,
}

const HOP: f64 = 0.005;
/// Parts of a step for the comparison
const FINE: usize = 8;

#[derive(Serialize, Clone, Copy, Default)]
struct Frame {
    db: f64,
    midi: f64,
    /// Hz: most of the spectrum (weighted 6 dB an octave up, so a saw is flat) lies under this
    open: f64,
}

#[derive(Serialize, Clone)]
struct Note {
    /// steps from the first downbeat
    at: f64,
    len: f64,
    midi: i32,
    /// its pitch at the end less its pitch at the start, semitones
    slide: f64,
    /// against the voice's loud notes
    db: f64,
    /// the filter at the note's start, a third in, two thirds in, and at its end: Hz
    open: [f64; 4],
    /// when the filter is at a peak inside the note, steps from its start
    wah: Vec<f64>,
}

fn frames(x: &[f32], rate: u32, lo: f64, hi: f64) -> Vec<Frame> {
    let r = rate as f64;
    let n = (x.len() as f64 / r / HOP) as usize;
    // level: a 24 ms Hann window over the power above `lo`
    let k = (-std::f64::consts::TAU * lo * 0.7 / r).exp();
    let (mut y, mut last) = (0.0, 0.0);
    let p: Vec<f64> = x
        .iter()
        .map(|&v| {
            y = k * (y + v as f64 - last);
            last = v as f64;
            y * y
        })
        .collect();
    let w = (0.024 * r) as usize;
    let win: Vec<f64> = (0..w).map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / w as f64).cos()).collect();
    let sum: f64 = win.iter().sum();
    // the pitch needs no treble: a tenth of the samples is a tenth squared of YIN's work
    let d = ((r / (hi * 16.0)) as usize).max(1);
    let low: Vec<f32> = (0..x.len() / d)
        .map(|i| (0..2 * d).filter_map(|j| x.get((i * d + j).checked_sub(d / 2)?)).sum::<f32>() / (2 * d) as f32)
        .collect();
    let rate_d = r / d as f64;
    let hop_d = ((HOP * rate_d).round() as usize).max(1);
    let yin = pitch::yin(&low, rate_d.round() as u32, lo, hi, hop_d, 0.25);
    let at0 = yin.first().map_or(0.0, |f| f.t);
    const N: usize = 2048;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    (0..n)
        .into_par_iter()
        .map(|i| {
            let c = (i as f64 * HOP * r) as isize;
            let get = |j: isize| usize::try_from(j).ok().filter(|&j| j < x.len());
            let pw = (0..w).filter_map(|j| Some(win[j] * p[get(c + j as isize - w as isize / 2)?])).sum::<f64>() / sum;
            let mut b: Vec<Complex<f32>> = (0..N)
                .map(|j| {
                    let h = 0.5 - 0.5 * (std::f32::consts::TAU * j as f32 / N as f32).cos();
                    Complex::new(get(c + j as isize - N as isize / 2).map_or(0.0, |k| x[k]) * h, 0.0)
                })
                .collect();
            fft.process(&mut b);
            let hz = |q: usize| q as f64 * r / N as f64;
            let (q0, q1) = (((100.0 * N as f64 / r) as usize).max(1), ((7000.0 * N as f64 / r) as usize).min(N / 2));
            let e: Vec<f64> = (q0..q1).map(|q| b[q].norm_sqr() as f64 * hz(q) * hz(q)).collect();
            let all: f64 = e.iter().sum();
            let mut run = 0.0;
            let q = e.iter().position(|v| {
                run += v;
                run >= 0.8 * all
            });
            // YIN's frames have their own length, so its times start later
            let f = ((i as f64 * HOP - at0) / (hop_d as f64 / rate_d)).round();
            let hz0 = if f < 0.0 { 0.0 } else { yin.get(f as usize).map_or(0.0, |f| f.hz) };
            Frame {
                db: 10.0 * (pw + 1e-14).log10(),
                midi: if hz0 > 0.0 { pitch::midi_of(hz0) } else { 0.0 },
                open: hz(q0 + q.unwrap_or(0)),
            }
        })
        .collect()
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        0.0
    } else {
        v[v.len() / 2]
    }
}

/// The voice's loud level: what a tenth of its frames exceed
fn top(f: &[Frame]) -> f64 {
    let mut v: Vec<f64> = f.iter().map(|f| f.db).collect();
    v.sort_by(f64::total_cmp);
    v.get(v.len() * 9 / 10).copied().unwrap_or(-140.0)
}

fn notes_of(f: &[Frame], t0: f64, step: f64, n: f64, gate: f64) -> Vec<Note> {
    let loud = top(f);
    let mut on = false;
    let mut open_at = 0;
    let mut runs = vec![];
    for (i, q) in f.iter().enumerate() {
        let now = if on { q.db > loud - gate - 3.0 } else { q.db > loud - gate };
        if now && !on {
            open_at = i;
        }
        if on && !now {
            runs.push((open_at, i));
        }
        on = now;
    }
    if on {
        runs.push((open_at, f.len()));
    }
    let mut cut = vec![];
    for (a, b) in runs {
        // a run is cut where the pitch moves to another semitone and stays there, or where the level jumps up again
        let mut at = a;
        let held = |i: usize, m: f64| (i..(i + 6).min(b)).filter(|&j| (f[j].midi - m).abs() < 0.5).count() >= 4;
        let mut m = 0.0;
        for i in a..b {
            if m == 0.0 {
                if f[i].midi > 0.0 && held(i, f[i].midi) {
                    m = f[i].midi;
                }
            } else if f[i].midi > 0.0 && (f[i].midi - m).abs() > 0.7 && held(i, f[i].midi) && i - at > 6 {
                cut.push((at, i));
                (at, m) = (i, f[i].midi);
            }
            if i > at + 12 && i >= 5 && f[i].db - f[i - 5..i].iter().map(|f| f.db).fold(f64::MAX, f64::min) > 7.0 {
                cut.push((at, i - 3));
                at = i - 3;
            }
        }
        cut.push((at, b));
    }
    cut.into_iter()
        .filter(|(a, b)| (b - a) as f64 * HOP > 0.03)
        .filter_map(|(a, b)| {
            let (s, e) = ((a as f64 * HOP - t0) / step, (b as f64 * HOP - t0) / step);
            if s < -0.5 || s >= n {
                return None;
            }
            let q = &f[a..b];
            let some = |r: &[Frame]| median(&mut r.iter().map(|f| f.midi).filter(|&m| m > 0.0).collect::<Vec<_>>());
            let (head, tail) = (some(&q[..q.len() / 3]), some(&q[q.len() * 2 / 3..]));
            let o = |x: f64| {
                let c = (x * (q.len() - 1) as f64) as usize;
                median(&mut q[c.saturating_sub(2)..(c + 3).min(q.len())].iter().map(|f| f.open).collect::<Vec<_>>())
            };
            // peaks that stand half an octave over what lies between them
            let l: Vec<f64> = (0..q.len())
                .map(|c| {
                    median(
                        &mut q[c.saturating_sub(3)..(c + 4).min(q.len())]
                            .iter()
                            .map(|f| f.open.log2())
                            .collect::<Vec<_>>(),
                    )
                })
                .collect();
            let (mut wah, mut low, mut best) = (vec![], f64::MIN, (0, f64::MIN));
            for (i, &v) in l.iter().enumerate() {
                if v > best.1 && (best.1 > f64::MIN || v > low + 0.5) {
                    best = (i, v);
                }
                if best.1 > f64::MIN && v < best.1 - 0.5 {
                    wah.push(best.0 as f64 * HOP / step);
                    (low, best) = (v, (i, f64::MIN));
                }
                low = if low == f64::MIN { f64::MIN } else { low.min(v) };
            }
            if best.1 > f64::MIN {
                wah.push(best.0 as f64 * HOP / step);
            }
            let m = some(q);
            Some(Note {
                at: s,
                len: e - s,
                midi: m.round() as i32,
                slide: if head > 0.0 && tail > 0.0 { tail - head } else { 0.0 },
                db: 10.0 * (q.iter().map(|f| 10f64.powf(f.db / 10.0)).sum::<f64>() / q.len() as f64).log10() - loud,
                open: [o(0.08), o(0.36), o(0.64), o(0.92)],
                wah,
            })
        })
        .collect()
}

#[derive(Serialize)]
struct Common {
    bar: usize,
    /// in how many of the riff's rounds
    seen: usize,
    of: usize,
    /// median ms behind the step
    late_ms: f64,
    step: usize,
    note: Note,
}

/// The notes that come back in at least half of the riff's rounds
fn riff(v: &[Note], steps: usize, cycle: usize, bars: usize, step: f64) -> Vec<Common> {
    let len = steps * cycle;
    let mut out = vec![];
    for k in 0..len {
        let of = (0..bars).filter(|j| j % cycle == k / steps).count();
        let here: Vec<&Note> = v.iter().filter(|n| n.at.round().max(0.0) as usize % len == k).collect();
        if of == 0 || here.len() * 2 < of {
            continue;
        }
        let med = |f: &dyn Fn(&Note) -> f64| median(&mut here.iter().map(|n| f(n)).collect::<Vec<_>>());
        let mut pitches: Vec<i32> = here.iter().map(|n| n.midi).collect();
        pitches.sort();
        let most = pitches.iter().copied().max_by_key(|p| pitches.iter().filter(|q| *q == p).count()).unwrap();
        let w = here.iter().map(|n| n.wah.len()).max().unwrap_or(0);
        let wah = (0..w)
            .filter(|i| here.iter().filter(|n| n.wah.len() > *i).count() * 2 >= here.len())
            .map(|i| median(&mut here.iter().filter_map(|n| n.wah.get(i).copied()).collect::<Vec<_>>()))
            .collect();
        out.push(Common {
            bar: k / steps + 1,
            seen: here.len(),
            of,
            late_ms: med(&|n| n.at - n.at.round()) * step * 1000.0,
            step: k % steps,
            note: Note {
                at: k as f64 + med(&|n| n.at - n.at.round()),
                len: med(&|n| n.len),
                midi: most,
                slide: med(&|n| n.slide),
                db: med(&|n| n.db),
                open: std::array::from_fn(|i| med(&|n: &Note| n.open[i])),
                wah,
            },
        });
    }
    out
}

fn says(n: &Note, step: usize, late: f64) -> String {
    let khz = |v: f64| if v >= 1000.0 { format!("{:.1}k", v / 1000.0) } else { format!("{v:.0}") };
    format!(
        "{step:>3} {:>+4.0} ms  {:<4} {:>5.2} long {:>+5.1} dB  open {:<22}{}{}",
        late,
        if n.midi > 0 { fx::note_name(n.midi) } else { "?".into() },
        n.len,
        n.db,
        n.open.iter().map(|&v| khz(v)).collect::<Vec<_>>().join(" "),
        if n.wah.is_empty() {
            String::new()
        } else {
            format!("  wah at {}", n.wah.iter().map(|w| format!("{w:.1}")).collect::<Vec<_>>().join(" "))
        },
        if n.slide.abs() > 0.5 { format!("  slides {:+.1}", n.slide) } else { String::new() }
    )
}

#[derive(Serialize)]
struct Versus {
    /// time both sound, of the time either does
    sounding: f64,
    /// of A's silence between its first and last note, what B leaves silent
    gaps_kept: f64,
    notes_a: usize,
    notes_b: usize,
    /// A's notes that B starts within half a step
    both: usize,
    same_pitch: usize,
    other_octave: usize,
    /// of the notes in both: median |ms|, and B's length over A's
    timing_ms: f64,
    length_ratio: f64,
    /// how far the filter travels inside a note, octaves: A, B (median of the notes in both)
    travel_a: f64,
    travel_b: f64,
    /// do the filters move together (-1 .. 1), and how far apart are they, octaves
    filter_follows: f64,
    filter_apart: f64,
}

// A rendered attack may explain only one reference attack. Prefer the
// closest candidate when two notes compete for the same onset.
fn pair_notes<'a>(a: &'a [Note], b: &'a [Note]) -> Vec<(&'a Note, &'a Note)> {
    let mut candidates = Vec::new();
    for (i, p) in a.iter().enumerate() {
        let start = b.partition_point(|q| q.at <= p.at - 0.5);
        for (j, q) in b.iter().enumerate().skip(start).take_while(|(_, q)| q.at < p.at + 0.5) {
            candidates.push(((p.at - q.at).abs(), i, j));
        }
    }
    candidates.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut used_a = vec![false; a.len()];
    let mut used_b = vec![false; b.len()];
    let mut pairs = Vec::new();
    for (_, i, j) in candidates {
        if !used_a[i] && !used_b[j] {
            used_a[i] = true;
            used_b[j] = true;
            pairs.push((&a[i], &b[j]));
        }
    }
    pairs
}

fn versus(a: &Side, b: &Side, n: usize) -> Versus {
    let m = n * FINE;
    let at = |s: &Side, k: usize| -> Option<Frame> {
        let f = s.f.get(((s.t0 + (k as f64 + 0.5) / FINE as f64 * s.step) / HOP).max(0.0) as usize)?;
        Some(*f)
    };
    let sounds = |s: &Side| {
        let mut v = vec![false; m];
        for q in &s.notes {
            let start = (q.at.max(0.0) * FINE as f64).round() as usize;
            let end = ((q.at + q.len) * FINE as f64).round() as usize;
            v[start.min(m)..end.min(m)].fill(true);
        }
        v
    };
    let (ga, gb) = (sounds(a), sounds(b));
    let count = |f: &dyn Fn(usize) -> bool| (0..m).filter(|&k| f(k)).count() as f64;
    let (first, last) = (ga.iter().position(|&v| v).unwrap_or(0), ga.iter().rposition(|&v| v).unwrap_or(0));
    let rest = count(&|k| k > first && k < last && !ga[k]);
    let pairs = pair_notes(&a.notes, &b.notes);
    let travel = |n: &Note| {
        let l = n.open.map(f64::log2);
        l.iter().copied().fold(f64::MIN, f64::max) - l.iter().copied().fold(f64::MAX, f64::min)
    };
    let med = |f: &dyn Fn(&(&Note, &Note)) -> f64| median(&mut pairs.iter().map(f).collect::<Vec<_>>());
    let o: Vec<(f64, f64)> = (0..m)
        .filter(|&k| ga[k] && gb[k])
        .filter_map(|k| Some((at(a, k)?.open.max(50.0).log2(), at(b, k)?.open.max(50.0).log2())))
        .collect();
    let c = o.len().max(1) as f64;
    let (ma, mb) = (o.iter().map(|v| v.0).sum::<f64>() / c, o.iter().map(|v| v.1).sum::<f64>() / c);
    let cov = o.iter().map(|v| (v.0 - ma) * (v.1 - mb)).sum::<f64>();
    let (va, vb) =
        (o.iter().map(|v| (v.0 - ma).powi(2)).sum::<f64>(), o.iter().map(|v| (v.1 - mb).powi(2)).sum::<f64>());
    Versus {
        sounding: count(&|k| ga[k] && gb[k]) / count(&|k| ga[k] || gb[k]).max(1.0),
        gaps_kept: if rest == 0.0 { 1.0 } else { count(&|k| k > first && k < last && !ga[k] && !gb[k]) / rest },
        notes_a: a.notes.len(),
        notes_b: b.notes.len(),
        both: pairs.len(),
        same_pitch: pairs.iter().filter(|(p, q)| p.midi == q.midi).count(),
        other_octave: pairs.iter().filter(|(p, q)| p.midi != q.midi && (p.midi - q.midi) % 12 == 0).count(),
        timing_ms: med(&|(p, q)| (q.at - p.at).abs()) * a.step * 1000.0,
        length_ratio: med(&|(p, q)| q.len / p.len.max(0.05)),
        travel_a: med(&|(p, _)| travel(p)),
        travel_b: med(&|(_, q)| travel(q)),
        filter_follows: if va * vb > 0.0 { cov / (va * vb).sqrt() } else { 0.0 },
        filter_apart: o.iter().map(|v| (v.0 - v.1).abs()).sum::<f64>() / c,
    }
}

struct Side {
    f: Vec<Frame>,
    notes: Vec<Note>,
    t0: f64,
    step: f64,
    label: String,
}

#[derive(Serialize)]
struct Voice {
    input: String,
    riff: Vec<Common>,
    notes: Vec<Note>,
}

#[derive(Serialize)]
struct Report {
    bars: usize,
    steps: usize,
    cycle: usize,
    voices: Vec<Voice>,
    versus: Option<Versus>,
}

fn draw(s: &[Side], bars: usize, steps: usize, cycle: usize, first: usize) -> Canvas {
    let (px, lane, head) = ((1500 / (steps * cycle)).clamp(4, 24), 70, 12);
    let rows = bars.div_ceil(cycle);
    let high = (lane + 4) * s.len() + head;
    let mut cv = Canvas::new(40 + px * steps * cycle, 14 + rows * high, [0, 0, 0]);
    let all: Vec<i32> = s.iter().flat_map(|s| s.notes.iter().map(|n| n.midi)).filter(|&m| m > 0).collect();
    let (lo, hi) = (all.iter().min().copied().unwrap_or(24) - 1, all.iter().max().copied().unwrap_or(60) + 1);
    let y_of = |m: f64| ((hi as f64 - m) / (hi - lo).max(1) as f64 * (lane - 8) as f64) as usize;
    cv.text(4, 2, "HEIGHT: PITCH   COLOUR: FILTER, 150 HZ DARK TO 5 KHZ WHITE", [255, 255, 255], 1);
    for r in 0..rows {
        let y0 = 14 + r * high;
        for (i, v) in s.iter().enumerate() {
            let y1 = y0 + head + i * (lane + 4);
            cv.rect(40, y1, px * steps * cycle, lane, [22, 22, 30]);
            cv.text(4, y1 + 30, ["A", "B"][i.min(1)], [255, 220, 120], 1);
            for k in 0..steps * cycle {
                let c = if k % steps == 0 {
                    [150, 150, 60]
                } else if k % (steps / 4).max(1) == 0 {
                    [75, 75, 90]
                } else {
                    [40, 40, 50]
                };
                cv.vline(40 + k * px, y1, y1 + lane, c, false);
            }
            let start = (r * cycle * steps) as f64;
            for n in v.notes.iter().filter(|n| n.at + n.len > start && n.at < start + (cycle * steps) as f64) {
                let (x0, x1) = ((n.at - start) * px as f64, (n.at + n.len - start) * px as f64);
                for x in x0.max(0.0) as usize..(x1 as usize).min(px * steps * cycle) {
                    let t = v.t0 + (start + x as f64 / px as f64) * v.step;
                    let Some(f) = v.f.get((t / HOP).max(0.0) as usize) else { continue };
                    let o = ((f.open.max(150.0) / 150.0).log2() / (5000f64 / 150.0).log2()) as f32;
                    let m = if f.midi > 0.0 && (f.midi - n.midi as f64).abs() < 1.5 { f.midi } else { n.midi as f64 };
                    cv.rect(40 + x, y1 + y_of(m), 1, 8, heat(0.18 + 0.82 * o));
                }
            }
        }
        for j in 0..cycle {
            if r * cycle + j < bars {
                cv.text(42 + j * steps * px, y0 + 2, &format!("{}", first + r * cycle + j), [200, 200, 200], 1);
            }
        }
    }
    cv
}

pub fn run(o: Line) -> Result<()> {
    ensure!(o.raw.raw_rate > 0 && o.raw.raw_channels > 0, "invalid raw format");
    let bpm_b = o.bpm_b.unwrap_or(o.bpm);
    ensure!((20.0..=400.0).contains(&o.bpm) && (20.0..=400.0).contains(&bpm_b), "tempo: 20 to 400 BPM");
    ensure!((1..=96).contains(&o.steps) && (1..=32).contains(&o.beats_per_bar), "steps: 1 to 96 a bar");
    ensure!((1..=16).contains(&o.cycle), "--cycle: 1 to 16 bars");
    ensure!(o.range.len() == 2 && o.range[0] >= 20.0 && o.range[0] < o.range[1], "--range LO,HI");
    ensure!((3.0..=60.0).contains(&o.gate), "--gate: 3 to 60 dB");
    let bar = |bpm: f64| 60.0 / bpm * o.beats_per_bar as f64;
    let mut input = vec![(open(&o.a, &o.raw)?, o.downbeat, o.bpm)];
    if let Some(b) = &o.b {
        input.push((open(b, &o.raw)?, o.downbeat_b, bpm_b));
    }
    let fits = |x: &Audio, t: f64, bpm: f64| (((x.seconds() - t) / bar(bpm) + 0.02).floor().max(0.0)) as usize;
    let most = input.iter().map(|(a, t, b)| fits(&a.0, *t, *b)).min().unwrap_or(0);
    let bars = o.bars.unwrap_or(most).min(most);
    ensure!(bars > 0, "no whole bar after the downbeat");
    let s: Vec<Side> = input
        .into_iter()
        .map(|((a, _, label), t0, bpm)| {
            let step = bar(bpm) / o.steps as f64;
            let end = t0 + bars as f64 * bar(bpm);
            let f = frames(&a.slice(0.0, Some(end)).mono(), a.rate, o.range[0], o.range[1]);
            let notes = notes_of(&f, t0, step, (bars * o.steps) as f64, o.gate);
            Side { f, notes, t0, step, label }
        })
        .collect();
    let riffs: Vec<Vec<Common>> = s.iter().map(|s| riff(&s.notes, o.steps, o.cycle, bars, s.step)).collect();
    for (i, (v, r)) in s.iter().zip(&riffs).enumerate() {
        println!("{} {}: {} notes in {bars} bars; the riff of {} bars", ["A", "B"][i], v.label, v.notes.len(), o.cycle);
        for c in r {
            println!("  bar {:>2} {}   {}/{}", c.bar, says(&c.note, c.step, c.late_ms), c.seen, c.of);
        }
        if o.notes {
            for n in &v.notes {
                let k = n.at.round().max(0.0);
                let (j, q) = (k as usize / o.steps, k as usize % o.steps);
                println!("  {:>3} {}", j + o.first_bar, says(n, q, (n.at - k) * v.step * 1000.0));
            }
        }
    }
    let vs = (s.len() == 2).then(|| versus(&s[0], &s[1], bars * o.steps));
    if let Some(v) = &vs {
        println!(
            "sounding together {:.0} % of the time either does; B keeps {:.0} % of A's gaps",
            v.sounding * 100.0,
            v.gaps_kept * 100.0
        );
        println!(
            "notes: {} in A, {} in B, {} start together ({} the same pitch, {} in another octave); {:.0} ms apart; B's are {:.2} times as long",
            v.notes_a, v.notes_b, v.both, v.same_pitch, v.other_octave, v.timing_ms, v.length_ratio
        );
        println!(
            "filter: travels {:.1} octaves a note in A, {:.1} in B; follows {:.2}; {:.1} octaves apart",
            v.travel_a, v.travel_b, v.filter_follows, v.filter_apart
        );
    }
    if let Some(path) = &o.out {
        draw(&s, bars, o.steps, o.cycle, o.first_bar).save(path)?;
        eprintln!("wrote {}", path.display());
    }
    let voices = s.into_iter().zip(riffs).map(|(s, riff)| Voice { input: s.label, riff, notes: s.notes }).collect();
    write_json(&o.json, &Report { bars, steps: o.steps, cycle: o.cycle, voices, versus: vs })
}

#[test]
fn one_attack_cannot_match_two_notes() {
    let note = |at| Note { at, len: 0.25, midi: 48, slide: 0., db: 0., open: [200.; 4], wah: vec![] };
    let a = [note(0.), note(0.6)];
    let b = [note(0.4)];
    let pairs = pair_notes(&a, &b);
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].0.at, 0.6);
    assert!(pair_notes(&[note(0.)], &[note(0.5)]).is_empty());
}
