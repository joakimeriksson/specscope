use std::{fs, process::Command};
#[test]
fn different_clocks_and_later_kicks() {
    let dir = std::env::temp_dir().join(format!("pocket-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for (file, bpm, lead, delay, rate) in [("a.wav", 120., 0.1, 0., 44100), ("b.wav", 125., 0.2, 0.02, 48000)] {
        let mut w = hound::WavWriter::create(
            dir.join(file),
            hound::WavSpec {
                channels: 1,
                sample_rate: rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..rate * 5 {
            let t = i as f64 / rate as f64 - lead - delay;
            let phase = t % (60. / bpm);
            let value = if t >= 0. && t < 8. * 60. / bpm && phase < 0.09 {
                (phase * std::f64::consts::TAU * 65.).sin() * 18000.
            } else {
                0.
            };
            w.write_sample(value as i16).unwrap();
        }
        w.finalize().unwrap();
    }
    let result = Command::new(env!("CARGO_BIN_EXE_specscope"))
        .current_dir(&dir)
        .args(
            "pocket a.wav b.wav --bpm 120 --bpm-b 125 --downbeat 0.1 --downbeat-b 0.2 --json r.json".split_whitespace(),
        )
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result);
    let v: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("r.json")).unwrap()).unwrap();
    let k = &v[0];
    assert_eq!(k["matched"], 8, "{k}");
    assert!((k["median_late_ms"].as_f64().unwrap() - 20.83).abs() < 5., "{k}");
    fs::remove_dir_all(dir).unwrap();
}
