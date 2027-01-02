//! One song: split into instruments, each read note by note, laid on the song's bars, and the bars that repeat named.

use super::{archive, chords, drums, voice};
use crate::diagnostics::{
    self,
    report::Confidence,
    stats::{median, quantile},
};
use crate::{audio, features as fx, midi, notes::Note, open, render::Canvas, stems, stft, views, write_json};
use crate::{Audio, RawFmt};
use anyhow::{ensure, Context, Result};
use clap::Args;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

#[derive(Args)]
pub struct Song {
    /// FILE or FILE:START:END
    input: String,
    /// New directory: stems, song.json, song.mid, song.png and index.html
    #[arg(short, long)]
    out: PathBuf,
    /// A directory with the instruments already apart: bass.wav, drums.wav, other.wav, vocals.wav
    #[arg(long, conflicts_with_all = ["worker", "ssh"])]
    stems: Option<PathBuf>,
    /// Program that splits: WAV on stdin, a ZIP of WAVs on stdout (examples/specscope-separate)
    #[arg(long, conflicts_with = "ssh")]
    worker: Option<PathBuf>,
    /// Run specscope-separate on this host instead: the audio is sent there
    #[arg(long)]
    ssh: Option<String>,
    /// Another program to read the chords: WAV on stdin, on stdout JSON notes [{"start", "end", "midi", "amp"}]
    #[arg(long)]
    notes_worker: Option<PathBuf>,
    /// Tempo; estimated without it
    #[arg(long)]
    bpm: Option<f64>,
    /// A bar's start, seconds; estimated without it
    #[arg(long, allow_hyphen_values = true)]
    downbeat: Option<f64>,
    #[command(flatten)]
    raw: RawFmt,
}

#[derive(Serialize)]
struct Report {
    schema_version: u32,
    bpm: f64,
    bar_s: f64,
    /// the first bar's start
    downbeat_s: f64,
    bars: usize,
    key: String,
    tempo_confidence: Confidence,
    parts: Vec<Part>,
    /// two chords a bar, from everything but the drums; none where nothing plays several notes at once
    chords: Vec<[String; 2]>,
    sections: Vec<Section>,
    notes: Vec<String>,
}

#[derive(Serialize)]
struct Part {
    name: &'static str,
    level_db: f64,
    /// how the notes were read
    reader: &'static str,
    notes: Vec<Read>,
    /// each bar's pattern: an index into `patterns`, none: silent
    bars: Vec<Option<usize>>,
    patterns: Vec<Pattern>,
}

#[derive(Serialize, Clone)]
struct Read {
    start: f64,
    end: f64,
    midi: i32,
    name: String,
    velocity: u8,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    slide: bool,
}

#[derive(Serialize)]
struct Pattern {
    label: String,
    times: usize,
    first_bar: usize,
    /// sixteen steps: notes as text for a voice (^ accent, / slid into, - held, . rest), rows of x for drums
    steps: Vec<String>,
}

#[derive(Serialize)]
struct Section {
    first_bar: usize,
    bars: usize,
    playing: Vec<&'static str>,
}

const PARTS: [&str; 6] = ["drums", "bass", "other", "vocals", "guitar", "piano"];

fn write_wav(path: &Path, a: &Audio) -> Result<()> {
    let spec = hound::WavSpec {
        channels: a.ch.len() as u16,
        sample_rate: a.rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec)?;
    for i in 0..a.len() {
        for c in &a.ch {
            w.write_sample((c[i] * 32768.0).round().clamp(-32768.0, 32767.0) as i16)?;
        }
    }
    Ok(w.finalize()?)
}

/// a worker's answer to one WAV
fn ask(mut cmd: std::process::Command, wav: &Path) -> Result<Vec<u8>> {
    let out = cmd.stdin(std::fs::File::open(wav)?).stdout(Stdio::piped()).spawn().context("start the worker")?;
    let out = out.wait_with_output()?;
    ensure!(out.status.success(), "the worker exited with {}", out.status);
    Ok(out.stdout)
}

/// the instruments as WAVs in `dir`
fn split(args: &Song, mix: &Path, dir: &Path) -> Result<Vec<(&'static str, Audio)>> {
    if let Some(from) = &args.stems {
        for p in PARTS {
            let f = from.join(format!("{p}.wav"));
            if f.exists() {
                std::fs::copy(&f, dir.join(format!("{p}.wav")))?;
            }
        }
    } else {
        let zip = ask(stems::command(args.worker.as_ref(), args.ssh.as_deref())?, mix)?;
        for (name, data) in archive::members(&zip)? {
            // only the names expected, never a path of the archive's own
            if let Some(p) = PARTS.iter().find(|p| name == format!("{p}.wav")) {
                std::fs::File::create(dir.join(format!("{p}.wav")))?.write_all(data)?;
            }
        }
    }
    let mut out = vec![];
    for p in PARTS {
        let f = dir.join(format!("{p}.wav"));
        if f.exists() {
            out.push((p, audio::load(&f, 44100, 2)?));
        }
    }
    ensure!(!out.is_empty(), "no stems: expected bass.wav, drums.wav, other.wav, vocals.wav");
    Ok(out)
}

