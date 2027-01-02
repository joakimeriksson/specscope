//! Two recordings of one arrangement, step by step: where each band is hit, where it is held, where it has a hole,
//! and (on a stem) which note sounds. An average spectrum can agree while the parts play something else: this can not.
use crate::{features as fx, open, render::diverge, render::heat, render::Canvas, write_json, Audio, RawFmt};
use anyhow::{ensure, Result};
use clap::Args;
use rayon::prelude::*;
use rustfft::{num_complex::Complex, FftPlanner};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Args)]
pub struct Steps {
    /// Reference
    a: String,
    /// Render to compare
    b: String,
    /// A's tempo
    #[arg(long)]
    bpm: f64,
    /// B's tempo if it differs
    #[arg(long)]
    bpm_b: Option<f64>,
    /// A's first downbeat, seconds in the selected clip
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    downbeat: f64,
    /// B's first downbeat, seconds in the selected clip
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    downbeat_b: f64,
    /// Steps a bar
    #[arg(long, default_value_t = 16)]
    steps: usize,
    #[arg(long, default_value_t = 4)]
    beats_per_bar: u32,
    /// Bars to compare (default: all that both have)
    #[arg(long)]
    bars: Option<usize>,
    /// Number shown for the first bar
    #[arg(long, default_value_t = 1)]
    first_bar: usize,
    /// Band edges in Hz, ascending
    #[arg(long, value_delimiter = ',', default_value = "30,100,250,1000,4000,16000")]
    edges: Vec<f64>,
    /// A hit: this many dB above the end of the step before
    #[arg(long, default_value_t = 6.0)]
    rise: f64,
    /// Compare each step's strongest note in LO,HI Hz (for a stem with one voice)
    #[arg(long, value_delimiter = ',')]
    notes: Option<Vec<f64>>,
    /// Print every bar's patterns that differ
    #[arg(long)]
    patterns: bool,
    /// Bars by steps, A, B and B - A for each band
    #[arg(short, long)]
    out: Option<PathBuf>,
    #[arg(long)]
    json: Option<PathBuf>,
    #[command(flatten)]
    raw: RawFmt,
}

/// Slices a step: the first two carry the attack, the last two what is held
const SLICES: usize = 4;
/// Levels below a band's loud steps by more than this are all "silent"
const DEPTH: f64 = 36.0;
/// A hole (or a spill): one side sounds within AUDIBLE of its loud steps, the other is GAP below it
const AUDIBLE: f64 = 18.0;
const GAP: f64 = 12.0;

struct Biquad([f64; 5], [f64; 2]);
impl Biquad {
    fn new(hz: f64, rate: f64, high: bool) -> Self {
        let w = std::f64::consts::TAU * (hz / rate).min(0.49);
        let (s, c) = w.sin_cos();
        let al = s * std::f64::consts::FRAC_1_SQRT_2;
        let a0 = 1.0 + al;
        let (b0, b1) = if high { ((1.0 + c) / 2.0, -(1.0 + c)) } else { ((1.0 - c) / 2.0, 1.0 - c) };
        Self([b0 / a0, b1 / a0, b0 / a0, -2.0 * c / a0, (1.0 - al) / a0], [0.0; 2])
    }
    fn run(&mut self, x: f64) -> f64 {
        let [b0, b1, b2, a1, a2] = self.0;
        let y = b0 * x + self.1[0];
        self.1[0] = b1 * x - a1 * y + self.1[1];
        self.1[1] = b2 * x - a2 * y;
        y
    }
}

/// Mean power of a band (fourth-order edges) in every slice; the grid starts at `t0` and may begin before the clip
fn slices(x: &[f32], rate: f64, lo: f64, hi: f64, t0: f64, len: f64, n: usize) -> Vec<f64> {
    let mut f = [
        Biquad::new(lo, rate, true),
        Biquad::new(lo, rate, true),
        Biquad::new(hi, rate, false),
        Biquad::new(hi, rate, false),
    ];
    let mut sum = vec![(0.0, 0usize); n];
    for (i, &v) in x.iter().enumerate() {
        let y = f.iter_mut().fold(v as f64, |v, q| q.run(v));
        let k = (i as f64 / rate - t0) / len;
        if k >= 0.0 && (k as usize) < n {
            let s = &mut sum[k as usize];
            s.0 += y * y;
            s.1 += 1;
        }
    }
    sum.iter().map(|s| s.0 / s.1.max(1) as f64).collect()
}

struct Lane {
    /// dB a step against the clip's loudness
    level: Vec<f64>,
    hit: Vec<bool>,
    top: f64,
}

