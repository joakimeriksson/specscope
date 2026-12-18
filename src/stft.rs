//! The short-time Fourier transform (Hann windows, power in dB) and a log-frequency resampling of it.

use rayon::prelude::*;
use rustfft::{num_complex::Complex, FftPlanner};

pub struct Spectrogram {
    pub rate: u32,
    pub nfft: usize,
    pub hop: usize,
    /// frames x (nfft / 2 + 1), power in dB relative to a full-scale sine
    pub db: Vec<Vec<f32>>,
}

impl Spectrogram {
    pub fn frame_time(&self, i: usize) -> f64 {
        (i * self.hop + self.nfft / 2) as f64 / self.rate as f64
    }
    pub fn bin_hz(&self, k: usize) -> f64 {
        k as f64 * self.rate as f64 / self.nfft as f64
    }
    /// each frame's power summed over lo..hi Hz, in dB
    pub fn band_db(&self, lo: f64, hi: f64) -> Vec<f32> {
        let a = ((lo * self.nfft as f64 / self.rate as f64).ceil() as usize).max(1);
        let b = ((hi * self.nfft as f64 / self.rate as f64).floor() as usize).min(self.nfft / 2);
        self.db
            .par_iter()
            .map(|f| {
                let p: f64 = f[a..=b.max(a)].iter().map(|&d| 10f64.powf(d as f64 / 10.0)).sum();
                (10.0 * (p + 1e-20).log10()) as f32
            })
            .collect()
    }
    /// resampled onto `rows` log-spaced frequencies from f_lo to f_hi (row 0 the highest), linear between bins
    pub fn log_rows(&self, f_lo: f64, f_hi: f64, rows: usize) -> Vec<Vec<f32>> {
        let k_of = |f: f64| f * self.nfft as f64 / self.rate as f64;
        let ks: Vec<f64> =
            (0..rows).map(|r| k_of(f_lo * (f_hi / f_lo).powf(1.0 - r as f64 / (rows - 1).max(1) as f64))).collect();
        let top = (self.nfft / 2) as f64;
        self.db
            .par_iter()
            .map(|f| {
                ks.iter()
                    .map(|&k| {
                        let k = k.clamp(0.0, top - 1.0);
                        let i = k as usize;
                        let t = (k - i as f64) as f32;
                        f[i] * (1.0 - t) + f[i + 1] * t
                    })
                    .collect()
            })
            .collect()
    }
}

pub fn stft(x: &[f32], rate: u32, nfft: usize, hop: usize) -> Spectrogram {
    let win: Vec<f32> =
        (0..nfft).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / nfft as f32).cos()).collect();
    // a full-scale sine's peak bin with this window: (nfft / 4)^2 in power
    let norm = 10.0 * ((nfft as f64 / 4.0).powi(2)).log10();
    let frames = if x.len() >= nfft { (x.len() - nfft) / hop + 1 } else { 1 };
    let fft = FftPlanner::<f32>::new().plan_fft_forward(nfft);
    let db = (0..frames)
        .into_par_iter()
        .map(|i| {
            let mut buf: Vec<Complex<f32>> =
                (0..nfft).map(|j| Complex::new(x.get(i * hop + j).copied().unwrap_or(0.0) * win[j], 0.0)).collect();
            fft.process(&mut buf);
            buf[..=nfft / 2].iter().map(|c| (10.0 * ((c.norm_sqr() as f64) + 1e-20).log10() - norm) as f32).collect()
        })
        .collect();
    Spectrogram { rate, nfft, hop, db }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sine_peak() {
        let rate = 48000;
        let x: Vec<f32> =
            (0..rate).map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / rate as f32).sin()).collect();
        let s = stft(&x, rate as u32, 4096, 1024);
        let f = &s.db[5];
        let (k, &d) = f.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).unwrap();
        assert!((s.bin_hz(k) - 1000.0).abs() < 12.0, "peak at {}", s.bin_hz(k));
        assert!(d > -3.0 && d < 1.0, "full scale: {d} dB");
    }
}

/// harmonic / percussive separation (Fitzgerald 2010): a median along time keeps the sustained (harmonic) and one
/// along frequency the broadband (percussive); a soft mask (power 2) keeps the harmonic share of each bin
pub fn harmonic(s: &Spectrogram, time_len: usize, freq_len: usize) -> Spectrogram {
    let nf = s.db.len();
    let nb = s.nfft / 2 + 1;
    let lin: Vec<Vec<f32>> = s.db.par_iter().map(|f| f.iter().map(|&d| 10f32.powf(d / 20.0)).collect()).collect();
    let med = |v: &mut Vec<f32>| -> f32 {
        let m = v.len() / 2;
        *v.select_nth_unstable_by(m, |a, b| a.partial_cmp(b).unwrap()).1
    };
    // along time, per bin
    let ht = time_len / 2;
    let harm_t: Vec<Vec<f32>> = (0..nb)
        .into_par_iter()
        .map(|k| {
            let mut buf = Vec::with_capacity(time_len);
            (0..nf)
                .map(|i| {
                    buf.clear();
                    buf.extend((i.saturating_sub(ht)..(i + ht + 1).min(nf)).map(|j| lin[j][k]));
                    med(&mut buf)
                })
                .collect()
        })
        .collect();
    let hf = freq_len / 2;
    let db = (0..nf)
        .into_par_iter()
        .map(|i| {
            let mut buf = Vec::with_capacity(freq_len);
            (0..nb)
                .map(|k| {
                    buf.clear();
                    buf.extend((k.saturating_sub(hf)..(k + hf + 1).min(nb)).map(|q| lin[i][q]));
                    let p = med(&mut buf);
                    let h = harm_t[k][i];
                    let mask = h * h / (h * h + p * p + 1e-20);
                    20.0 * (lin[i][k] * mask + 1e-10).log10()
                })
                .collect()
        })
        .collect();
    Spectrogram { rate: s.rate, nfft: s.nfft, hop: s.hop, db }
}
