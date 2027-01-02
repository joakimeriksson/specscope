//! Standard MIDI files: written from notes (seconds) at a tempo, optionally on a grid; and their note starts read.

use crate::notes::Note;
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;

fn vlq(mut n: u32, out: &mut Vec<u8>) {
    let mut b = vec![(n & 0x7F) as u8];
    n >>= 7;
    while n > 0 {
        b.push(0x80 | (n & 0x7F) as u8);
        n >>= 7;
    }
    out.extend(b.iter().rev());
}

const TPQ: u32 = 480;

/// one track's events after its opening ones. `grid`: quantise to this many divisions a beat (4: sixteenths), 0: none
fn track(mut trk: Vec<u8>, notes: &[Note], bpm: f64, channel: u8, grid: u32) -> Vec<u8> {
    let tick = |s: f64| -> u32 {
        let t = s * bpm / 60.0 * TPQ as f64;
        if grid > 0 {
            let g = (TPQ / grid) as f64;
            ((t / g).round() * g) as u32
        } else {
            t.round() as u32
        }
    };
    let mut ev: Vec<(u32, u8, [u8; 3])> = vec![];
    for n in notes {
        let (a, mut b) = (tick(n.start), tick(n.end));
        if b <= a {
            b = a + if grid > 0 { TPQ / grid } else { 30 };
        }
        let k = n.midi.clamp(0, 127) as u8;
        ev.push((a, 1, [0x90 | channel, k, n.velocity.max(1)]));
        ev.push((b, 0, [0x80 | channel, k, 0]));
    }
    ev.sort();
    let mut last = 0;
    for (t, _, m) in ev {
        vlq(t - last, &mut trk);
        trk.extend_from_slice(&m);
        last = t;
    }
    trk.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
    trk
}

fn tempo(bpm: f64) -> Vec<u8> {
    let us = (60_000_000.0 / bpm).round() as u32;
    let mut t = vec![0x00, 0xFF, 0x51, 0x03];
    t.extend_from_slice(&us.to_be_bytes()[1..]);
    t
}

fn file(path: &Path, format: u8, tracks: &[Vec<u8>]) -> Result<()> {
    let mut f = b"MThd".to_vec();
    f.extend_from_slice(&6u32.to_be_bytes());
    f.extend_from_slice(&[0, format, 0, tracks.len() as u8]);
    f.extend_from_slice(&(TPQ as u16).to_be_bytes());
    for t in tracks {
        f.extend_from_slice(b"MTrk");
        f.extend_from_slice(&(t.len() as u32).to_be_bytes());
        f.extend(t);
    }
    std::fs::write(path, f)?;
    Ok(())
}

/// `grid`: quantise starts and ends to this many divisions a beat (4: sixteenths), 0: none
pub fn write(path: &Path, notes: &[Note], bpm: f64, channel: u8, grid: u32) -> Result<()> {
    file(path, 0, &[track(tempo(bpm), notes, bpm, channel, grid)])
}

/// a track an instrument, each with its name: (name, channel, notes)
pub fn write_tracks(path: &Path, tracks: &[(&str, u8, Vec<Note>)], bpm: f64) -> Result<()> {
    let mut first = tempo(bpm);
    first.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
    let mut all = vec![first];
    for (name, channel, notes) in tracks {
        let mut t = vec![0x00, 0xFF, 0x03, name.len() as u8];
        t.extend_from_slice(name.as_bytes());
        all.push(track(t, notes, bpm, *channel, 0));
    }
    file(path, 1, &all)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteOn {
    /// seconds from the file's start, by its tempo changes
    pub time: f64,
    /// 0..15
    pub channel: u8,
    pub key: u8,
}

/// the next `n` bytes, and on past them
fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    ensure!(b.len() >= n, "the MIDI file ends too early");
    let (a, rest) = b.split_at(n);
    *b = rest;
    Ok(a)
}

fn number(b: &mut &[u8]) -> Result<u32> {
    let mut v = 0;
    for _ in 0..4 {
        let c = take(b, 1)?[0];
        v = v << 7 | (c & 0x7F) as u32;
        if c & 0x80 == 0 {
            return Ok(v);
        }
    }
    bail!("a MIDI number of more than four bytes")
}

/// every note's start in a type 0 or 1 file, in order of time
pub fn read_onsets(path: &Path) -> Result<Vec<NoteOn>> {
    let b = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    parse_onsets(&b).with_context(|| format!("reading {}", path.display()))
}

