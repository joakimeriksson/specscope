//! A type-0 standard MIDI file from notes (seconds), at a tempo; optionally on a grid.

use crate::notes::Note;
use anyhow::Result;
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

/// `grid`: quantise starts and ends to this many divisions a beat (4: sixteenths), 0: none
pub fn write(path: &Path, notes: &[Note], bpm: f64, channel: u8, grid: u32) -> Result<()> {
    let tpq = 480u32;
    let tick = |s: f64| -> u32 {
        let t = s * bpm / 60.0 * tpq as f64;
        if grid > 0 {
            let g = (tpq / grid) as f64;
            ((t / g).round() * g) as u32
        } else {
            t.round() as u32
        }
    };
    let mut ev: Vec<(u32, u8, [u8; 3])> = vec![];
    for n in notes {
        let (a, mut b) = (tick(n.start), tick(n.end));
        if b <= a {
            b = a + if grid > 0 { tpq / grid } else { 30 };
        }
        let k = n.midi.clamp(0, 127) as u8;
        ev.push((a, 1, [0x90 | channel, k, n.velocity.max(1)]));
        ev.push((b, 0, [0x80 | channel, k, 0]));
    }
    ev.sort();
    let mut trk = vec![0x00, 0xFF, 0x51, 0x03];
    let us = (60_000_000.0 / bpm).round() as u32;
    trk.extend_from_slice(&us.to_be_bytes()[1..]);
    let mut last = 0;
    for (t, _, m) in ev {
        vlq(t - last, &mut trk);
        trk.extend_from_slice(&m);
        last = t;
    }
    trk.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
    let mut f = b"MThd".to_vec();
    f.extend_from_slice(&6u32.to_be_bytes());
    f.extend_from_slice(&[0, 0, 0, 1]);
    f.extend_from_slice(&(tpq as u16).to_be_bytes());
    f.extend_from_slice(b"MTrk");
    f.extend_from_slice(&(trk.len() as u32).to_be_bytes());
    f.extend(trk);
    std::fs::write(path, f)?;
    Ok(())
}
