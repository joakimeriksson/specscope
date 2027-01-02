//! `analyze`: timing (onsets, beat grid, latency and jitter against MIDI or a click) and signs of effects (decay,
//! echo, limiting, modulation) in one recording. The effects are estimates: every part has a confidence and caveats.

mod effects;
pub mod report;
pub mod stats;
#[cfg(test)]
mod tests;
pub mod timing;

use crate::audio::Audio;
use crate::{features, midi, stft};
use anyhow::{bail, ensure, Context, Result};
use clap::Args;
use report::*;
use std::fmt::Write as _;
use std::path::PathBuf;

#[derive(Args)]
pub struct Analyze {
    /// FILE or FILE:START:END (seconds)
    #[arg(required_unless_present = "input")]
    file: Option<String>,
    /// the same, as an option
    #[arg(short, long, conflicts_with = "file")]
    input: Option<String>,
    /// write the report as JSON to this file; without a file name, to standard output (the summary then goes to
    /// standard error)
    #[arg(long, num_args = 0..=1, default_missing_value = "-")]
    json: Option<PathBuf>,
    /// the tempo (default: estimated)
    #[arg(long)]
    bpm: Option<f64>,
    /// grid lines a beat to measure against (4: sixteenths, 3: triplets)
    #[arg(long, default_value_t = 4)]
    division: u32,
    /// a beat's time in the file, seconds: makes early and late absolute (default: fitted to the onsets)
    #[arg(long)]
    beat_at: Option<f64>,
    /// measure latency, jitter and drift against a MIDI file's note starts
    #[arg(long, conflicts_with = "ref_audio")]
    ref_midi: Option<PathBuf>,
    /// only this MIDI channel (1..16) of --ref-midi
    #[arg(long, requires = "ref_midi", value_parser = clap::value_parser!(u8).range(1..=16))]
    ref_channel: Option<u8>,
    /// ... or against a click track's (or a direct recording's) attacks: FILE or FILE:START:END
    #[arg(long)]
    ref_audio: Option<String>,
    /// the longest latency looked for, either way, ms
    #[arg(long, default_value_t = 500.0)]
    max_latency_ms: f64,
    #[command(flatten)]
    raw: crate::RawFmt,
}

/// What to measure against; times are seconds from the start of the audio given to `analyze`
pub struct Options {
    pub bpm: Option<f64>,
    pub division: u32,
    pub beat_at: Option<f64>,
    pub reference: Option<Vec<f64>>,
    pub max_latency_s: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options { bpm: None, division: 4, beat_at: None, reference: None, max_latency_s: 0.5 }
    }
}

type Beat = (f64, TempoSource, f64);

/// the tempo, given or estimated, and the onsets' grid at it
fn beat(x: &[f32], rate: u32, on: &[Onset], o: &Options) -> (Option<Beat>, Option<GridTiming>) {
    // the tempo needs enough beats to find; --bpm takes any length
    let mut tempo = match o.bpm {
        Some(b) => Some((b, TempoSource::Given, 1.0)),
        None if on.len() >= 8 && x.len() as f64 / rate as f64 >= 4.0 => {
            let t = features::tempo(&stft::stft(x, rate, 2048, 512), 70.0, 180.0);
            (t.confidence > 0.1).then_some((t.bpm, TempoSource::Estimated, t.confidence))
        }
        None => None,
    };
    let on_grid = |tempo: Option<Beat>| {
        let (bpm, source, trust) = tempo?;
        timing::grid(on, &timing::GridArgs { bpm, source, trust, division: o.division, origin: o.beat_at })
    };
    let mut grid = on_grid(tempo);
    // an estimate is often a simple ratio off: where the onsets do not fit it, one they fit clearly better is taken
    if let Some((bpm, TempoSource::Estimated, trust)) = tempo {
        let fit = |g: &Option<GridTiming>| g.as_ref().map_or(0.0, |g| g.gathered);
        if fit(&grid) < 0.5 {
            for ratio in [1.5, 2.0 / 3.0, 4.0 / 3.0, 0.75] {
                let other = Some((bpm * ratio, TempoSource::Estimated, trust * 0.8));
                let g = on_grid(other).filter(|g| (70.0..=180.0).contains(&g.bpm));
                if fit(&g) > fit(&grid) + 0.25 {
                    (tempo, grid) = (other, g);
                }
            }
        }
    }
    // an estimate is rounded by its frames: the onsets that follow its grid know the tempo better
    if let (Some(t), Some(g)) = (tempo.as_mut(), &grid) {
        if matches!(t.1, TempoSource::Estimated)
            && g.confidence.score > 0.1
            && (g.effective_bpm / t.0 - 1.0).abs() < 0.02
        {
            t.0 = g.effective_bpm;
            grid = on_grid(tempo);
        }
    }
    (tempo, grid)
}

