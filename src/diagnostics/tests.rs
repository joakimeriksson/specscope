//! Synthetic signals with a known answer: what should rise rises, and the clean version stays clean.

use super::*;
use std::f64::consts::TAU;

const RATE: u32 = 16000;

fn audio(x: Vec<f32>) -> Audio {
    Audio { rate: RATE, ch: vec![x] }
}
fn silence(s: f64) -> Vec<f32> {
    vec![0.0; (s * RATE as f64) as usize]
}
fn at(t: f64) -> usize {
    (t * RATE as f64).round() as usize
}
/// repeatable noise, -1..1
fn noise(n: usize, seed: u64) -> Vec<f32> {
    let mut s = seed * 2 + 1;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            ((s >> 40) as f64 / (1u64 << 23) as f64 - 1.0) as f32
        })
        .collect()
}
/// noise from each time, falling 60 dB in `rt` seconds, `len` seconds of it
fn bursts(x: &mut [f32], times: &[f64], rt: f64, len: f64, gain: f32) {
    for (k, &t) in times.iter().enumerate() {
        for (i, v) in noise(at(len), k as u64 + 1).iter().enumerate() {
            if let Some(o) = x.get_mut(at(t) + i) {
                *o += gain * v * 10f32.powf(-3.0 * i as f32 / RATE as f32 / rt as f32);
            }
        }
    }
}
fn sine(hz: f64, s: f64, gain: f64) -> Vec<f32> {
    (0..at(s)).map(|i| (gain * (TAU * hz * i as f64 / RATE as f64).sin()) as f32).collect()
}
fn run(x: Vec<f32>, o: Options) -> (Timing, Effects) {
    let (t, e, _) = analyze(&audio(x), &o);
    (t, e)
}
/// times that no single interval repeats in
const UNEVEN: [f64; 10] = [0.3, 0.72, 1.31, 1.66, 2.4, 2.93, 3.77, 4.2, 5.01, 5.56];

#[test]
fn onsets_are_found_where_they_are() {
    let mut x = silence(6.5);
    bursts(&mut x, &UNEVEN, 0.1, 0.1, 0.5);
    let on = timing::onsets(&x, RATE);
    assert_eq!(on.len(), UNEVEN.len(), "{on:?}");
    for (o, t) in on.iter().zip(UNEVEN) {
        assert!((o.time_s - t).abs() < 0.002, "{} for {t}", o.time_s);
    }
    // a sound the file begins with counts; silence and steady noise have none
    let mut first = silence(1.0);
    bursts(&mut first, &[0.0], 0.1, 0.1, 0.5);
    assert_eq!(timing::onsets(&first, RATE).len(), 1);
    assert!(timing::onsets(&silence(1.0), RATE).is_empty());
    assert!(timing::onsets(&noise(at(3.0), 9), RATE).len() <= 1);
}

#[test]
fn a_slow_attack_rises_slower() {
    let note = |attack: f64| {
        let mut x = silence(0.2);
        x.extend(sine(440.0, 0.6, 0.5).iter().enumerate().map(|(i, v)| v * (i as f32 / at(attack) as f32).min(1.0)));
        let on = timing::onsets(&x, RATE);
        assert_eq!(on.len(), 1, "{on:?}");
        on[0].rise_ms.unwrap()
    };
    let (fast, slow) = (note(0.002), note(0.08));
    assert!(fast < 8.0 && slow > 40.0, "{fast} {slow}");
}

#[test]
fn a_shifted_pulse_train_shows_its_latency_and_jitter() {
    let train = |wobble: f64| {
        let mut x = silence(6.5);
        for (i, t) in UNEVEN.iter().enumerate() {
            x[at(t + 0.023 + if i % 2 == 0 { wobble } else { -wobble })] = 0.9;
        }
        let o = Options { reference: Some(UNEVEN.to_vec()), ..Default::default() };
        run(x, o).0.reference.unwrap()
    };
    let (even, rough) = (train(0.0), train(0.004));
    assert_eq!((even.matched, even.missed, even.extra), (10, 0, 0));
    assert!((even.latency_ms - 23.0).abs() < 1.0, "{}", even.latency_ms);
    assert!(even.jitter_sd_ms < 0.5 && rough.jitter_sd_ms > 2.0, "{} {}", even.jitter_sd_ms, rough.jitter_sd_ms);
    assert!(even.confidence.score > 0.6);
}

#[test]
fn an_early_or_slowly_running_recording_shows_it() {
    let times: Vec<f64> = (0..6).flat_map(|k| UNEVEN.map(|t| t + k as f64 * 6.0)).collect();
    let mut x = silence(37.0);
    for t in &times {
        x[at(t * 1.0005 - 0.04)] = 0.9;
    }
    let r = run(x, Options { reference: Some(times), ..Default::default() }).0.reference.unwrap();
    assert!(r.matched >= 55, "{r:?}");
    assert!(r.latency_ms < -20.0);
    assert!((r.drift_ppm - 500.0).abs() < 60.0, "{}", r.drift_ppm);
}