fn parse_onsets(b: &[u8]) -> Result<Vec<NoteOn>> {
    let mut b = b;
    ensure!(take(&mut b, 4)? == b"MThd", "not a standard MIDI file");
    let n = u32::from_be_bytes(take(&mut b, 4)?.try_into()?) as usize;
    let h = take(&mut b, n)?;
    ensure!(h.len() >= 6, "a short MIDI header");
    ensure!(h[1] < 2, "a type 2 MIDI file (independent patterns) has no single timeline");
    let division = u16::from_be_bytes([h[4], h[5]]);
    let mut notes: Vec<(u64, u8, u8)> = vec![];
    let mut tempos: Vec<(u64, f64)> = vec![];
    while b.len() >= 8 {
        let id = take(&mut b, 4)?;
        let n = u32::from_be_bytes(take(&mut b, 4)?.try_into()?) as usize;
        let mut t = take(&mut b, n)?;
        if id != b"MTrk" {
            continue;
        }
        let (mut tick, mut status) = (0u64, 0u8);
        while !t.is_empty() {
            tick += number(&mut t)? as u64;
            if t.first().is_some_and(|c| c & 0x80 != 0) {
                status = take(&mut t, 1)?[0];
            }
            match status {
                0xFF => {
                    let kind = take(&mut t, 1)?[0];
                    let n = number(&mut t)? as usize;
                    let d = take(&mut t, n)?;
                    if kind == 0x51 && n == 3 {
                        tempos.push((tick, u32::from_be_bytes([0, d[0], d[1], d[2]]) as f64 / 1e6));
                    }
                    status = 0; // (running status does not go on past it)
                }
                0xF0 | 0xF7 => {
                    let n = number(&mut t)? as usize;
                    take(&mut t, n)?;
                    status = 0;
                }
                0x80..=0xEF => {
                    let d = take(&mut t, if matches!(status >> 4, 0xC | 0xD) { 1 } else { 2 })?;
                    if status >> 4 == 9 && d[1] > 0 {
                        notes.push((tick, status & 15, d[0]));
                    }
                }
                _ => bail!("a broken MIDI event (status {status:#04x})"),
            }
        }
    }
    notes.sort();
    tempos.sort_by_key(|t| t.0);
    if division & 0x8000 != 0 {
        // frames a second and ticks a frame: no tempo in it
        let fps = match (division >> 8) as i8 {
            -29 => 30000.0 / 1001.0,
            f => -(f as f64),
        };
        let per_s = fps * (division & 0xFF) as f64;
        ensure!(per_s > 0.0, "a MIDI file without ticks");
        return Ok(notes.iter().map(|&(t, channel, key)| NoteOn { time: t as f64 / per_s, channel, key }).collect());
    }
    ensure!(division > 0, "a MIDI file without ticks");
    let (mut at, mut time, mut beat, mut k) = (0u64, 0f64, 0.5f64, 0);
    let mut out = vec![];
    for (tick, channel, key) in notes {
        while k < tempos.len() && tempos[k].0 <= tick {
            time += (tempos[k].0 - at) as f64 * beat / division as f64;
            (at, beat) = tempos[k];
            k += 1;
        }
        out.push(NoteOn { time: time + (tick - at) as f64 * beat / division as f64, channel, key });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(division: u16, track: &[u8]) -> Vec<u8> {
        let mut f = b"MThd\0\0\0\x06\0\0\0\x01".to_vec();
        f.extend(division.to_be_bytes());
        f.extend(b"MTrk");
        f.extend((track.len() as u32).to_be_bytes());
        f.extend(track);
        f
    }

    #[test]
    fn note_starts_follow_tempo_changes_and_running_status() {
        // 120 BPM: a note at 0, its end (velocity 0) a beat later; there the tempo halves; a note a beat after that
        let t =
            [0, 0x90, 60, 100, 0x60, 60, 0, 0, 0xFF, 0x51, 3, 0x0F, 0x42, 0x40, 0x60, 0x91, 62, 90, 0, 0xFF, 0x2F, 0];
        let n = parse_onsets(&file(96, &t)).unwrap();
        assert_eq!(n.len(), 2);
        assert_eq!((n[0].time, n[0].channel, n[0].key), (0.0, 0, 60));
        assert!((n[1].time - 1.5).abs() < 1e-9, "{}", n[1].time);
        assert_eq!(n[1].channel, 1);
    }

    #[test]
    fn a_broken_file_is_an_error() {
        let whole = file(96, &[0, 0x90, 60, 100]);
        for n in 0..whole.len() {
            assert!(parse_onsets(&whole[..n]).map_or(true, |v| v.is_empty()), "cut at {n}");
        }
        assert!(parse_onsets(&file(0, &[0, 0x90, 60, 100])).is_err());
        assert!(parse_onsets(&file(96, &[0, 60, 100])).is_err());
    }
}