fn lane(p: &[f64], lufs: f64, rise: f64) -> Lane {
    let db = |v: f64| 10.0 * (v + 1e-14).log10() - lufs;
    let level: Vec<f64> = p.chunks(SLICES).map(|s| db(s.iter().sum::<f64>() / SLICES as f64)).collect();
    let mut sorted = level.clone();
    sorted.sort_by(f64::total_cmp);
    let top = sorted[((sorted.len() - 1) as f64 * 0.95) as usize];
    let hit = (0..level.len())
        .map(|i| {
            let now = db(p[i * SLICES].max(p[i * SLICES + 1]));
            let before = if i == 0 { f64::MIN } else { db(p[i * SLICES - 1]) };
            now > top - AUDIBLE && now - before.max(top - DEPTH) >= rise
        })
        .collect();
    Lane { level: level.iter().map(|v| v.max(top - DEPTH)).collect(), hit, top }
}

#[derive(Serialize)]
struct Band {
    lo: f64,
    hi: f64,
    hits_a: usize,
    hits_b: usize,
    hits_both: usize,
    /// 1: every hit of A is in B and no other
    hit_score: f64,
    /// A sounds, B does not
    holes: usize,
    /// B sounds, A does not
    spills: usize,
    level_error_db: f64,
    bias_db: f64,
    /// each bar's mean absolute level difference
    bar_error_db: Vec<f64>,
}

#[derive(Serialize)]
struct NoteReport {
    both_sound: usize,
    same: usize,
    other_octave: usize,
    /// B's octave against A's, over the steps with the same pitch class
    mean_octaves: f64,
    other_note: usize,
    a: Vec<Option<i32>>,
    b: Vec<Option<i32>>,
}

#[derive(Serialize)]
struct Report {
    bars: usize,
    steps: usize,
    score_db: f64,
    bands: Vec<Band>,
    notes: Option<NoteReport>,
    /// bars from the worst on: (bar, mean error dB)
    worst_bars: Vec<(usize, f64)>,
}

fn step_notes(x: &[f32], rate: f64, t0: f64, len: f64, n: usize, lo: f64, hi: f64) -> Vec<Option<i32>> {
    const N: usize = 16384;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    let size = ((len * 0.95 * rate) as usize).clamp(64, N);
    let found: Vec<(Option<i32>, f64)> = (0..n)
        .into_par_iter()
        .map(|i| {
            let at = ((t0 + i as f64 * len + len * 0.05) * rate) as isize;
            let mut buf = vec![Complex::new(0f32, 0f32); N];
            for (j, c) in buf.iter_mut().enumerate().take(size) {
                let w = 0.5 - 0.5 * (std::f32::consts::TAU * j as f32 / size as f32).cos();
                c.re = usize::try_from(at + j as isize).ok().and_then(|k| x.get(k)).copied().unwrap_or(0.0) * w;
            }
            fft.process(&mut buf);
            // the strongest bin a quarter tone either side of hz
            let amp = |hz: f64| -> f64 {
                let k = |h: f64| h * N as f64 / rate;
                let (a, b) = (k(hz * 0.975) as usize, (k(hz * 1.025).ceil() as usize).min(N / 2 - 1));
                (a..=b.max(a)).filter(|&q| q < N / 2).map(|q| buf[q].norm() as f64).fold(0.0, f64::max)
            };
            let (m0, m1) = (crate::pitch::midi_of(lo).ceil() as i32, crate::pitch::midi_of(hi).floor() as i32);
            let hz = |m: i32| 440.0 * 2f64.powf((m as f64 - 69.0) / 12.0);
            let loud = (m0..=m1).map(|m| amp(hz(m))).fold(0.0, f64::max);
            let best = (m0..=m1)
                .filter(|&m| amp(hz(m)) > loud * 0.18)
                .map(|m| (m, (1..=6).map(|h| amp(hz(m) * h as f64) / h as f64).sum::<f64>()))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            (best.map(|b| b.0), loud)
        })
        .collect();
    let mut all: Vec<f64> = found.iter().map(|f| f.1).collect();
    all.sort_by(f64::total_cmp);
    let floor = all[(all.len() - 1) * 95 / 100] * 0.1;
    found.into_iter().map(|(m, v)| m.filter(|_| v > floor && v > 0.0)).collect()
}

