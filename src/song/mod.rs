//! A whole song taken apart: its instruments, and what each of them plays.

mod archive;
mod chords;
pub mod drums;
pub mod voice;
pub mod whole;

use crate::{features::note_name, midi, notes::Note, open, write_json, RawFmt};
use anyhow::Result;
use clap::{Args, ValueEnum};
use std::path::PathBuf;

#[derive(Clone, Copy, ValueEnum, PartialEq)]
pub enum Kind {
    /// one note at a time: a bass, a lead
    Voice,
    Drums,
    /// several notes at a time
    Chords,
}

#[derive(Args)]
pub struct Part {
    /// FILE or FILE:START:END
    input: String,
    #[arg(long, value_enum, default_value = "voice")]
    kind: Kind,
    /// The voice's lowest pitch, Hz
    #[arg(long, default_value_t = 38.0)]
    fmin: f64,
    /// The voice's highest pitch, Hz
    #[arg(long, default_value_t = 1000.0)]
    fmax: f64,
    /// The notes as JSON
    #[arg(long)]
    json: Option<PathBuf>,
    /// The notes as a standard MIDI file
    #[arg(long)]
    midi: Option<PathBuf>,
    /// The MIDI file's tempo
    #[arg(long, default_value_t = 120.0)]
    bpm: f64,
    #[command(flatten)]
    raw: RawFmt,
}

pub fn part(args: Part) -> Result<()> {
    anyhow::ensure!((20.0..=400.0).contains(&args.bpm), "invalid tempo");
    let (a, start, _) = open(&args.input, &args.raw)?;
    anyhow::ensure!(a.rate >= 16000, "part needs at least 16 kHz audio");
    anyhow::ensure!(
        args.fmin >= 20.0 && args.fmin < args.fmax && args.fmax < a.rate as f64 / 2.,
        "invalid pitch range"
    );
    let x = a.mono();
    let mut plain: Vec<Note> = vec![];
    let note = |start: f64, end: f64, midi: i32, name: String, velocity: u8| Note { start, end, midi, name, velocity };
    if args.kind == Kind::Drums {
        let mut h = drums::hits(&x, a.rate);
        for h in &mut h {
            h.start += start;
            println!("{:9.3}  {:10} vel {:3}", h.start, h.drum.name(), h.velocity);
            plain.push(note(h.start, h.start + 0.05, h.midi, h.drum.name().into(), h.velocity));
        }
        write_json(&args.json, &h)?;
    } else if args.kind == Kind::Chords {
        for n in chords::notes(&x, a.rate) {
            let n = note(n.start + start, n.end + start, n.midi, note_name(n.midi), n.velocity());
            println!("{:9.3} {:9.3}  {:4} {:3}  vel {:3}", n.start, n.end, n.name, n.midi, n.velocity);
            plain.push(n);
        }
        write_json(&args.json, &plain)?;
    } else {
        let mut n = voice::notes(&x, a.rate, args.fmin, args.fmax);
        for n in &mut n {
            n.start += start;
            n.end += start;
            let slide = if n.slide { "  slide" } else { "" };
            println!("{:9.3} {:9.3}  {:4} {:3}  vel {:3}{slide}", n.start, n.end, n.name, n.midi, n.velocity);
            plain.push(note(n.start, n.end, n.midi, n.name.clone(), n.velocity));
        }
        write_json(&args.json, &n)?;
    }
    eprintln!("{} notes", plain.len());
    if let Some(p) = &args.midi {
        midi::write(p, &plain, args.bpm, if args.kind == Kind::Drums { 9 } else { 0 }, 0)?;
    }
    Ok(())
}