fn read(name: &str, a: &Audio, worker: Option<&PathBuf>, wav: &Path) -> Result<(&'static str, Vec<Read>)> {
    let x = a.mono();
    Ok(match name {
        "drums" => {
            let hit = |h: drums::Hit| Read {
                start: h.start,
                end: h.start + 0.05,
                midi: h.midi,
                name: h.drum.name().into(),
                velocity: h.velocity,
                slide: false,
            };
            ("strikes, band by band", drums::hits(&x, a.rate).into_iter().map(hit).collect())
        }
        "bass" | "vocals" => {
            let (lo, hi) = if name == "bass" { (38.0, 500.0) } else { (75.0, 1100.0) };
            let n = voice::notes(&x, a.rate, lo, hi).into_iter().map(|n| Read {
                start: n.start,
                end: n.end,
                midi: n.midi,
                name: n.name,
                velocity: n.velocity,
                slide: n.slide,
            });
            ("one voice, by pitch", n.collect())
        }
        _ => match worker {
            Some(w) => {
                #[derive(Deserialize)]
                struct Found {
                    start: f64,
                    end: f64,
                    midi: i32,
                    amp: f64,
                }
                let json = ask(std::process::Command::new(w), wav)?;
                let found: Vec<Found> = serde_json::from_slice(&json).context("the notes worker's JSON")?;
                let n = found.into_iter().filter(|n| (0..128).contains(&n.midi) && n.end > n.start).map(|n| Read {
                    start: n.start,
                    end: n.end,
                    midi: n.midi,
                    name: fx::note_name(n.midi),
                    velocity: (n.amp * 127.0).clamp(1.0, 127.0) as u8,
                    slide: false,
                });
                ("several voices, by the notes worker", n.collect())
            }
            None => {
                let n = chords::notes(&x, a.rate).into_iter().map(|n| Read {
                    start: n.start,
                    end: n.end,
                    midi: n.midi,
                    name: fx::note_name(n.midi),
                    velocity: n.velocity(),
                    slide: false,
                });
                ("several voices, by Basic Pitch", n.collect())
            }
        },
    })
}