pub fn run(o: Steps) -> Result<()> {
    ensure!(o.raw.raw_rate > 0 && o.raw.raw_channels > 0, "invalid raw format");
    let bpm_b = o.bpm_b.unwrap_or(o.bpm);
    ensure!((20.0..=400.0).contains(&o.bpm) && (20.0..=400.0).contains(&bpm_b), "tempo: 20 to 400 BPM");
    ensure!((1..=96).contains(&o.steps) && (1..=32).contains(&o.beats_per_bar), "steps: 1 to 96 a bar");
    ensure!(o.edges.len() >= 2 && o.edges[0] > 0.0 && o.edges.windows(2).all(|w| w[0] < w[1]), "--edges: ascending Hz");
    if let Some(n) = &o.notes {
        ensure!(n.len() == 2 && n[0] >= 20.0 && n[0] < n[1], "--notes LO,HI");
    }
    let (a, _, la) = open(&o.a, &o.raw)?;
    let (b, _, lb) = open(&o.b, &o.raw)?;
    let bar = |bpm: f64| 60.0 / bpm * o.beats_per_bar as f64;
    let fits = |x: &Audio, t: f64, bpm: f64| (((x.seconds() - t) / bar(bpm) + 0.02).floor().max(0.0)) as usize;
    let both = fits(&a, o.downbeat, o.bpm).min(fits(&b, o.downbeat_b, bpm_b));
    let bars = o.bars.unwrap_or(both).min(both);
    ensure!(bars > 0, "no whole bar in both clips after the downbeats");
    let n = bars * o.steps;
    let side = |x: &Audio, t0: f64, bpm: f64| -> (Vec<Lane>, Option<Vec<Option<i32>>>) {
        let (mono, rate, len) = (x.mono(), x.rate as f64, bar(bpm) / o.steps as f64);
        // the level of what is compared, not of the whole clip
        let lufs = fx::loudness(&x.slice(t0.max(0.0), Some(t0 + bars as f64 * bar(bpm)))).integrated_lufs.max(-90.0);
        let lanes = o
            .edges
            .par_windows(2)
            .map(|w| lane(&slices(&mono, rate, w[0], w[1], t0, len / SLICES as f64, n * SLICES), lufs, o.rise))
            .collect();
        (lanes, o.notes.as_ref().map(|f| step_notes(&mono, rate, t0, len, n, f[0], f[1])))
    };
    let (aa, na) = side(&a, o.downbeat, o.bpm);
    let (bb, nb) = side(&b, o.downbeat_b, bpm_b);

    let mut bands = vec![];
    for (i, (p, q)) in aa.iter().zip(&bb).enumerate() {
        let count = |f: &dyn Fn(usize) -> bool| (0..n).filter(|&k| f(k)).count();
        // one floor for both, so that two silences are the same
        let floor = p.top - DEPTH;
        let diff: Vec<f64> = (0..n).map(|k| q.level[k].max(floor) - p.level[k]).collect();
        let (ha, hb) = (count(&|k| p.hit[k]), count(&|k| q.hit[k]));
        let hits = count(&|k| p.hit[k] && q.hit[k]);
        bands.push(Band {
            lo: o.edges[i],
            hi: o.edges[i + 1],
            hits_a: ha,
            hits_b: hb,
            hits_both: hits,
            hit_score: if ha + hb == 0 { 1.0 } else { 2.0 * hits as f64 / (ha + hb) as f64 },
            holes: count(&|k| p.level[k] > p.top - AUDIBLE && diff[k] < -GAP),
            spills: count(&|k| q.level[k] > p.top - AUDIBLE && diff[k] > GAP),
            level_error_db: diff.iter().map(|d| d.abs()).sum::<f64>() / n as f64,
            bias_db: diff.iter().sum::<f64>() / n as f64,
            bar_error_db: diff
                .chunks(o.steps)
                .map(|c| c.iter().map(|d| d.abs()).sum::<f64>() / c.len() as f64)
                .collect(),
        });
    }
    let mut worst: Vec<(usize, f64)> = (0..bars)
        .map(|j| (j + o.first_bar, bands.iter().map(|b| b.bar_error_db[j]).sum::<f64>() / bands.len() as f64))
        .collect();
    let score = worst.iter().map(|w| w.1).sum::<f64>() / bars as f64;
    worst.sort_by(|a, b| b.1.total_cmp(&a.1));
    let notes = na.zip(nb).map(|(a, b)| {
        let pairs: Vec<(i32, i32)> = a.iter().zip(&b).filter_map(|(a, b)| Some(((*a)?, (*b)?))).collect();
        let octave: Vec<i32> = pairs.iter().filter(|(a, b)| (a - b) % 12 == 0).map(|(a, b)| (b - a) / 12).collect();
        let same = octave.iter().filter(|&&d| d == 0).count();
        NoteReport {
            both_sound: pairs.len(),
            same,
            other_octave: octave.len() - same,
            mean_octaves: octave.iter().sum::<i32>() as f64 / octave.len().max(1) as f64,
            other_note: pairs.len() - octave.len(),
            a,
            b,
        }
    });

    println!("{bars} bars of {} steps; mean step error {score:.1} dB (levels against each clip's loudness)", o.steps);
    println!(
        "{:>13} {:>7} {:>6} {:>6} {:>6} {:>6} {:>7} {:>7} {:>7}",
        "band Hz", "hits A", "B", "both", "score", "holes", "spills", "err dB", "B-A dB"
    );
    for b in &bands {
        println!(
            "{:>6}-{:<6} {:>7} {:>6} {:>6} {:>6.2} {:>6} {:>7} {:>7.1} {:>+7.1}",
            b.lo, b.hi, b.hits_a, b.hits_b, b.hits_both, b.hit_score, b.holes, b.spills, b.level_error_db, b.bias_db
        );
    }
    if let Some(r) = &notes {
        println!(
            "notes: {} steps sound in both; {} the same, {} in another octave (mean {:+.1}), {} another note",
            r.both_sound, r.same, r.other_octave, r.mean_octaves, r.other_note
        );
    }
    println!(
        "worst bars: {}",
        worst.iter().take(8).map(|w| format!("{} ({:.1})", w.0, w.1)).collect::<Vec<_>>().join("  ")
    );
    if o.patterns {
        // X a hit, = held, . silent
        let mark = |l: &Lane, k: usize| match () {
            _ if l.hit[k] => 'X',
            _ if l.level[k] > l.top - AUDIBLE => '=',
            _ => '.',
        };
        for j in 0..bars {
            for (i, (p, q)) in aa.iter().zip(&bb).enumerate() {
                let text = |l: &Lane| (j * o.steps..(j + 1) * o.steps).map(|k| mark(l, k)).collect::<String>();
                let (s, t) = (text(p), text(q));
                if s != t {
                    println!("bar {:>3} {:>6}-{:<6} A {s}  B {t}", j + o.first_bar, o.edges[i], o.edges[i + 1]);
                }
            }
            if let Some(r) = &notes {
                let text = |v: &[Option<i32>]| {
                    v[j * o.steps..(j + 1) * o.steps]
                        .iter()
                        .map(|m| format!("{:>4}", m.map_or(".".into(), fx::note_name)))
                        .collect::<String>()
                };
                let (s, t) = (text(&r.a), text(&r.b));
                if s != t {
                    println!("bar {:>3}         notes A {s}\n                      B {t}", j + o.first_bar);
                }
            }
        }
    }
    if let Some(path) = &o.out {
        let (cw, ch) = ((96 / o.steps).max(2), (720 / bars).clamp(4, 20));
        let (pw, head) = (o.steps * cw, 40);
        let group = 3 * pw + 2 * 4 + 18;
        let mut cv = Canvas::new(34 + group * bands.len(), head + bars * ch + 6, [0, 0, 0]);
        cv.text(4, 4, &format!("A {la} | B {lb} | {score:.1} DB"), [255, 255, 255], 1);
        for j in (0..bars).step_by(if ch >= 9 { 1 } else { 4 }) {
            cv.text(4, head + j * ch, &format!("{}", j + o.first_bar), [200, 200, 200], 1);
        }
        for (i, (p, q)) in aa.iter().zip(&bb).enumerate() {
            let x0 = 34 + i * group;
            cv.text(x0, 16, &format!("{}-{} HZ", o.edges[i], o.edges[i + 1]), [255, 220, 120], 1);
            for (s, name) in ["A", "B", "B-A"].iter().enumerate() {
                let x1 = x0 + s * (pw + 4);
                cv.text(x1, 28, name, [200, 200, 200], 1);
                for k in 0..n {
                    let shade = |l: &Lane| heat(((l.level[k] - p.top + DEPTH) / (DEPTH + 3.0)) as f32);
                    let c = match s {
                        0 => shade(p),
                        1 => shade(q),
                        _ => diverge(((q.level[k].max(p.top - DEPTH) - p.level[k]) / 24.0) as f32),
                    };
                    let (x, y) = (x1 + k % o.steps * cw, head + k / o.steps * ch);
                    cv.rect(x, y, cw, ch - 1, c);
                    if s < 2 && [p, q][s].hit[k] {
                        cv.rect(x, y, 1, ch - 1, [90, 200, 255]);
                    }
                }
            }
        }
        cv.save(path)?;
        eprintln!("wrote {}", path.display());
    }
    write_json(&o.json, &Report { bars, steps: o.steps, score_db: score, bands, notes, worst_bars: worst })
}
