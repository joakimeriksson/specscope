//! specscope: spectrogram views and audio analytics for tuning synths and taking music apart.
//! Every command prints a readable summary; --json writes the numbers for scripts and CI.

mod audio;
mod comparison;
mod diagnostics;
mod features;
mod line;
mod midi;
mod notes;
mod pitch;
mod pocket;
mod render;
mod song;
mod stems;
mod steps;
mod stft;
mod views;

use anyhow::{bail, Context, Result};
use audio::{load, parse_spec, Audio};
use clap::{Args, Parser, Subcommand};
use features as fx;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "specscope",
    version,
    about = "Spectrogram views and audio analytics for tuning synths and taking music apart.\n\nAn INPUT is FILE or FILE:START:END (seconds; either may be empty): WAV, FLAC, or raw 16-bit (.raw)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Args, Clone)]
struct View {
    /// image width, pixels
    #[arg(long, default_value_t = 1600)]
    width: usize,
    /// a panel's height, pixels
    #[arg(long, default_value_t = 360)]
    height: usize,
    #[arg(long, default_value_t = 30.0)]
    fmin: f64,
    #[arg(long, default_value_t = 16000.0)]
    fmax: f64,
    /// dB shown under each panel's top
    #[arg(long, default_value_t = 70.0)]
    range: f32,
    /// an absolute top (dBFS) for every panel instead of each panel's own loudest point
    #[arg(long)]
    top: Option<f32>,
    #[arg(long, default_value_t = 4096)]
    nfft: usize,
    /// bar lines and bar numbers at this tempo ("auto": detect it)
    #[arg(long)]
    bpm: Option<String>,
    /// the first downbeat, seconds in the file (default: detected with --bpm auto, else 0). Once for each input of
    /// `spec` and `ab` when they start at different points; the last one goes for the rest
    #[arg(long, allow_hyphen_values = true)]
    downbeat: Vec<f64>,
    #[arg(long, default_value_t = 4)]
    beats_per_bar: u32,
}

#[derive(Args, Clone)]
struct RawFmt {
    /// sample rate of .raw input
    #[arg(long, default_value_t = 44100)]
    raw_rate: u32,
    /// channels of .raw input
    #[arg(long, default_value_t = 2)]
    raw_channels: u16,
}

