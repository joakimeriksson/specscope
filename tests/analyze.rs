use std::{fs, path::Path, process::Command};

/// clicks 30 ms after a MIDI file's notes, through the program itself
#[test]
fn analyze_writes_json_and_a_summary() {
    let dir = std::env::temp_dir().join(format!("specscope-{}-analyze", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let gaps = [48u8, 72, 24, 96, 60, 36, 84, 48, 108, 30]; // ticks, 96 a beat at 120 BPM
    let (mut track, mut tick, mut times) = (vec![], 0u32, vec![]);
    for g in gaps {
        track.extend([g, 0x99, 36, 100]);
        tick += g as u32;
        times.push(tick as f64 / 96.0 * 0.5);
    }
    track.extend([0, 0xFF, 0x2F, 0]);
    let mut midi = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk".to_vec();
    midi.extend((track.len() as u32).to_be_bytes());
    midi.extend(track);
    fs::write(dir.join("ref.mid"), midi).unwrap();
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 44100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(dir.join("take.wav"), spec).unwrap();
    let hits: Vec<usize> = times.iter().map(|t| ((t + 0.03) * 44100.0) as usize).collect();
    for i in 0..44100 * 4 {
        let v = if hits.contains(&i) { 25000i16 } else { 0 };
        w.write_sample(v).unwrap();
        w.write_sample(v).unwrap();
    }
    w.finalize().unwrap();
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_specscope")).current_dir(Path::new(&dir)).args(args).output().unwrap();
        (o.status.success(), String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap())
    };
    let (ok, out, err) =
        run(&["analyze", "--input", "take.wav", "--json", "out.json", "--bpm", "120", "--ref-midi", "ref.mid"]);
    assert!(ok, "{err}");
    assert!(out.contains("latency +30") && out.contains("estimates, not proof"), "{out}");
    let v: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("out.json")).unwrap()).unwrap();
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["timing"]["reference"]["matched"], 10);
    assert_eq!(v["timing"]["grid"]["tempo_source"], "given");
    assert!(v["effects"]["echo"]["confidence"]["caveats"].as_array().is_some_and(|c| !c.is_empty()));
    // a stretch keeps the file's times, so the same MIDI file still fits; bare --json goes to standard output
    let (ok, out, err) = run(&["analyze", "take.wav:0.6:", "--ref-midi", "ref.mid", "--json"]);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!((v["timing"]["reference"]["latency_ms"].as_f64().unwrap() - 30.0).abs() < 1.0, "{out}");
    assert!(v["timing"]["onsets"][0]["time_s"].as_f64().unwrap() > 0.6);
    // ... and against a recording of the clicks themselves
    let (ok, out, _) = run(&["analyze", "take.wav", "--ref-audio", "take.wav"]);
    assert!(ok && out.contains("latency +0.0 ms"), "{out}");
    for bad in [
        &["analyze"][..],
        &["analyze", "take.wav", "--bpm", "0"],
        &["analyze", "take.wav", "--ref-midi", "take.wav"],
        &["analyze", "take.wav", "--ref-midi", "ref.mid", "--ref-channel", "1"],
    ] {
        assert!(!run(bad).0, "{bad:?}");
    }
    fs::remove_dir_all(&dir).unwrap();
}
