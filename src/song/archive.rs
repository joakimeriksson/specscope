//! The stored (not compressed) members of a ZIP, as a stem worker writes them. Read from the central directory, since
//! an archive written to a pipe has no sizes in front of its members.
use anyhow::{bail, ensure, Context, Result};

pub fn members(z: &[u8]) -> Result<Vec<(String, &[u8])>> {
    let u16at = |i: usize| z.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).context("short ZIP");
    let u32at =
        |i: usize| z.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).context("short ZIP");
    let end = (0..z.len().saturating_sub(21))
        .rev()
        .take(66_000)
        .find(|&i| z[i..].starts_with(b"PK\x05\x06"))
        .context("not a ZIP archive")?;
    let (count, mut at) = (u16at(end + 10)?, u32at(end + 16)?);
    let mut out = vec![];
    for _ in 0..count {
        ensure!(z.get(at..at + 4) == Some(b"PK\x01\x02"), "damaged ZIP directory");
        let (method, size, name) = (u16at(at + 10)?, u32at(at + 24)?, u16at(at + 28)?);
        let (skip, local) = (u16at(at + 30)? + u16at(at + 32)?, u32at(at + 42)?);
        let label = String::from_utf8_lossy(z.get(at + 46..at + 46 + name).context("short ZIP")?).to_string();
        if method != 0 {
            bail!("{label}: compressed; a worker stores its files");
        }
        let data = local + 30 + u16at(local + 26)? + u16at(local + 28)?;
        out.push((label, z.get(data..data + size).context("short ZIP")?));
        at += 46 + name + skip;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::members;

    /// as Python's zipfile writes to a pipe: no size in front of the member, the sizes behind it and in the directory
    fn piped(name: &str, data: &[u8], method: u8) -> Vec<u8> {
        let (n, d) = (name.len() as u8, (data.len() as u32).to_le_bytes());
        let mut z = b"PK\x03\x04\x14\0\x08\0".to_vec();
        z.extend([method, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, n, 0, 0, 0]);
        z.extend(name.as_bytes());
        z.extend(data);
        let at = (z.len() as u32).to_le_bytes();
        z.extend(b"PK\x01\x02\x14\0\x14\0\x08\0");
        z.extend([method, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend(d);
        z.extend(d);
        z.extend([n, 0]);
        z.extend([0; 16]);
        z.extend(name.as_bytes());
        z.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0\0\0\0\0");
        z.extend(at);
        z.extend([0, 0]);
        z
    }

    #[test]
    fn a_piped_archive_is_read_and_a_bad_one_refused() {
        let z = piped("bass.wav", b"sound", 0);
        let m = members(&z).unwrap();
        assert_eq!((m[0].0.as_str(), m[0].1), ("bass.wav", &b"sound"[..]));
        assert!(members(&piped("bass.wav", b"sound", 8)).is_err(), "compressed");
        assert!(members(&z[..z.len() - 30]).is_err() && members(b"no").is_err(), "cut short");
    }
}