#[test]
fn an_even_pulse_is_called_ambiguous() {
    let times: Vec<f64> = (0..20).map(|i| 0.5 + 0.25 * i as f64).collect();
    let mut x = silence(6.0);
    times.iter().for_each(|t| x[at(t + 0.01)] = 0.9);
    let r = run(x, Options { reference: Some(times), ..Default::default() }).0.reference.unwrap();
    assert!((r.latency_ms - 10.0).abs() < 1.5, "{}", r.latency_ms);
    assert!(r.next_best_lag > 0.8 && r.confidence.caveats.len() > 1);
}

#[test]
fn grid_deviation_bias_and_drift() {
    let play = |late: f64, swing: f64, slow: f64| {
        let mut x = silence(17.0);
        for i in 0..64 {
            x[at(0.5 + (i as f64 * 0.25 + late + if i % 2 == 1 { swing } else { 0.0 }) * slow)] = 0.9;
        }
        let o = Options { bpm: Some(120.0), division: 2, beat_at: Some(0.5), ..Default::default() };
        run(x, o).0.grid.unwrap()
    };
    let (tight, late, uneven, slow) =
        (play(0.0, 0.0, 1.0), play(0.012, 0.0, 1.0), play(0.0, 0.02, 1.0), play(0.0, 0.0, 1.002));
    assert!(tight.bias_ms.abs() < 1.0 && tight.p95_abs_ms < 1.0, "{tight:?}");
    assert!((late.bias_ms - 12.0).abs() < 1.5, "{}", late.bias_ms);
    assert!(uneven.mean_abs_ms > tight.mean_abs_ms + 4.0);
    assert!(uneven.off_beat_minus_on_beat_ms.unwrap() > 12.0, "{uneven:?}");
    assert!(slow.drift_ms_per_min > 60.0 && slow.effective_bpm < 119.9, "{slow:?}");
}

#[test]
fn the_tempo_is_estimated_when_not_given() {
    let times: Vec<f64> = (0..32).map(|i| 0.5 + 0.5 * i as f64).collect();
    let mut x = silence(17.0);
    bursts(&mut x, &times, 0.1, 0.1, 0.6);
    let g = run(x, Options::default()).0.grid.unwrap();
    assert!((g.bpm - 120.0).abs() < 0.2, "{}", g.bpm);
    assert!(matches!(g.tempo_source, TempoSource::Estimated));
}

#[test]
fn an_impulse_with_an_echo_shows_the_delay() {
    let with = |gain: f32| {
        let mut x = silence(3.0);
        for t in [0.2, 1.43] {
            x[at(t)] = 0.8;
            x[at(t + 0.375)] += 0.8 * gain;
        }
        run(x, Options { bpm: Some(120.0), ..Default::default() }).1.echo
    };
    let e = with(0.5);
    let c = &e.candidates[0];
    assert!((c.delay_ms - 375.0).abs() < 1.0, "{e:?}");
    assert!(!c.likely_rhythm && c.repeat_level_db.unwrap() < -4.0, "{c:?}");
    assert_eq!(c.subdivision.as_ref().unwrap().name, "dotted 1/8");
    let at_375 = |e: &Echo| e.candidates.iter().any(|c| (c.delay_ms - 375.0).abs() < 2.0);
    assert!(!at_375(&with(0.0)));
}

#[test]
fn an_echo_on_noise_bursts_shows_and_equal_repeats_are_called_rhythm() {
    let mut dry = silence(6.5);
    bursts(&mut dry, &UNEVEN, 0.15, 0.2, 0.5);
    let mut wet = dry.clone();
    (at(0.21)..wet.len()).for_each(|i| wet[i] += 0.5 * dry[i - at(0.21)]);
    let near = |e: &Echo| e.candidates.iter().any(|c| (c.delay_ms - 210.0).abs() < 2.0);
    let (d, w) = (run(dry, Options::default()).1.echo, run(wet, Options::default()).1.echo);
    assert!(near(&w) && !near(&d), "{w:?} {d:?}");
    let mut beat = silence(6.0);
    for i in 0..10 {
        beat[at(0.3 + 0.5 * i as f64)] = 0.8;
    }
    let e = run(beat, Options::default()).1.echo;
    assert!(!e.candidates.is_empty() && e.candidates.iter().all(|c| c.likely_rhythm), "{e:?}");
}