/// a recording's beat grid alone
pub fn grid_of(a: &Audio, o: &Options) -> Option<GridTiming> {
    let x = a.mono();
    beat(&x, a.rate, &timing::onsets(&x, a.rate), o).1
}

/// The whole report for one recording. Nothing here reads or writes a file.
pub fn analyze(a: &Audio, o: &Options) -> (Timing, Effects, Vec<String>) {
    let x = a.mono();
    let mut notes = vec![];
    let on = timing::onsets(&x, a.rate);
    let (tempo, grid) = beat(&x, a.rate, &on, o);
    if grid.is_none() {
        notes.push("no beat grid: too few onsets, or no tempo found (give --bpm)".into());
    }
    let reference = o.reference.as_ref().and_then(|r| timing::against(&on, r, o.max_latency_s));
    if o.reference.is_some() && reference.is_none() {
        notes.push("nothing in the audio matches the reference within the longest latency looked for".into());
    }
    if on.is_empty() {
        notes.push("no onsets found".into());
    }
    let s = stft::stft(&x, a.rate, 1usize << (a.rate as f64 * 0.0213).log2().round() as u32, a.rate as usize / 200);
    let effects = Effects {
        decay: effects::decay(&s, &on, a.seconds()),
        echo: effects::echo(&x, a.rate, &on, tempo.map(|t| t.0)),
        dynamics: effects::dynamics(a),
        modulation: effects::modulation(&x, a.rate, &on),
    };
    let rise: Vec<f64> = on.iter().filter_map(|o| o.rise_ms).collect();
    let median_rise_ms = (!rise.is_empty()).then(|| stats::median(&rise));
    (Timing { onset_count: on.len(), median_rise_ms, onsets: on, grid, reference }, effects, notes)
}