#[derive(Subcommand)]
enum Cmd {
    /// Compare matched drum strikes, timing, sustain and cutoff on two separate grids
    Pocket(pocket::Pocket),
    /// Diagnose a recording: onsets against the beat, latency and jitter against MIDI or a click, signs of effects
    Analyze(diagnostics::Analyze),
    /// One instrument's notes, from a track it has to itself: a single voice, or drums
    Part(song::Part),
    /// Take a whole song apart: its instruments, their notes, the bars that repeat, chords and sections, and a page to hear it
    Song(song::whole::Song),
    /// Estimate B's delay and clock drift relative to A from shared attacks
    Align(comparison::Align),
    /// Compare chord, bass, pitch classes and change times on a shared grid
    Compare(comparison::Compare),
    /// A and B step by step on their own grids: hits, holes, spills and levels in each band, and a stem's notes
    Steps(steps::Steps),
    /// One voice note by note: start, length, pitch, gaps, how its filter moves, its riff; and B against it
    Line(line::Line),
    /// Write a local A/B listening page with aligned passage loops
    Review {
        #[command(flatten)]
        pair: comparison::Compare,
        /// New directory for the page and its two audio files
        #[arg(short, long)]
        out: PathBuf,
    },
    /// Compare the harmonics and envelopes of two isolated tones
    Timbre(comparison::Timbre),
    /// Run an explicitly selected local or SSH stem separator
    Stems(stems::Stems),
    /// spectrograms of one or more inputs, stacked (same width; each on its own loudest point unless --top)
    Spec {
        inputs: Vec<String>,
        #[arg(short, long)]
        out: PathBuf,
        /// a title for each input (default: the input)
        #[arg(long)]
        title: Vec<String>,
        #[command(flatten)]
        view: View,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// A and B and their difference (B - A, dB), with per-band differences
    Ab {
        a: String,
        b: String,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        view: View,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// a whole track's sections (bars with --bpm): silence, lowcut, drop, beat, break, quiet; and a picture
    Map {
        input: String,
        #[arg(short, long)]
        out: Option<PathBuf>,
        #[arg(long)]
        json: Option<PathBuf>,
        /// print every bar / second, not only the sections
        #[arg(long)]
        units: bool,
        #[command(flatten)]
        view: View,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// loudness (LUFS, range), peak, RMS, stereo width, brightness and each band's share
    Stats {
        inputs: Vec<String>,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// onset times (all, or in a band: --lo/--hi Hz, e.g. 30..150 for kicks)
    Onsets {
        input: String,
        #[arg(long, default_value_t = 30.0)]
        lo: f64,
        #[arg(long, default_value_t = 16000.0)]
        hi: f64,
        /// higher: fewer onsets
        #[arg(long, default_value_t = 0.5)]
        sensitivity: f32,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// tempo, the beat grid's phase and the first downbeat
    Tempo {
        input: String,
        #[arg(long, default_value_t = 70.0)]
        min_bpm: f64,
        #[arg(long, default_value_t = 180.0)]
        max_bpm: f64,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// a single voice's pitch over time (YIN): its note, tuning in cents, spread, drift and vibrato
    Pitch {
        input: String,
        #[arg(long, default_value_t = 30.0)]
        fmin: f64,
        #[arg(long, default_value_t = 3000.0)]
        fmax: f64,
        /// A4 for the cents
        #[arg(long, default_value_t = 440.0)]
        a4: f64,
        /// YIN's threshold (lower: stricter)
        #[arg(long, default_value_t = 0.15)]
        threshold: f64,
        /// the curve over a spectrogram
        #[arg(short, long)]
        out: Option<PathBuf>,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// a steady note's harmonics: levels, deviation from n x f0, even/odd balance, slope, harmonic-to-noise
    Partials {
        input: String,
        /// the fundamental, Hz (default: found with YIN)
        #[arg(long)]
        f0: Option<f64>,
        #[arg(long, default_value_t = 32)]
        count: usize,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// a note's amplitude envelope: attack, decay, sustain level, release
    Envelope {
        input: String,
        /// the key-up time in the input, seconds (for the release)
        #[arg(long)]
        release_at: Option<f64>,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// the key (major / minor) and the pitch-class profile
    Key {
        input: String,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// a chord a beat or a bar (--bpm, or detected): triads, sevenths, sus, power chords; with the bass note
    Chords {
        input: String,
        /// "auto" or a tempo
        #[arg(long, default_value = "auto")]
        bpm: String,
        #[arg(long)]
        downbeat: Option<f64>,
        /// beat or bar
        #[arg(long, default_value = "bar")]
        per: String,
        #[arg(long, default_value_t = 4)]
        beats_per_bar: u32,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        raw: RawFmt,
    },
    /// polyphonic notes (NMF on harmonic templates, or a synth's own rendered notes): a list, MIDI, a picture
    Notes {
        input: String,
        /// a directory of the synth's single notes (60.wav or C4.wav ...) as templates
        #[arg(long)]
        templates: Option<PathBuf>,
        #[arg(long, default_value_t = 28)]
        lo: i32,
        #[arg(long, default_value_t = 96)]
        hi: i32,
        /// a key's start: its activation above this share of the stretch's strongest
        #[arg(long, default_value_t = 0.06)]
        rel: f32,
        /// ... and above this share of its frame's strongest key
        #[arg(long, default_value_t = 0.25)]
        frame_rel: f32,
        /// the shortest note, seconds
        #[arg(long, default_value_t = 0.06)]
        min_len: f64,
        /// synthetic templates: partials, and their fall (1/n^rolloff)
        #[arg(long, default_value_t = 10)]
        partials: usize,
        #[arg(long, default_value_t = 1.0)]
        rolloff: f32,
        #[arg(long, default_value_t = 120)]
        iters: usize,
        /// keep the drums in (no harmonic / percussive separation before the fit)
        #[arg(long)]
        no_hpss: bool,
        /// a standard MIDI file of the notes
        #[arg(long)]
        midi: Option<PathBuf>,
        /// the MIDI file's tempo ("auto": detected)
        #[arg(long, default_value = "120")]
        bpm: String,
        /// quantise in the MIDI file: divisions a beat (4: sixteenths; 0: none)
        #[arg(long, default_value_t = 0)]
        grid: u32,
        #[arg(short, long)]
        out: Option<PathBuf>,
        #[arg(long)]
        json: Option<PathBuf>,
        #[command(flatten)]
        view: View,
        #[command(flatten)]
        raw: RawFmt,
    },
}

fn open(input: &str, raw: &RawFmt) -> Result<(Audio, f64, String)> {
    let (file, start, end) = parse_spec(input);
    let a = load(Path::new(&file), raw.raw_rate, raw.raw_channels)?;
    let label = Path::new(&file).file_stem().and_then(|s| s.to_str()).unwrap_or(&file).to_string();
    let label = if start > 0.0 || end.is_some() {
        format!("{label} {start:.1}-{}", end.map_or("END".into(), |e| format!("{e:.1}")))
    } else {
        label
    };
    Ok((a.slice(start, end), start, label))
}

fn write_json<T: Serialize>(path: &Option<PathBuf>, v: &T) -> Result<()> {
    if let Some(p) = path {
        std::fs::write(p, serde_json::to_string_pretty(v)?).with_context(|| format!("writing {}", p.display()))?;
        eprintln!("wrote {}", p.display());
    }
    Ok(())
}

/// a tempo option: a number, or "auto" (detected on `a`); with the first downbeat
fn resolve_bpm(s: Option<&str>, downbeat: Option<f64>, a: &Audio) -> (Option<f64>, f64) {
    match s {
        None => (None, downbeat.unwrap_or(0.0)),
        Some("auto") => {
            let sp = stft::stft(&a.mono(), a.rate, 2048, 512);
            let t = fx::tempo(&sp, 70.0, 180.0);
            eprintln!("tempo {:.2} BPM, first downbeat {:.3} s", t.bpm, t.downbeat);
            (Some(t.bpm), downbeat.unwrap_or(t.downbeat))
        }
        Some(v) => (v.parse().ok(), downbeat.unwrap_or(0.0)),
    }
}

fn opts(v: &View, a: &Audio, input: usize) -> views::Opts {
    let downbeat = v.downbeat.get(input).or(v.downbeat.last()).copied();
    let (bpm, downbeat) = resolve_bpm(v.bpm.as_deref(), downbeat, a);
    views::Opts {
        width: v.width.max(views::LEFT + 100),
        height: v.height,
        fmin: v.fmin,
        fmax: v.fmax.min(a.rate as f64 / 2.0),
        range: v.range,
        nfft: v.nfft,
        top: v.top,
        bpm,
        downbeat,
        beats_per_bar: v.beats_per_bar,
    }
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Pocket(a) => pocket::run(a)?,
        Cmd::Analyze(args) => diagnostics::run(args)?,
        Cmd::Part(a) => song::part(a)?,
        Cmd::Song(args) => song::whole::run(args)?,
        Cmd::Align(args) => comparison::align(args)?,
        Cmd::Compare(args) => comparison::compare(args, None)?,
        Cmd::Review { pair, out } => comparison::compare(pair, Some(out))?,
        Cmd::Steps(args) => steps::run(args)?,
        Cmd::Line(args) => line::run(args)?,
        Cmd::Timbre(args) => comparison::timbre(args)?,
        Cmd::Stems(args) => stems::run(args)?,
        Cmd::Spec { inputs, out, title, view, raw } => {
            if inputs.is_empty() {
                bail!("no inputs");
            }
            let mut panels = vec![];
            for (i, inp) in inputs.iter().enumerate() {
                let (a, start, label) = open(inp, &raw)?;
                let o = opts(&view, &a, i);
                panels.push(views::panel(&a, start, &o, title.get(i).map_or(label.as_str(), |s| s.as_str())).0);
            }
            views::stack(panels).save(&out)?;
            eprintln!("wrote {}", out.display());
        }
        Cmd::Ab { a, b, out, json, view, raw } => {
            let (aa, sa, la) = open(&a, &raw)?;
            let (bb, sb, lb) = open(&b, &raw)?;
            let o = opts(&view, &aa, 0);
            let ob = opts(&view, &bb, 1);
            let (cv, st) = views::ab(&aa, sa, &bb, sb, (&o, &ob), &la, &lb);
            cv.save(&out)?;
            println!("difference image RMS {:.1} dB (0: the same)", st.rms_diff_db);
            println!("{:>13}  {:>7} {:>7} {:>7}", "band Hz", "A dB", "B dB", "B-A");
            for d in &st.bands {
                println!("{:>6}-{:<6} {:>7.1} {:>7.1} {:>+7.1}", d.lo, d.hi, d.a_db, d.b_db, d.diff_db);
            }
            write_json(&json, &st)?;
            eprintln!("wrote {}", out.display());
        }
        Cmd::Map { input, out, json, units, view, raw } => {
            let (a, _, label) = open(&input, &raw)?;
            let o = opts(&view, &a, 0);
            let m = views::map(&a, &o);
            if units {
                for u in &m.units {
                    println!(
                        "{} {:>4} {:7.2}s  rms {:6.1} low {:6.1} mid {:6.1} high {:6.1} width {:6.1} kicks {:2} lowcut {} onsets {:3}  {}",
                        m.unit, u.index, u.start, u.rms_db, u.low_db, u.mid_db, u.high_db, u.width_db, u.kicks, u.lowcut_beats, u.onsets, u.label
                    );
                }
            }
            for s in &m.sections {
                let mmss = |t: f64| format!("{}:{:04.1}", (t / 60.0) as u32, t % 60.0);
                println!(
                    "{:>8}  {}s {:>4}..{:<4}  {} - {}",
                    s.label,
                    m.unit,
                    s.first,
                    s.last,
                    mmss(s.start),
                    mmss(s.end)
                );
            }
            if let Some(p) = out {
                views::map_picture(&a, &m, &o, &label).save(&p)?;
                eprintln!("wrote {}", p.display());
            }
            write_json(&json, &m)?;
        }
        Cmd::Stats { inputs, json, raw } => {
            #[derive(Serialize)]
            struct S {
                input: String,
                seconds: f64,
                rate: u32,
                channels: usize,
                lufs: f64,
                max_short_term_lufs: f64,
                loudness_range_lu: f64,
                rms_db: f64,
                peak_db: f64,
                crest_db: f64,
                width_db: f64,
                centroid_hz: f64,
                bands: Vec<(f64, f64, f64)>,
            }
            let mut all = vec![];
            for inp in &inputs {
                let (a, _, _) = open(inp, &raw)?;
                let l = fx::loudness(&a);
                let s = stft::stft(&a.mono(), a.rate, 4096, 2048);
                let c = fx::centroid(&s);
                let tot: f64 = s.band_db(20.0, 20000.0).iter().map(|&v| 10f64.powf(v as f64 / 10.0)).sum();
                let bands = views::BANDS
                    .iter()
                    .map(|&(lo, hi)| {
                        (
                            lo,
                            hi,
                            fx::db(s.band_db(lo, hi).iter().map(|&v| 10f64.powf(v as f64 / 10.0)).sum::<f64>() / tot),
                        )
                    })
                    .collect();
                let w = fx::width_db(&a, 4096);
                let wm = fx::db(w.iter().map(|&v| 10f64.powf(v as f64 / 10.0)).sum::<f64>() / w.len().max(1) as f64);
                let (rms, peak) = (fx::rms_total_db(&a), fx::peak_db(&a));
                let mut cs: Vec<f32> = c.iter().copied().filter(|v| v.is_finite()).collect();
                cs.sort_by(|a, b| a.partial_cmp(b).unwrap());
                all.push(S {
                    input: inp.clone(),
                    seconds: a.seconds(),
                    rate: a.rate,
                    channels: a.ch.len(),
                    lufs: l.integrated_lufs,
                    max_short_term_lufs: l.max_short_term,
                    loudness_range_lu: l.range_lu,
                    rms_db: rms,
                    peak_db: peak,
                    crest_db: peak - rms,
                    width_db: wm,
                    centroid_hz: cs.get(cs.len() / 2).copied().unwrap_or(0.0) as f64,
                    bands,
                });
            }
            for s in &all {
                println!("{}: {:.1} s, {} Hz x{}", s.input, s.seconds, s.rate, s.channels);
                println!(
                    "  loudness {:.1} LUFS (short-term max {:.1}, range {:.1} LU); RMS {:.1} dB, peak {:.1} dBFS, crest {:.1} dB",
                    s.lufs, s.max_short_term_lufs, s.loudness_range_lu, s.rms_db, s.peak_db, s.crest_db
                );
                println!(
                    "  width (side/mid) {:.1} dB; brightness (median centroid) {:.0} Hz",
                    s.width_db, s.centroid_hz
                );
                println!(
                    "  bands: {}",
                    s.bands.iter().map(|(lo, hi, d)| format!("{lo}-{hi} {d:.1}")).collect::<Vec<_>>().join(" | ")
                );
            }
            write_json(&json, &all)?;
        }
        Cmd::Onsets { input, lo, hi, sensitivity, json, raw } => {
            let (a, start, _) = open(&input, &raw)?;
            let s = stft::stft(&a.mono(), a.rate, 2048, 256);
            let on: Vec<(f64, f32)> =
                fx::onsets(&s, lo, hi, sensitivity).into_iter().map(|(t, v)| (t + start, v)).collect();
            for (t, v) in &on {
                println!("{t:9.3}  {v:6.2}");
            }
            eprintln!("{} onsets", on.len());
            write_json(&json, &on)?;
        }
        Cmd::Tempo { input, min_bpm, max_bpm, json, raw } => {
            let (a, start, _) = open(&input, &raw)?;
            let s = stft::stft(&a.mono(), a.rate, 2048, 256);
            let t = fx::tempo(&s, min_bpm, max_bpm);
            println!(
                "{:.2} BPM (confidence {:.2}); beat grid from {:.3} s, first downbeat {:.3} s",
                t.bpm,
                t.confidence,
                t.phase + start,
                t.downbeat + start
            );
            #[derive(Serialize)]
            struct T {
                bpm: f64,
                phase: f64,
                downbeat: f64,
                confidence: f64,
            }
            write_json(
                &json,
                &T { bpm: t.bpm, phase: t.phase + start, downbeat: t.downbeat + start, confidence: t.confidence },
            )?;
        }
        Cmd::Pitch { input, fmin, fmax, a4, threshold, out, json, raw } => {
            let (a, start, label) = open(&input, &raw)?;
            let hop = (a.rate / 200) as usize; // 5 ms
            let fr = pitch::yin(&a.mono(), a.rate, fmin, fmax, hop, threshold);
            let tu = pitch::tuning(&fr, a4, hop as f64 / a.rate as f64);
            match &tu {
                Some(t) => println!(
                    "{} {:.2} Hz ({:+.1} cents); spread {:.1} cents, drift {:+.1} cents; vibrato {:.2} Hz +-{:.1} cents; {} voiced frames",
                    t.note, t.median_hz, t.cents, t.spread_cents, t.drift_cents, t.vibrato_hz, t.vibrato_cents, t.voiced_frames
                ),
                None => println!("no steady pitch found"),
            }
            if let Some(p) = out {
                let v = View {
                    width: 1600,
                    height: 420,
                    fmin: fmin.max(20.0),
                    fmax: (fmax * 8.0).min(a.rate as f64 / 2.0),
                    range: 70.0,
                    top: None,
                    nfft: 8192,
                    bpm: None,
                    downbeat: vec![],
                    beats_per_bar: 4,
                };
                let pts: Vec<(f64, f64)> = fr.iter().filter(|f| f.hz > 0.0).map(|f| (f.t + start, f.hz)).collect();
                views::pitch_over(&a, start, &pts, &opts(&v, &a, 0), &label).save(&p)?;
                eprintln!("wrote {}", p.display());
            }
            #[derive(Serialize)]
            struct P<'a> {
                tuning: &'a Option<pitch::Tuning>,
                frames: Vec<pitch::PitchFrame>,
            }
            write_json(
                &json,
                &P { tuning: &tu, frames: fr.iter().map(|f| pitch::PitchFrame { t: f.t + start, ..*f }).collect() },
            )?;
        }
        Cmd::Partials { input, f0, count, json, raw } => {
            let (a, _, _) = open(&input, &raw)?;
            let x = a.mono();
            let f0 = match f0 {
                Some(f) => f,
                None => {
                    let fr = pitch::yin(&x, a.rate, 25.0, 4000.0, (a.rate / 100) as usize, 0.15);
                    pitch::tuning(&fr, 440.0, 0.01).map(|t| t.median_hz).context("no pitch found: give --f0")?
                }
            };
            let p = pitch::partials(&x, a.rate, f0, count);
            println!(
                "f0 {:.2} Hz ({} {:+.0} c); slope {:.1} dB/octave; even-odd {:+.1} dB; harmonic-to-noise {:.1} dB",
                p.f0,
                fx::note_name(pitch::midi_of(p.f0).round() as i32),
                (pitch::midi_of(p.f0) - pitch::midi_of(p.f0).round()) * 100.0,
                p.slope_db_per_octave,
                p.even_odd_db,
                p.harmonic_to_noise_db
            );
            for q in &p.partials {
                let bar = "#".repeat(((q.level_db + 70.0).max(0.0) / 2.0) as usize);
                println!("{:3} {:9.2} Hz {:+6.1} c {:7.1} dB {bar}", q.n, q.hz, q.deviation_cents, q.level_db);
            }
            write_json(&json, &p)?;
        }
        Cmd::Envelope { input, release_at, json, raw } => {
            let (a, start, _) = open(&input, &raw)?;
            let e = pitch::envelope(&a.mono(), a.rate, release_at.map(|t| t - start));
            println!(
                "onset {:.3} s, peak {:.1} dBFS; attack {:.0} ms, decay {:.0} ms, sustain {}, release {}",
                e.onset_s + start,
                e.peak_db,
                e.attack_ms,
                e.decay_ms,
                e.sustain_db.map_or("none (it dies away)".into(), |s| format!("{s:.1} dB")),
                e.release_ms.map_or("-".into(), |r| format!("{r:.0} ms (to -40 dB)"))
            );
            write_json(&json, &e)?;
        }
        Cmd::Key { input, json, raw } => {
            let (a, _, _) = open(&input, &raw)?;
            let s = stft::stft(&a.mono(), a.rate, 8192, 2048);
            let c = fx::mean_chroma(&fx::chroma(&s, 55.0, 2000.0));
            let k = fx::key(&c);
            for (n, r) in &k {
                println!("{n:9} {r:.3}");
            }
            println!(
                "profile: {}",
                fx::NOTE_NAMES
                    .iter()
                    .zip(c.iter())
                    .map(|(n, v)| format!("{n} {:.0}", v * 100.0))
                    .collect::<Vec<_>>()
                    .join("  ")
            );
            #[derive(Serialize)]
            struct K {
                keys: Vec<(String, f64)>,
                chroma: [f32; 12],
            }
            write_json(&json, &K { keys: k, chroma: c })?;
        }
        Cmd::Chords { input, bpm, downbeat, per, beats_per_bar, json, raw } => {
            let (a, start, _) = open(&input, &raw)?;
            let (bpm, db) = resolve_bpm(Some(&bpm), downbeat, &a);
            let bpm = bpm.context("a tempo: --bpm N or auto")?;
            let len = 60.0 / bpm * if per == "beat" { 1.0 } else { beats_per_bar as f64 };
            let s = stft::stft(&a.mono(), a.rate, 8192, 1024);
            let hi = fx::chroma(&s, 110.0, 2000.0);
            let lo = fx::chroma(&s, 30.0, 140.0);
            #[derive(Serialize)]
            struct C {
                index: usize,
                start: f64,
                chord: String,
                bass: String,
                score: f64,
            }
            let mut out = vec![];
            let mut t = db.rem_euclid(len);
            if t > 0.05 {
                t -= len;
            }
            while t < a.seconds() - len * 0.25 {
                let (fa, fb) = (
                    (((t.max(0.0)) * a.rate as f64) as usize / 1024).min(hi.len()),
                    (((t + len) * a.rate as f64) as usize / 1024).min(hi.len()),
                );
                if fb > fa {
                    let ch = fx::mean_chroma(&hi[fa..fb]);
                    let bs = fx::mean_chroma(&lo[fa..fb]);
                    let (name, score) = fx::chord(&ch, Some(&bs));
                    let b = (0..12).max_by(|&i, &j| bs[i].partial_cmp(&bs[j]).unwrap()).unwrap();
                    out.push(C {
                        index: out.len() + 1,
                        start: t.max(0.0) + start,
                        chord: name,
                        bass: fx::NOTE_NAMES[b].into(),
                        score,
                    });
                }
                t += len;
            }
            let mut line = String::new();
            for (i, c) in out.iter().enumerate() {
                let tag = if c.bass
                    != c.chord.trim_end_matches(|ch: char| !ch.is_ascii_uppercase() && ch != '#').to_string()
                    && !c.chord.starts_with(&c.bass)
                {
                    format!("{}/{}", c.chord, c.bass)
                } else {
                    c.chord.clone()
                };
                line += &format!("{:>9}", tag);
                if (i + 1) % 8 == 0 {
                    println!("{:>4}: {line}", i + 2 - 8);
                    line.clear();
                }
            }
            if !line.is_empty() {
                println!("{:>4}: {line}", out.len() / 8 * 8 + 1);
            }
            write_json(&json, &out)?;
        }
        Cmd::Notes {
            input,
            templates,
            lo,
            hi,
            rel,
            frame_rel,
            min_len,
            partials,
            rolloff,
            iters,
            no_hpss,
            midi,
            bpm,
            grid,
            out,
            json,
            view,
            raw,
        } => {
            let (a, start, label) = open(&input, &raw)?;
            let hop = (a.rate as usize / 100).max(64); // 10 ms
            let s = stft::stft(&a.mono(), a.rate, 8192, hop);
            let s = if no_hpss { s } else { stft::harmonic(&s, 31, 31) };
            let t = match &templates {
                Some(d) => {
                    let mut t = notes::from_dir(d, 8192, 0.8)?;
                    let keep: Vec<usize> = (0..t.keys.len()).filter(|&i| t.keys[i] >= lo && t.keys[i] <= hi).collect();
                    t.keys = keep.iter().map(|&i| t.keys[i]).collect();
                    t.w = keep.iter().map(|&i| t.w[i].clone()).collect();
                    t
                }
                None => notes::synthetic(lo, hi, partials, rolloff),
            };
            let v = notes::logspec(&s);
            let h = notes::activations(&v, &t, iters);
            let mut ns = notes::pick(&h, &t, hop as f64 / a.rate as f64, rel, frame_rel, min_len);
            let start = start + s.frame_time(0); // a frame stands for its middle
            for n in ns.iter_mut() {
                n.start += start;
                n.end += start;
            }
            for n in &ns {
                println!("{:9.3} {:9.3}  {:4} {:3}  vel {:3}", n.start, n.end, n.name, n.midi, n.velocity);
            }
            eprintln!("{} notes", ns.len());
            if let Some(p) = midi {
                let (b, _) = resolve_bpm(Some(&bpm), None, &a);
                let shifted: Vec<notes::Note> = ns
                    .iter()
                    .map(|n| notes::Note { start: n.start - start, end: n.end - start, ..n.clone() })
                    .collect();
                midi::write(&p, &shifted, b.unwrap_or(120.0), 0, grid)?;
                eprintln!("wrote {}", p.display());
            }
            if let Some(p) = out {
                let o = opts(&view, &a, 0);
                views::notes_over(&a, start, &ns, &o, &label).save(&p)?;
                eprintln!("wrote {}", p.display());
            }
            write_json(&json, &ns)?;
        }
    }
    Ok(())
}
