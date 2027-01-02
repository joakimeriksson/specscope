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
    // (a kick's low end can come well after its click)
    let slow = frames(0.065);
    let peak = |b: usize, i: usize| {
        e[b][i..(i + if b == SUB { slow } else { ahead }).min(n)].iter().copied().fold(-200.0, f64::max)
    };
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
    let mut kicked = None;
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
        let again = kicked.is_some_and(|q| i - q < slow);
        if kick && !again {
            kicked = Some(i);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// a kick whose low end swells after its click is one kick, in the click's place
    #[test]
    fn a_slow_kick_is_one_kick() {
        let rate = 44100;
        let mut x = vec![0f32; rate * 4];
        let mut seed = 1u32;
        for beat in 0..8 {
            let from = rate / 4 + beat * rate * 2 / 5;
            for i in 0..rate / 4 {
                let t = i as f32 / rate as f32;
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = seed as f32 / 2f32.powi(31) - 1.0;
                let swell = ((t - 0.022) / 0.015).clamp(0.0, 1.0) * (-t / 0.09).exp();
                x[from + i] =
                    0.12 * noise * (-t / 0.004).exp() + 0.8 * swell * (std::f32::consts::TAU * 50.0 * t).sin();
            }
        }
        let kicks: Vec<f64> =
            hits(&x, rate as u32).into_iter().filter(|h| h.drum == Drum::Kick).map(|h| h.start).collect();
        assert_eq!(kicks.len(), 8, "{kicks:?}");
        for (i, t) in kicks.iter().enumerate() {
            assert!((t - 0.25 - i as f64 * 0.4).abs() < 0.03, "{kicks:?}");
        }
    }
}