pub fn run(args: Analyze) -> Result<()> {
    let input = args.input.or(args.file).context("an input: FILE or --input FILE")?;
    if let Some(b) = args.bpm {
        ensure!(b.is_finite() && (20.0..=400.0).contains(&b), "--bpm: 20 to 400");
    }
    ensure!((1..=48).contains(&args.division), "--division: 1 to 48");
    ensure!(args.max_latency_ms > 0.0 && args.max_latency_ms <= 10_000.0, "--max-latency-ms: up to 10000");
    let (a, start, _) = crate::open(&input, &args.raw)?;
    if a.len() < a.rate as usize / 20 {
        bail!("{input}: under 50 ms of audio");
    }
    let reference = match (&args.ref_midi, &args.ref_audio) {
        (Some(p), _) => {
            let all = midi::read_onsets(p)?;
            let t: Vec<f64> = all
                .iter()
                .filter(|n| args.ref_channel.is_none_or(|c| n.channel + 1 == c))
                .map(|n| n.time - start)
                .filter(|&t| t > -args.max_latency_ms / 1000.0 && t < a.seconds())
                .collect();
            ensure!(!t.is_empty(), "{}: no note starts in this stretch{}", p.display(), {
                if args.ref_channel.is_some() {
                    " on that channel"
                } else {
                    ""
                }
            });
            Some(t)
        }
        (None, Some(f)) => {
            let (r, from, _) = crate::open(f, &args.raw)?;
            let t: Vec<f64> = timing::onsets(&r.mono(), r.rate).iter().map(|o| o.time_s + from - start).collect();
            ensure!(!t.is_empty(), "{f}: no onsets found");
            Some(t)
        }
        _ => None,
    };
    let options = Options {
        bpm: args.bpm,
        division: args.division,
        beat_at: args.beat_at.map(|t| t - start),
        reference,
        max_latency_s: args.max_latency_ms / 1000.0,
    };
    let (mut timing, effects, notes) = analyze(&a, &options);
    // the report's times are the file's
    for o in timing.onsets.iter_mut() {
        o.time_s += start;
    }
    if let Some(g) = timing.grid.as_mut() {
        g.origin_s += start;
    }
    let source = Source { input, start_s: start, seconds: a.seconds(), rate: a.rate, channels: a.ch.len() };
    let tool = format!("specscope {}", env!("CARGO_PKG_VERSION"));
    let r = Report { schema_version: 1, tool, source, timing, effects, notes };
    match &args.json {
        Some(p) if p.as_os_str() == "-" => {
            eprint!("{}", summary(&r));
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        json => {
            print!("{}", summary(&r));
            crate::write_json(json, &r)?;
        }
    }
    Ok(())
}

pub fn trust(c: &Confidence) -> String {
    let word = if c.score >= 0.7 {
        "good"
    } else if c.score >= 0.4 {
        "fair"
    } else {
        "low"
    };
    format!("[{word} {:.2}]", c.score)
}

/// the report for a terminal
pub fn summary(r: &Report) -> String {
    let mut s = String::new();
    let mut caveats: Vec<&String> = vec![];
    let (t, e) = (&r.timing, &r.effects);
    let _ = writeln!(s, "{}: {:.1} s, {} Hz x{}", r.source.input, r.source.seconds, r.source.rate, r.source.channels);
    let rise = t.median_rise_ms.map_or("-".into(), |v| format!("{v:.1} ms"));
    let _ = writeln!(s, "timing\n  onsets      {} (median rise {rise})", t.onset_count);
    if let Some(g) = &t.grid {
        let how = if matches!(g.tempo_source, TempoSource::Estimated) { "estimated" } else { "given" };
        let _ = writeln!(
            s,
            "  grid        {:.2} BPM ({how}), 1/{} beat: off by {:.1} ms mean, {:.1} p95, {:.1} max; {:.0} % early, {:.0} % late {}",
            g.bpm, g.division, g.mean_abs_ms, g.p95_abs_ms, g.max_abs_ms, g.early_share * 100.0, g.late_share * 100.0, trust(&g.confidence)
        );
        let bias = match g.origin {
            Origin::Given => format!("{:+.1} ms from the beat given; ", g.bias_ms),
            Origin::Fitted => String::new(),
        };
        let _ = writeln!(
            s,
            "  drift       {bias}{:+.1} ms/min against the grid (the onsets keep {:.3} BPM)",
            g.drift_ms_per_min, g.effective_bpm
        );
        caveats.extend(&g.confidence.caveats);
    }
    if let Some(f) = &t.reference {
        let _ = writeln!(
            s,
            "  reference   latency {:+.1} ms ({:+.1} .. {:+.1}), jitter {:.2} ms sd, {:.2} p95; drift {:+.2} ms/min; {} of {} matched, {} extra {}",
            f.latency_ms, f.min_latency_ms, f.max_latency_ms, f.jitter_sd_ms, f.jitter_p95_ms, f.drift_ms_per_min, f.matched, f.reference_events, f.extra, trust(&f.confidence)
        );
        caveats.extend(&f.confidence.caveats);
    }
    let _ = writeln!(s, "signs of effects (estimates, not proof)");
    let bands: Vec<String> = e
        .decay
        .bands
        .iter()
        .map(|b| match (b.rt60_like_s, b.late_to_early_db) {
            (Some(t), Some(l)) => format!("{} {t:.2} s (late/early {l:+.0} dB)", b.band),
            _ => format!("{} -", b.band),
        })
        .collect();
    let _ = writeln!(s, "  decay       60 dB in: {} {}", bands.join(", "), trust(&e.decay.confidence));
    let echoes: Vec<String> = e
        .echo
        .candidates
        .iter()
        .map(|c| {
            let sub = c.subdivision.as_ref().map_or(String::new(), |d| format!(", {} {:+.0} ms", d.name, d.error_ms));
            format!("{:.1} ms ({:.2}{sub}{})", c.delay_ms, c.strength, if c.likely_rhythm { ", rhythm?" } else { "" })
        })
        .collect();
    let echoes = if echoes.is_empty() { "none seen".into() } else { echoes.join("; ") };
    let _ = writeln!(s, "  echo        {echoes} {}", trust(&e.echo.confidence));
    let d = &e.dynamics;
    let verdict = match (d.likely_clipped, d.likely_limited) {
        (true, _) => "flat tops: clipped?",
        (_, true) => "held at a ceiling: limited?",
        _ => "no sign of clipping or limiting",
    };
    let _ = writeln!(
        s,
        "  dynamics    peak {:.1} dBFS, crest {:.1} dB ({:.1} in 50 ms); {:.1} % flat frames, {:.0} % at the ceiling; {verdict} {}",
        d.peak_dbfs, d.crest_db, d.frame_crest_db, d.flat_frame_ratio * 100.0, d.ceiling_frame_ratio * 100.0, trust(&d.confidence)
    );
    let m = &e.modulation;
    let moves: Vec<String> =
        [("pitch", &m.pitch), ("brightness", &m.centroid), ("bandwidth", &m.bandwidth), ("level", &m.level)]
            .iter()
            .filter_map(|(n, w)| w.as_ref().map(|w| (n, w)))
            .map(|(n, w)| {
                let notes = if w.near_note_rate { ", the notes?" } else { "" };
                format!("{n} {:.2} Hz +-{:.0} {}{notes}", w.rate_hz, w.depth, w.unit)
            })
            .collect();
    let moves = if moves.is_empty() { "no steady movement".into() } else { moves.join("; ") };
    let _ = writeln!(s, "  modulation  {moves} {}", trust(&m.confidence));
    for c in [&e.decay.confidence, &e.echo.confidence, &d.confidence, &m.confidence] {
        caveats.extend(&c.caveats);
    }
    let _ = writeln!(s, "keep in mind");
    for n in r.notes.iter().chain(caveats) {
        let _ = writeln!(s, "  - {n}");
    }
    s
}
