//! An opt-in filter. No shell is involved locally, and SSH uses a fixed remote command.
use anyhow::{ensure, Context, Result};
use clap::Args;
use std::{
    fs::{self, File},
    path::PathBuf,
    process::Command,
};

#[derive(Args)]
pub struct Stems {
    /// Complete WAV file to pass to the worker
    input: PathBuf,
    /// New ZIP archive, never automatically extracted
    #[arg(short, long)]
    out: PathBuf,
    /// Send audio over SSH to specscope-separate on this host
    #[arg(long, conflicts_with = "worker")]
    ssh: Option<String>,
    /// Local executable reading WAV on stdin and writing a ZIP to stdout
    #[arg(long, required_unless_present = "ssh")]
    worker: Option<PathBuf>,
}

pub fn run(args: Stems) -> Result<()> {
    hound::WavReader::open(&args.input).context("stems expects a WAV file")?;
    let mut cmd = if let Some(host) = args.ssh {
        ensure!(
            !host.is_empty()
                && !host.starts_with('-')
                && host.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.@-".contains(&c)),
            "expected an SSH host alias"
        );
        let mut c = Command::new("ssh");
        c.args(["-T", "-o", "BatchMode=yes", "--", &host, "specscope-separate"]);
        c
    } else {
        Command::new(args.worker.context("select --worker or --ssh")?)
    };
    let input = File::open(args.input)?;
    let output = File::create_new(&args.out).context("create new stem archive")?;
    let result = (|| -> Result<()> {
        let status = cmd.stdin(input).stdout(output).status().context("start separator")?;
        ensure!(status.success(), "separator exited with {status}");
        let mut header = [0; 4];
        std::io::Read::read_exact(&mut File::open(&args.out)?, &mut header)?;
        ensure!(&header == b"PK\x03\x04", "expected ZIP output");
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&args.out);
    } else {
        println!("Wrote {}", args.out.display());
    }
    result
}