/// what a split leaves of one instrument in another's track: notes far under the track's own level, and the bass's own
/// notes again
fn clean(parts: &mut [Part], stems: &[(&'static str, Audio)]) {
    let bass: Vec<(f64, f64, i32)> = parts
        .iter()
        .filter(|p| p.name == "bass")
        .flat_map(|p| p.notes.iter().map(|n| (n.start, n.end, n.midi)))
        .collect();
    for p in parts.iter_mut().filter(|p| !matches!(p.name, "bass" | "drums")) {
        let Some((_, a)) = stems.iter().find(|s| s.0 == p.name) else { continue };
        let db = fx::rms_db(a, (a.rate / 100) as usize);
        let level = |n: &Read| {
            let (i, j) = ((n.start * 100.0) as usize, (n.end * 100.0) as usize + 1);
            db[i.min(db.len())..j.min(db.len()).max(i.min(db.len()))].iter().copied().fold(-200f32, f32::max)
        };
        let usual = quantile(&db.iter().map(|&v| v as f64).collect::<Vec<_>>(), 0.95);
        p.notes.retain(|n| {
            let shared: f64 =
                bass.iter().filter(|b| b.2 == n.midi).map(|b| (b.1.min(n.end) - b.0.max(n.start)).max(0.0)).sum();
            level(n) as f64 > usual - 22.0 && shared < 0.5 * (n.end - n.start)
        });
    }
}

/// a bar's start among the sixteen steps: kicks and snares where they usually are, crashes and entries on the one
fn downbeat(step: f64, origin: f64, parts: &[Part]) -> (f64, f64) {
    let mut score = [0f64; 16];
    for p in parts {
        for (i, n) in p.notes.iter().enumerate() {
            let at = ((n.start - origin) / step).round() as i64;
            // after two bars' silence, a part comes in on the one
            let enters = i == 0 || n.start - p.notes[i - 1].end > 16.0 * step;
            for (k, s) in score.iter_mut().enumerate() {
                *s += match ((at - k as i64).rem_euclid(16), n.name.as_str()) {
                    (0, "kick") => 1.0,
                    (4 | 12, "kick") => 0.3,
                    (8, "kick") => 0.5,
                    (4 | 12, "snare/clap") => 1.0,
                    (0, "crash") => 6.0,
                    (0, _) if p.name == "bass" => 0.5,
                    _ => 0.0,
                };
                if enters && (at - k as i64).rem_euclid(16) == 0 {
                    *s += 8.0;
                }
            }
        }
    }
    let best = (0..16).max_by(|&a, &b| score[a].total_cmp(&score[b])).unwrap_or(0);
    let next = (0..16).filter(|&k| k != best).map(|k| score[k]).fold(0.0, f64::max);
    (origin + best as f64 * step, ((score[best] - next) / score[best].max(1e-9)).clamp(0.0, 1.0))
}

type Steps = BTreeMap<(usize, i32), (u8, bool, usize)>;

fn letter(i: usize) -> String {
    let c = (b'A' + (i % 26) as u8) as char;
    if i < 26 {
        c.to_string()
    } else {
        format!("{c}{}", i / 26 + 1)
    }
}

fn patterns(p: &mut Part, zero: f64, step: f64, bars: usize) {
    let mut by: Vec<Steps> = vec![BTreeMap::new(); bars];
    for n in &p.notes {
        let at = ((n.start - zero) / step).round() as i64;
        if at >= 0 && (at / 16) < bars as i64 {
            let held = (((n.end - n.start) / step).round() as usize).max(1);
            let (b, at) = (&mut by[at as usize / 16], at as usize % 16);
            if matches!(p.name, "bass" | "vocals") {
                if b.range((at, i32::MIN)..=(at, i32::MAX)).any(|(_, v)| v.2 >= held) {
                    continue;
                }
                b.retain(|k, _| k.0 != at);
            }
            b.insert((at, n.midi), (n.velocity, n.slide, held));
        }
    }
    let v: Vec<f64> = p.notes.iter().map(|n| n.velocity as f64).collect();
    let typical = median(&v);
    let mut kept: Vec<&Steps> = vec![];
    for (b, s) in by.iter().enumerate() {
        if s.is_empty() {
            p.bars.push(None);
            continue;
        }
        let same = |k: &Steps| {
            2.0 * s.keys().filter(|q| k.contains_key(*q)).count() as f64 / (s.len() + k.len()) as f64 >= 0.8
        };
        let i = kept.iter().position(|k| same(k)).unwrap_or_else(|| {
            kept.push(s);
            let (label, steps) = (letter(kept.len() - 1), text(p.name, s, typical));
            p.patterns.push(Pattern { label, times: 0, first_bar: b + 1, steps });
            kept.len() - 1
        });
        p.patterns[i].times += 1;
        p.bars.push(Some(i));
    }
}

fn text(part: &str, s: &Steps, typical: f64) -> Vec<String> {
    if part == "drums" {
        let row = |d: &drums::Drum| {
            let line: String = (0..16).map(|i| if s.contains_key(&(i, d.key())) { 'x' } else { '.' }).collect();
            line.contains('x').then(|| format!("{:10} {line}", d.name()))
        };
        return drums::Drum::ALL.iter().filter_map(row).collect();
    }
    let mut cells = vec![String::from("."); 16];
    for (&(at, midi), &(velocity, slide, held)) in s {
        let accent = if velocity as f64 > typical * 1.2 { "^" } else { "" };
        let name = format!("{}{accent}{}", fx::note_name(midi), if slide { "/" } else { "" });
        if cells[at] == "." || cells[at] == "-" {
            cells[at] = name;
        } else {
            cells[at] += &format!("+{name}");
        }
        for c in cells.iter_mut().take((at + held).min(16)).skip(at + 1) {
            if c == "." {
                *c = "-".into();
            }
        }
    }
    vec![cells.join(" ")]
}

/// "A x8, B x4, -, ..."
fn order(p: &Part) -> String {
    let mut out: Vec<(String, usize)> = vec![];
    for b in &p.bars {
        let l = b.map_or("-".into(), |i| p.patterns[i].label.clone());
        match out.last_mut() {
            Some(o) if o.0 == l => o.1 += 1,
            _ => out.push((l, 1)),
        }
    }
    out.iter().map(|(l, n)| if *n > 1 { format!("{l}x{n}") } else { l.clone() }).collect::<Vec<_>>().join(" ")
}

fn sections(parts: &[Part], stems: &[(&'static str, Audio)], zero: f64, bar: f64, bars: usize) -> Vec<Section> {
    let mut out: Vec<Section> = vec![];
    let loud: Vec<(&'static str, Vec<bool>)> = parts
        .iter()
        .filter_map(|p| {
            let a = &stems.iter().find(|s| s.0 == p.name)?.1;
            let level = |b: usize| {
                fx::rms_total_db(&a.slice((zero + b as f64 * bar).max(0.0), Some(zero + (b + 1) as f64 * bar)))
            };
            Some((p.name, (0..bars).map(|b| level(b) > p.level_db - 20.0).collect()))
        })
        .collect();
    for b in 0..bars {
        let playing: Vec<&'static str> = loud.iter().filter(|l| l.1[b]).map(|l| l.0).collect();
        match out.last_mut() {
            Some(s) if s.playing == playing => s.bars += 1,
            _ => out.push(Section { first_bar: b + 1, bars: 1, playing }),
        }
    }
    out
}

pub fn run(args: Song) -> Result<()> {
    ensure!(
        args.stems.is_some() || args.worker.is_some() || args.ssh.is_some(),
        "say how to split the song: --stems DIR, --worker PROGRAM or --ssh HOST"
    );
    let (mix, _, _) = open(&args.input, &args.raw)?;
    std::fs::create_dir(&args.out).with_context(|| format!("create new directory {}", args.out.display()))?;
    let wav = args.out.join("mix.wav");
    write_wav(&wav, &mix)?;
    eprintln!("splitting {:.0} s into instruments", mix.seconds());
    let stems = split(&args, &wav, &args.out)?;
    eprintln!("reading {}", stems.iter().map(|s| s.0).collect::<Vec<_>>().join(", "));
    let whole = fx::rms_total_db(&mix);
    let mut notes = vec![];
    let mut parts: Vec<Part> = stems
        .par_iter()
        .filter(|(_, a)| fx::rms_total_db(a) > whole - 24.0)
        .map(|(name, a)| {
            let (reader, notes) = read(name, a, args.notes_worker.as_ref(), &args.out.join(format!("{name}.wav")))?;
            Ok(Part { name, level_db: fx::rms_total_db(a), reader, notes, bars: vec![], patterns: vec![] })
        })
        .collect::<Result<_>>()?;
    for (name, _) in stems.iter().filter(|s| !parts.iter().any(|p| p.name == s.0)) {
        notes.push(format!("{name}: 24 dB or more under the song, left out as what the split leaves over"));
    }
    clean(&mut parts, &stems);
    // the drums keep the time best, where there are any
    let drums = stems.iter().find(|s| s.0 == "drums" && parts.iter().any(|p| p.name == "drums" && p.notes.len() > 30));
    let clock = |a: &Audio| {
        let o = diagnostics::Options { bpm: args.bpm, beat_at: args.downbeat, ..Default::default() };
        diagnostics::grid_of(a, &o)
    };
    let grid = [drums.map(|d| &d.1), Some(&mix)]
        .into_iter()
        .flatten()
        .filter_map(clock)
        .max_by(|a, b| a.gathered.total_cmp(&b.gathered))
        .context("no steady tempo found: give --bpm")?;
    let (bpm, step) = (grid.bpm, 15.0 / grid.bpm);
    let (one, sure) = match args.downbeat {
        Some(d) => (d, 1.0),
        None => downbeat(step, grid.origin_s, &parts),
    };
    if sure < 0.1 {
        notes.push("the bar's first beat is a guess: give --downbeat if the patterns start in the wrong place".into());
    }
    let bar = 16.0 * step;
    let first = parts.iter().filter_map(|p| p.notes.first()).map(|n| n.start).fold(mix.seconds(), f64::min);
    let zero = one + ((first + step / 2.0 - one) / bar).floor() * bar;
    let bars = (((mix.seconds() - zero) / bar).ceil() as usize).max(1);
    parts.iter_mut().for_each(|p| patterns(p, zero, step, bars));
    // harmony without the drums in it
    let tonal: Vec<&Audio> = stems.iter().filter(|s| s.0 != "drums").map(|s| &s.1).collect();
    let n = tonal.iter().map(|a| a.len()).min().unwrap_or(0);
    let sum: Vec<f32> = (0..n).map(|i| tonal.iter().map(|a| a.ch.iter().map(|c| c[i]).sum::<f32>()).sum()).collect();
    let s = stft::stft(&sum, mix.rate, 8192, 2048);
    let (c, low) = (fx::chroma(&s, 110.0, 2500.0), fx::chroma(&s, 35.0, 180.0));
    let chord = |from: f64, to: f64| -> String {
        let f = |t: f64| (((t - s.frame_time(0)) * mix.rate as f64 / 2048.0).max(0.0) as usize).min(c.len());
        let (i, j) = (f(from), f(to));
        let mut keys: Vec<i32> = parts
            .iter()
            .filter(|p| !matches!(p.name, "drums" | "bass" | "vocals"))
            .flat_map(|p| p.notes.iter().filter(|n| n.start.max(from) + 0.06 < n.end.min(to)).map(|n| n.midi % 12))
            .collect();
        keys.sort_unstable();
        keys.dedup();
        if i >= j || keys.len() < 2 {
            return "-".into();
        }
        fx::chord(&fx::mean_chroma(&c[i..j]), Some(&fx::mean_chroma(&low[i..j]))).0
    };
    let chords = (0..bars)
        .map(|b| {
            let t = zero + b as f64 * bar;
            [chord(t, t + bar / 2.0), chord(t + bar / 2.0, t + bar)]
        })
        .collect();
    let key = if c.is_empty() { "-".into() } else { fx::key(&fx::mean_chroma(&c))[0].0.clone() };
    let sections = sections(&parts, &stems, zero, bar, bars);
    let tempo_confidence = grid.confidence;
    let r = Report {
        schema_version: 1,
        bpm,
        bar_s: bar,
        downbeat_s: zero,
        bars,
        key,
        tempo_confidence,
        parts,
        chords,
        sections,
        notes,
    };
    finish(&args.out, &r, &stems)?;
    print!("{}", summary(&r));
    println!("Open {}", args.out.join("index.html").display());
    Ok(())
}

fn finish(dir: &Path, r: &Report, stems: &[(&'static str, Audio)]) -> Result<()> {
    write_json(&Some(dir.join("song.json")), r)?;
    let plain = |p: &Part, shift: f64| -> Vec<Note> {
        let one = |n: &Read| Note {
            start: (n.start - shift).max(0.0),
            end: (n.end - shift).max(0.0),
            midi: n.midi,
            name: n.name.clone(),
            velocity: n.velocity,
        };
        p.notes.iter().map(one).collect()
    };
    let channel = |i: usize, name: &str| if name == "drums" { 9 } else { i.min(8) as u8 };
    let tracks: Vec<(&str, u8, Vec<Note>)> =
        r.parts.iter().enumerate().map(|(i, p)| (p.name, channel(i, p.name), plain(p, r.downbeat_s))).collect();
    midi::write_tracks(&dir.join("song.mid"), &tracks, r.bpm)?;
    let view = |name: &str| views::Opts {
        width: 1800,
        height: 240,
        fmin: 30.0,
        fmax: if name == "bass" { 2000.0 } else { 12000.0 },
        range: 65.0,
        nfft: 4096,
        top: None,
        bpm: Some(r.bpm),
        downbeat: r.downbeat_s,
        beats_per_bar: 4,
    };
    let panels: Vec<Canvas> = r
        .parts
        .par_iter()
        .filter_map(|p| {
            let a = &stems.iter().find(|s| s.0 == p.name)?.1;
            Some(views::notes_over(a, 0.0, &plain(p, 0.0), &view(p.name), p.name))
        })
        .collect();
    views::stack(panels).save(&dir.join("song.png"))?;
    // the report's words are the program's own: no path or file name goes into the page
    let json = serde_json::to_string(r)?.replace("</", "<\\/");
    std::fs::write(dir.join("index.html"), include_str!("song.html").replace("REPORT_JSON", &json))?;
    Ok(())
}

fn summary(r: &Report) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(
        s,
        "{:.2} BPM {}, {} bars from {:.2} s, {}",
        r.bpm,
        diagnostics::trust(&r.tempo_confidence),
        r.bars,
        r.downbeat_s,
        r.key
    );
    for c in &r.sections {
        let who = if c.playing.is_empty() { "silence".into() } else { c.playing.join(" + ") };
        let _ =
            writeln!(s, "  bar {:3}, {:2} {}  {who}", c.first_bar, c.bars, if c.bars == 1 { "bar " } else { "bars" });
    }
    for p in &r.parts {
        let _ = writeln!(s, "{}: {} notes, {} patterns\n  {}", p.name, p.notes.len(), p.patterns.len(), order(p));
        let mut often: Vec<&Pattern> = p.patterns.iter().collect();
        often.sort_by_key(|q| std::cmp::Reverse(q.times));
        for q in often.iter().take(3) {
            for (i, l) in q.steps.iter().enumerate() {
                let _ = writeln!(s, "  {:3} {l}", if i == 0 { q.label.as_str() } else { "" });
            }
        }
    }
    for n in &r.notes {
        let _ = writeln!(s, "  - {n}");
    }
    s
}
