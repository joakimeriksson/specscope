use std::{fs, path::Path, process::Command};

/// bars of sixteenths at `bpm` after `lead` seconds: a 60 Hz thump on `kicks`, and a tone of `hz` on every beat
fn write(path: &Path, lead: f64, bpm: f64, kicks: &[usize], hz: f64) {
    let rate = 44100.0;
    let step = 15.0 / bpm;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 44100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..((lead + step * 64.0) * rate).ceil() as usize {
        let t = i as f64 / rate - lead;
        let mut v = 0.0;
        if t >= 0.0 {
            let (k, at) = ((t / step) as usize, t % step);
            if kicks.contains(&(k % 16)) {
                v += 0.5 * (-at * 30.0).exp() * (std::f64::consts::TAU * 60.0 * at).sin();
            }
            if k % 4 < 2 {
                let at = t % (step * 4.0);
                let edge = (at * 200.0).min(1.0) * ((2.0 * step - at) * 200.0).clamp(0.0, 1.0);
                v += 0.15
                    * edge
                    * (1..5).map(|h| (std::f64::consts::TAU * hz * h as f64 * t).sin() / h as f64).sum::<f64>();
            }
        }
        w.write_sample((v * 30000.0) as i16).unwrap();
    }
    w.finalize().unwrap();
}

#[test]
fn finds_moved_hits_and_octaves_across_offset_and_tempo() {
    let dir = std::env::temp_dir().join(format!("specscope-steps-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    write(&dir.join("a.wav"), 0.31, 120.0, &[0, 8], 440.0);
    write(&dir.join("same.wav"), 0.05, 126.0, &[0, 8], 440.0);
    write(&dir.join("moved.wav"), 0.05, 126.0, &[0, 6], 220.0);
    let run = |b: &str| -> serde_json::Value {
        let args = "steps a.wav B --bpm 120 --bpm-b 126 --downbeat 0.31 --downbeat-b 0.05 --notes 100,2000 --patterns --json r.json -o r.png";
        let out = Command::new(env!("CARGO_BIN_EXE_specscope"))
            .current_dir(&dir)
            .args(args.split(' ').map(|s| if s == "B" { b } else { s }))
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&fs::read(dir.join("r.json")).unwrap()).unwrap()
    };
    let r = run("same.wav");
    assert_eq!(r["bars"], 4);
    assert_eq!(r["bands"][0]["hits_a"], 8);
    assert_eq!(r["bands"][0]["hits_both"], 8);
    assert_eq!(r["bands"][0]["holes"], 0);
    assert!(r["score_db"].as_f64().unwrap() < 1.5, "{}", r["score_db"]);
    assert_eq!(r["notes"]["same"], 32);
    let r = run("moved.wav");
    assert_eq!(r["bands"][0]["hits_both"], 4);
    assert!(r["bands"][0]["holes"].as_u64().unwrap() >= 4);
    assert!(r["bands"][0]["spills"].as_u64().unwrap() >= 4);
    assert_eq!(r["notes"]["other_octave"], 32);
    assert_eq!(r["notes"]["mean_octaves"], -1.0);
    assert!(fs::metadata(dir.join("r.png")).unwrap().len() > 100);
    fs::remove_dir_all(dir).unwrap();
}
