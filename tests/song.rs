//! `song` and `part` on a little song whose notes are known, its instruments given apart (no network needed).
use std::f64::consts::TAU;
use std::{fs, path::Path, process::Command};

const RATE: u32 = 44100;
const BPM: f64 = 120.0;
const STEP: f64 = 15.0 / BPM;
const BARS: usize = 8;

fn save(path: &Path, x: &[f64]) {
    let spec =
        hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    x.iter().for_each(|v| w.write_sample((v.clamp(-1.0, 1.0) * 32000.0) as i16).unwrap());
    w.finalize().unwrap();
}

/// (step, steps long, key, slid into) a bar; `off`: the instrument's tuning in keys
fn bass(line: &[(usize, f64, f64, bool)], off: f64) -> Vec<f64> {
    let fs = RATE as f64;
    let mut x = vec![0.0; (BARS as f64 * 16.0 * STEP * fs) as usize];
    let (mut phase, mut key) = (0.0, 0.0);
    for bar in 0..BARS {
        for &(at, long, goal, slide) in line {
            let from = ((bar * 16 + at) as f64 * STEP * fs) as usize;
            let n = (long * STEP * fs) as usize;
            for i in 0..n {
                key = if slide { goal + (key - goal) * (-1.0 / (0.02 * fs)).exp() } else { goal };
                phase += 440.0 * 2f64.powf((key + off - 69.0) / 12.0) / fs;
                let t = i as f64 / fs;
                let env = (if slide { 1.0 } else { (t / 0.002).min(1.0) }) * ((n - i) as f64 / fs / 0.004).min(1.0);
                // ten harmonics, falling: a soft saw
                let saw: f64 = (1..=10).map(|h| (TAU * phase * h as f64).sin() / h as f64).sum();
                x[from + i] = 0.3 * env * saw;
            }
        }
    }
    x
}

fn drums() -> Vec<f64> {
    let fs = RATE as f64;
    let mut x = vec![0.0; (BARS as f64 * 16.0 * STEP * fs) as usize];
    let mut seed = 1u32;
    let mut noise = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f64 / 2f64.powi(31) - 1.0
    };
    for s in 0..BARS * 16 {
        let from = (s as f64 * STEP * fs) as usize;
        let n = (STEP * fs) as usize;
        let (mut last, mut before) = (0.0, 0.0);
        for i in 0..n {
            let t = i as f64 / fs;
            let v = noise();
            // (the second difference: only the top is left)
            let air = v - 2.0 * last + before;
            (before, last) = (last, v);
            if s % 4 == 0 {
                x[from + i] += 0.7 * (-t / 0.05).exp() * (TAU * (50.0 * t + 1.2 * (1.0 - (-t / 0.02).exp()))).sin();
            }
            if s % 8 == 4 {
                x[from + i] += (-t / 0.04).exp() * (0.25 * v + 0.3 * (TAU * 190.0 * t).sin());
            }
            if s % 4 == 2 {
                x[from + i] += 0.06 * (-t / 0.012).exp() * air;
            }
        }
    }
    x
}

fn specscope(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_specscope")).args(args).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

fn fresh(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("specscope-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir(&d).unwrap();
    d
}

const LINE: [(usize, f64, f64, bool); 5] =
    [(0, 1.5, 33.0, false), (2, 1.5, 33.0, false), (4, 2.0, 45.0, false), (6, 2.0, 40.0, true), (10, 3.0, 31.0, false)];

#[test]
fn a_song_comes_apart() {
    let d = fresh("song");
    let (b, k) = (bass(&LINE, 0.0), drums());
    save(&d.join("bass.wav"), &b);
    save(&d.join("drums.wav"), &k);
    save(&d.join("all.wav"), &b.iter().zip(&k).map(|(a, b)| a + b).collect::<Vec<_>>());
    let at = |n: &str| d.join(n).to_str().unwrap().to_string();
    specscope(&["song", &at("all.wav"), "-o", &at("out"), "--stems", d.to_str().unwrap()]);
    let r: serde_json::Value = serde_json::from_slice(&fs::read(d.join("out/song.json")).unwrap()).unwrap();
    assert!((r["bpm"].as_f64().unwrap() - BPM).abs() < 0.3, "{}", r["bpm"]);
    let part = |n: &str| r["parts"].as_array().unwrap().iter().find(|p| p["name"] == n).unwrap().clone();
    let most = |p: &serde_json::Value| {
        let all = p["patterns"].as_array().unwrap();
        all.iter().max_by_key(|q| q["times"].as_u64()).unwrap().clone()
    };
    let line = most(&part("bass"));
    assert!(line["times"].as_u64().unwrap() >= BARS as u64 - 2, "{line}");
    let text = line["steps"][0].as_str().unwrap().replace('^', "");
    let want: Vec<_> = text.split(' ').filter(|c| *c != "." && *c != "-").collect();
    assert_eq!(want, ["A1", "A1", "A2", "E2/", "G1"], "{text}");
    let beat = most(&part("drums"))["steps"].to_string();
    assert!(beat.contains("x...x...x...x...") && beat.contains("....x.......x..."), "{beat}");
    // nothing here plays chords
    assert!(r["chords"].as_array().unwrap().iter().all(|c| c[0] == "-" && c[1] == "-"));
    let midi = fs::read(d.join("out/song.mid")).unwrap();
    assert_eq!(midi[9], 1, "a track an instrument");
    assert_eq!(midi.windows(4).filter(|w| w == b"MTrk").count(), 3);
    assert!(d.join("out/index.html").exists() && d.join("out/song.png").exists());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_detuned_bass_keeps_its_notes() {
    let d = fresh("tuning");
    for (i, off) in [-0.45, 0.45].iter().enumerate() {
        let f = d.join(format!("{i}.wav"));
        save(&f, &bass(&LINE, *off));
        let out = specscope(&["part", f.to_str().unwrap()]);
        let keys: Vec<&str> = out.lines().filter_map(|l| l.split_whitespace().nth(3)).collect();
        // within half a key it is the same line; no note is found twice
        assert_eq!(keys.len(), 5 * BARS, "{off}: {out}");
        assert_eq!(keys[..5], ["33", "33", "45", "40", "31"], "{off}: {out}");
    }
    fs::remove_dir_all(d).unwrap();
}