#[test]
fn a_longer_tail_reads_longer() {
    let tail = |rt: f64| {
        let mut x = silence(6.0);
        bursts(&mut x, &[0.2, 2.1, 4.0], rt, 1.8, 0.5);
        run(x, Options::default()).1.decay
    };
    let (short, long) = (tail(0.3), tail(1.5));
    let mid = |d: &Decay| (d.bands[1].rt60_like_s.unwrap(), d.bands[1].late_to_early_db.unwrap());
    let ((a, la), (b, lb)) = (mid(&short), mid(&long));
    assert!((0.15..0.5).contains(&a) && (1.0..2.2).contains(&b), "{a} {b}");
    assert!(lb > la + 3.0, "{la} {lb}");
    assert!(run(sine(300.0, 2.0, 0.5), Options::default()).1.decay.bands[1].rt60_like_s.is_none());
}

#[test]
fn a_clipped_sine_is_flat_and_a_clean_one_is_not() {
    for hz in [45.0, 440.0] {
        let clean = run(sine(hz, 1.0, 0.8), Options::default()).1.dynamics;
        let hot = sine(hz, 1.0, 2.4).iter().map(|v| v.clamp(-0.8, 0.8)).collect();
        let hot = run(hot, Options::default()).1.dynamics;
        assert!(!clean.likely_clipped && hot.likely_clipped, "{hz}: {clean:?} {hot:?}");
        assert!(hot.crest_db < clean.crest_db - 1.0 && hot.flat_frame_ratio > 0.5);
    }
}

#[test]
fn a_limited_part_is_held_at_its_ceiling() {
    let times: Vec<f64> = (0..20).map(|i| 0.1 + 0.3 * i as f64).collect();
    let mut x = silence(6.2);
    bursts(&mut x, &times, 0.8, 0.3, 0.9);
    // a crude limiter: each 5 ms turned down to 0.3
    let held: Vec<f32> = x
        .chunks(at(0.005))
        .flat_map(|c| {
            let p = c.iter().fold(0f32, |m, v| m.max(v.abs()));
            c.iter().map(move |v| v * (0.3 / p.max(0.02)).min(3.0)).collect::<Vec<_>>()
        })
        .collect();
    let (a, b) = (run(x, Options::default()).1.dynamics, run(held, Options::default()).1.dynamics);
    assert!(b.ceiling_frame_ratio > a.ceiling_frame_ratio + 0.3 && b.crest_db < a.crest_db, "{a:?} {b:?}");
    assert!(!a.likely_limited);
}

#[test]
fn vibrato_and_a_moving_filter_show_their_rates() {
    let tone = |cents: f64, bright: f64| -> Vec<f32> {
        let mut ph = 0.0;
        (0..at(3.0))
            .map(|i| {
                let t = i as f64 / RATE as f64;
                ph += 220.0 * 2f64.powf(cents / 1200.0 * (TAU * 5.5 * t).sin()) / RATE as f64;
                let b = 0.3 * (1.0 + bright * (TAU * 2.0 * t).sin());
                (0.4 * (TAU * ph).sin() + b * (TAU * 5.0 * ph).sin()) as f32
            })
            .collect()
    };
    let m = |c, b| run(tone(c, b), Options::default()).1.modulation;
    let (still, vibrato, filter) = (m(0.0, 0.0), m(30.0, 0.0), m(0.0, 0.8));
    assert!(still.pitch.is_none() && still.centroid.is_none(), "{still:?}");
    let p = vibrato.pitch.unwrap();
    assert!((p.rate_hz - 5.5).abs() < 0.3 && p.depth > 15.0 && p.depth < 45.0, "{p:?}");
    let c = filter.centroid.unwrap();
    assert!((c.rate_hz - 2.0).abs() < 0.2 && filter.pitch.is_none(), "{c:?} {:?}", filter.pitch);
}

#[test]
fn odd_inputs_give_a_report_and_plain_numbers() {
    let mut inputs: Vec<Audio> = vec![audio(silence(1.0)), audio(silence(0.06)), audio(vec![1.0; 4000])];
    inputs.push(Audio { rate: 96000, ch: vec![noise(20000, 3), vec![0.0; 20000]] });
    for a in inputs {
        let o = Options { reference: Some(vec![0.1]), bpm: Some(120.0), ..Default::default() };
        let (timing, effects, notes) = analyze(&a, &o);
        let source =
            Source { input: "x".into(), start_s: 0.0, seconds: a.seconds(), rate: a.rate, channels: a.ch.len() };
        let r = Report { schema_version: 1, tool: "t".into(), source, timing, effects, notes };
        let s = summary(&r);
        assert!(!s.contains("NaN") && !s.contains("inf"), "{s}");
        assert!(serde_json::to_value(&r).unwrap()["effects"]["dynamics"]["crest_db"].is_number());
    }
}
