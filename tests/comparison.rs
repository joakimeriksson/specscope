use std::{fs, path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("specscope-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(dir.join("tone.wav"), spec).unwrap();
        for n in 0..32000 {
            let x = (std::f32::consts::TAU * 440. * n as f32 / 16000.).sin();
            writer.write_sample((12000. * x) as i16).unwrap();
        }
        writer.finalize().unwrap();
        Self(dir)
    }
    fn run(&self, args: &[&str], ok: bool) {
        let result = Command::new(env!("CARGO_BIN_EXE_specscope")).current_dir(&self.0).args(args).output().unwrap();
        assert_eq!(result.status.success(), ok, "{:?}: {}", args, String::from_utf8_lossy(&result.stderr));
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn report_and_review_use_selected_overlap() {
    let f = Fixture::new("review");
    let args = [
        "review",
        "tone.wav:0.5:",
        "tone.wav",
        "--bpm",
        "120",
        "--offset-ms",
        "-500",
        "--json",
        "results.json",
        "-o",
        "page",
    ];
    f.run(&args, true);
    let json: serde_json::Value = serde_json::from_slice(&fs::read(f.0.join("results.json")).unwrap()).unwrap();
    let beats = json["beats"].as_array().unwrap();
    assert_eq!(beats.len(), 2);
    assert_eq!(beats[0]["a_s"], 0.5);
    assert_eq!(beats[0]["b_s"], 0.);
    assert_eq!(beats[0]["a"]["strongest"], "A");
    assert_eq!(hound::WavReader::open(f.0.join("page/a.wav")).unwrap().duration(), 24000);
    let html = fs::read_to_string(f.0.join("page/index.html")).unwrap();
    assert!(!html.contains("REPORT_JSON") && !html.contains("tone.wav"));
    f.run(&args, false);
    f.run(&["compare", "tone.wav", "tone.wav", "--bpm", "0"], false);
}

#[test]
fn partial_comparison() {
    let f = Fixture::new("timbre");
    f.run(&["timbre", "tone.wav", "tone.wav", "--hz", "440", "--json", "diff.json"], true);
    let v: serde_json::Value = serde_json::from_slice(&fs::read(f.0.join("diff.json")).unwrap()).unwrap();
    assert_eq!(v["attack_delta_ms"], 0.);
    assert_eq!(v["relative_partial_delta_db"][0], 0.);
    f.run(&["timbre", "tone.wav", "tone.wav", "--hz", "0.1"], false);
}

#[test]
fn stems_requires_an_explicit_destination_and_worker() {
    let f = Fixture::new("stems");
    f.run(&["stems", "tone.wav", "-o", "out.zip"], false);
    f.run(&["stems", "tone.wav", "--ssh=-bad", "-o", "out.zip"], false);
    f.run(&["stems", "tone.wav", "--worker", "./does-not-exist", "-o", "out.zip"], false);
    assert!(!f.0.join("out.zip").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let worker = f.0.join("worker");
        fs::write(&worker, "#!/bin/sh\ncat >/dev/null\nprintf 'PK\\003\\004mock'\n").unwrap();
        fs::set_permissions(&worker, fs::Permissions::from_mode(0o700)).unwrap();
        let args = ["stems", "tone.wav", "--worker", "./worker", "-o", "out.zip"];
        f.run(&args, true);
        f.run(&args, false);
        assert_eq!(fs::read(f.0.join("out.zip")).unwrap(), b"PK\x03\x04mock");
    }
}
