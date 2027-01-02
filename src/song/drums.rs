//! What a drum track strikes. Several can sound at once and a quiet hat hides behind a kick, so strikes are looked for
//! in each band on its own, and each is then asked which bands rose, how loud against the track's loudest, and how long
//! the top rings. Written against drum machines: toms, bells and rims are not told from their neighbours.

use crate::diagnostics::stats::quantile;
use crate::stft::stft;
use serde::Serialize;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Drum {
    Kick,
    Snare,
    ClosedHat,
    OpenHat,
    Crash,
}

impl Drum {
    pub const ALL: [Drum; 5] = [Drum::Kick, Drum::Snare, Drum::ClosedHat, Drum::OpenHat, Drum::Crash];
    /// General MIDI's key
    pub fn key(self) -> i32 {
        match self {
            Drum::Kick => 36,
            Drum::Snare => 38,
            Drum::ClosedHat => 42,
            Drum::OpenHat => 46,
            Drum::Crash => 49,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Drum::Kick => "kick",
            Drum::Snare => "snare/clap",
            Drum::ClosedHat => "closed hat",
            Drum::OpenHat => "open hat",
            Drum::Crash => "crash",
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Hit {
    pub start: f64,
    pub drum: Drum,
    pub midi: i32,
    pub velocity: u8,
}

const HOP: usize = 128;
const BANDS: [(f64, f64); 6] =
    [(35.0, 120.0), (120.0, 300.0), (300.0, 1000.0), (1000.0, 3500.0), (3500.0, 7000.0), (7500.0, 15000.0)];
const SUB: usize = 0;
const LOW: usize = 1;
const BODY: usize = 2;
const MID: usize = 3;
const NOISE: usize = 4;
const AIR: usize = 5;

pub fn hits(x: &[f32], rate: u32) -> Vec<Hit> {
    let pad = vec![0f32; 2048];
    let x: Vec<f32> = pad.iter().chain(x).chain(&pad).copied().collect();
    let s = stft(&x, rate, 1024, HOP);
    let dt = HOP as f64 / rate as f64;
    let frames = |seconds: f64| ((seconds / dt).round() as usize).max(1);
    let e: Vec<Vec<f64>> =
        BANDS.iter().map(|&(a, b)| s.band_db(a, b).iter().map(|&v| v as f64).collect::<Vec<_>>()).collect();
    let n = e[0].len();
    let top: Vec<f64> = e.iter().map(|b| quantile(b, 0.99)).collect();
    let (ahead, back, gap) = (frames(0.04), frames(0.026), frames(0.009));
    let peak = |b: usize, i: usize| e[b][i..(i + ahead).min(n)].iter().copied().fold(-200.0, f64::max);
    // from the loudest just before; clear of the window's own reach
    let rise = |b: usize, i: usize| {
        peak(b, i) - e[b][i.saturating_sub(back)..i.saturating_sub(gap).max(1)].iter().copied().fold(-100.0, f64::max)
    };
    // a strike: where a band climbs fastest, if it gets somewhere
    let near = frames(0.03);
    let mut at: Vec<(usize, f64)> = vec![];
    for b in [SUB, LOW, MID, NOISE, AIR] {
        let climb: Vec<f64> = (0..n).map(|i| e[b][(i + 3).min(n - 1)] - e[b][i.saturating_sub(3)]).collect();
        for i in gap + 1..n.saturating_sub(1) {
            let w = &climb[i.saturating_sub(near)..(i + near).min(n)];
            if climb[i] > 6.0 && w.iter().all(|&v| v <= climb[i]) && rise(b, i) > 6.0 && peak(b, i) > top[b] - 26.0 {
                at.push((i, climb[i]));
            }
        }
    }
    at.sort_by_key(|a| a.0);
    let mut on: Vec<(usize, f64)> = vec![];
    for a in at {
        match on.last() {
            // (the first band to move has the time: a kick's low end would hide in its own beginning)
            Some(l) if a.0 - l.0 < near => {}
            _ => on.push(a),
        }
    }
    let mut out = vec![];
    for (k, &(i, _)) in on.iter().enumerate() {
        let i = i.saturating_sub(2);
        let lev: Vec<f64> = (0..6).map(|b| peak(b, i) - top[b]).collect();
        let up: Vec<f64> = (0..6).map(|b| rise(b, i)).collect();
        let end = on.get(k + 1).map_or(n, |o| o.0.saturating_sub(3)).max(i + 1);
        let p = (i..(i + ahead).min(n)).max_by(|&a, &b| e[AIR][a].total_cmp(&e[AIR][b])).unwrap_or(i);
        // (cut short by the next strike: as long as it was heard)
        let rings = ((p..end.max(p + 1)).find(|&q| q >= n || e[AIR][q] < e[AIR][p] - 15.0).unwrap_or(end.max(p)) - p)
            as f64
            * dt;
        let start = (s.frame_time(i) - pad.len() as f64 / rate as f64 + 0.005).max(0.0);
        let mut add = |drum: Drum, level: f64| {
            let velocity = (127.0 * 10f64.powf(level / 40.0)).clamp(1.0, 127.0) as u8;
            out.push(Hit { start, drum, midi: drum.key(), velocity });
        };
        let kick = up[SUB] > 12.0 && lev[SUB] > -12.0;
        if kick {
            add(Drum::Kick, lev[SUB]);
        }
        let snare = up[MID] > 9.0
            && up[NOISE].max(up[BODY]) > 9.0
            && if kick {
                lev[MID] > -8.0 || (lev[MID] + lev[NOISE] > -19.0 && lev[NOISE] >= lev[AIR])
            } else {
                lev[BODY] > -15.0 || (lev[BODY] > -22.0 && rings < 0.015)
            };
        if snare {
            add(Drum::Snare, lev[MID].max(lev[NOISE]));
        }
        let hat = if snare { up[AIR] > 15.0 && lev[AIR] > -6.0 } else { up[AIR] > 5.0 && lev[AIR] > -22.0 };
        if hat {
            let drum = match rings {
                r if r > 0.33 => Drum::Crash,
                r if r > if snare { 0.15 } else { 0.085 } => Drum::OpenHat,
                _ => Drum::ClosedHat,
            };
            add(drum, lev[AIR]);
        }
    }
    out
}
