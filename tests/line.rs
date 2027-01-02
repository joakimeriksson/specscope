use std::{f64::consts::TAU, fs, path::Path, process::Command};

/// Eight bars of a two-bar riff at 120 BPM after `lead` seconds: (step, length, MIDI note) a note, ten harmonics through
/// a filter that closes from `open` Hz over the note
fn write(path: &Path, lead: f64, riff: &[(f64, f64, f64)], open: f64) {
    let (rate, step) = (44100.0, 0.125);
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 44100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut x = vec![0.0f64; ((lead + step * 128.0 + 0.5) * rate) as usize];
    for cycle in 0..4 {
        for &(at, len, note) in riff {
            let t0 = lead + (cycle as f64 * 32.0 + at) * step;
            let hz = 440.0 * 2f64.powf((note - 69.0) / 12.0);
            for i in 0..(len * step * rate) as usize {
                let t = i as f64 / rate;
                let edge = (t * 300.0).min(1.0) * ((len * step - t) * 300.0).clamp(0.0, 1.0);
                let cut = open * (-t * 12.0).exp() + 200.0;
                x[(t0 * rate) as usize + i] += 0.2
                    * edge
                    * (1..40)
                        .map(|h| h as f64 * hz)
                        .map(|f| (TAU * f * t).sin() * hz / f / (1.0 + (f / cut).powi(4)))
                        .sum::<f64>();
            }
        }
    }
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    x.iter().for_each(|v| w.write_sample((v * 30000.0) as i16).unwrap());
    w.finalize().unwrap();
}

#[test]
fn reads_a_riff_and_hears_held_notes_and_octaves() {
    let dir = std::env::temp_dir().join(format!("specscope-line-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let riff =
        [(0.0, 3.0, 38.0), (5.0, 1.0, 45.0), (8.0, 1.0, 41.0), (12.0, 2.0, 43.0), (16.0, 4.0, 38.0), (24.0, 2.0, 50.0)];
    let held: Vec<_> =
        riff.iter().zip(riff.iter().skip(1).map(|n| n.0).chain([32.0])).map(|(n, e)| (n.0, e - n.0, n.2)).collect();
    let up: Vec<_> = riff.iter().map(|n| (n.0, n.1, n.2 + 12.0)).collect();
    write(&dir.join("a.wav"), 0.2, &riff, 3000.0);
    write(&dir.join("same.wav"), 0.05, &riff, 3000.0);
    write(&dir.join("held.wav"), 0.05, &held, 3000.0);
    write(&dir.join("up.wav"), 0.05, &up, 3000.0);
    let run = |b: &str| -> serde_json::Value {
        let out = Command::new(env!("CARGO_BIN_EXE_specscope"))
            .current_dir(&dir)
            .args(["line", "a.wav", b])
            .args("--bpm 120 --downbeat 0.2 --downbeat-b 0.05 --cycle 2 --bars 8 --json r.json -o r.png".split(' '))
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&fs::read(dir.join("r.json")).unwrap()).unwrap()
    };
    let r = run("same.wav");
    let riff_a = r["voices"][0]["riff"].as_array().unwrap();
    assert_eq!(riff_a.len(), riff.len());
    for (got, want) in riff_a.iter().zip(&riff) {
        let n = &got["note"];
        let at = (got["bar"].as_f64().unwrap() - 1.0) * 16.0 + got["step"].as_f64().unwrap();
        assert_eq!((at, n["midi"].as_f64().unwrap()), (want.0, want.2));
        assert!((n["len"].as_f64().unwrap() - want.1).abs() < 0.2, "{got}");
        assert!(got["late_ms"].as_f64().unwrap().abs() < 8.0, "{got}");
        let open = |i: usize| n["open"][i].as_f64().unwrap();
        assert!(open(0) > 2.0 * open(3), "the filter closes: {got}");
    }
    let num = |r: &serde_json::Value, k: &str| r["versus"][k].as_f64().unwrap();
    assert_eq!(r["versus"]["same_pitch"], 24);
    assert!(num(&r, "gaps_kept") > 0.95 && num(&r, "filter_follows") > 0.95);
    // the same notes held until the next one: the rhythm is gone, and it says so
    let r = run("held.wav");
    assert_eq!(r["versus"]["same_pitch"], 24);
    assert!(num(&r, "gaps_kept") < 0.1 && num(&r, "length_ratio") > 1.5);
    let r = run("up.wav");
    assert_eq!((&r["versus"]["same_pitch"], &r["versus"]["other_octave"]), (&0.into(), &24.into()));
    fs::remove_dir_all(&dir).unwrap();
}
