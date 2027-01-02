//! What `analyze` reports, as it is written to JSON. Times are seconds in the file, unless the name says ms.

use serde::Serialize;

/// How far to trust a part of the report, 0..1, and why not further. It rates the measurement; it is not a probability.
#[derive(Serialize, Debug, Clone)]
pub struct Confidence {
    pub score: f64,
    pub caveats: Vec<String>,
}

impl Confidence {
    pub fn new(score: f64, caveats: Vec<String>) -> Self {
        Confidence { score: if score.is_finite() { score.clamp(0.0, 1.0) } else { 0.0 }, caveats }
    }
}

#[derive(Serialize, Debug)]
pub struct Report {
    /// raised when a field changes its meaning or goes
    pub schema_version: u32,
    pub tool: String,
    pub source: Source,
    pub timing: Timing,
    /// signs of effects in the sound: estimates, never proof that an effect was used
    pub effects: Effects,
    pub notes: Vec<String>,
}

#[derive(Serialize, Debug)]
pub struct Source {
    pub input: String,
    pub start_s: f64,
    pub seconds: f64,
    pub rate: u32,
    pub channels: usize,
}

#[derive(Serialize, Debug)]
pub struct Timing {
    pub onset_count: usize,
    pub median_rise_ms: Option<f64>,
    pub onsets: Vec<Onset>,
    pub grid: Option<GridTiming>,
    pub reference: Option<ReferenceTiming>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Onset {
    pub time_s: f64,
    /// the spectral flux's peak, dB a bin
    pub strength: f64,
    /// 10 to 90 % of the attack; 3 ms windows, so nothing reads much shorter than that. None: hidden by other sound
    pub rise_ms: Option<f64>,
    pub peak_dbfs: f64,
    /// the time was read from the waveform; false: from the spectrum, good to some 6 ms
    pub on_waveform: bool,
}

#[derive(Serialize, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum TempoSource {
    Given,
    Estimated,
}

#[derive(Serialize, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Given,
    Fitted,
}

/// Onsets against a beat grid. The deviations (`mean_abs`, `p95_abs`, `max_abs`, the shares) are around the drift line.
#[derive(Serialize, Debug)]
pub struct GridTiming {
    pub bpm: f64,
    pub tempo_source: TempoSource,
    /// the tempo the onsets really keep, the drift taken in
    pub effective_bpm: f64,
    /// lines a beat (4: sixteenths)
    pub division: u32,
    pub origin_s: f64,
    pub origin: Origin,
    pub onsets_used: usize,
    /// how closely the onsets gather on the lines: 1 all on them, near 0 anywhere
    pub gathered: f64,
    /// the median distance from the grid; positive: late
    pub bias_ms: f64,
    /// shares of onsets more than 3 ms before and after
    pub early_share: f64,
    pub late_share: f64,
    pub mean_abs_ms: f64,
    pub p95_abs_ms: f64,
    pub max_abs_ms: f64,
    pub off_beat_minus_on_beat_ms: Option<f64>,
    /// positive: falling behind the grid
    pub drift_ms_per_min: f64,
    pub confidence: Confidence,
}

/// Onsets against known times (a MIDI file's notes or a click track's attacks)
#[derive(Serialize, Debug)]
pub struct ReferenceTiming {
    pub reference_events: usize,
    pub matched: usize,
    pub missed: usize,
    pub extra: usize,
    /// the median; positive: the audio is later
    pub latency_ms: f64,
    pub min_latency_ms: f64,
    pub max_latency_ms: f64,
    /// around the drift line
    pub jitter_sd_ms: f64,
    pub jitter_p95_ms: f64,
    pub drift_ms_per_min: f64,
    pub drift_ppm: f64,
    /// the runner-up lag's support, as a share of the chosen one's (near 1: ambiguous)
    pub next_best_lag: f64,
    pub confidence: Confidence,
}

#[derive(Serialize, Debug)]
pub struct Effects {
    pub decay: Decay,
    pub echo: Echo,
    pub dynamics: Dynamics,
    pub modulation: Modulation,
}

/// How sounds die away: a reverb's tail, or only a long release
#[derive(Serialize, Debug)]
pub struct Decay {
    pub bands: Vec<BandDecay>,
    pub confidence: Confidence,
}

#[derive(Serialize, Debug)]
pub struct BandDecay {
    pub band: &'static str,
    pub lo_hz: f64,
    pub hi_hz: f64,
    /// the time 60 dB would take at the slope seen; None: no decay long and clean enough to read
    pub rt60_like_s: Option<f64>,
    /// energy from 50 ms after the attack's peak on, against the energy before that
    pub late_to_early_db: Option<f64>,
    pub decays_used: usize,
    pub mean_r2: f64,
}

#[derive(Serialize, Debug)]
pub struct Echo {
    /// those that look like the rhythm last; else strongest first
    pub candidates: Vec<EchoCandidate>,
    pub confidence: Confidence,
}

#[derive(Serialize, Debug, Clone)]
pub struct EchoCandidate {
    pub delay_ms: f64,
    /// the cepstrum's height there: near the echo's gain for one clean echo
    pub strength: f64,
    /// the same over the cepstrum's own noise
    pub sigmas: f64,
    /// median level of the onsets one delay later against the ones they follow; None: no such pairs
    pub repeat_level_db: Option<f64>,
    /// the repeats are as loud as what they repeat: more likely the rhythm than an echo
    pub likely_rhythm: bool,
    pub subdivision: Option<Subdivision>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Subdivision {
    pub name: &'static str,
    pub exact_ms: f64,
    pub error_ms: f64,
}

#[derive(Serialize, Debug)]
pub struct Dynamics {
    pub peak_dbfs: f64,
    pub rms_dbfs: f64,
    /// peak to RMS over the whole input
    pub crest_db: f64,
    /// the median of the same in 50 ms frames
    pub frame_crest_db: f64,
    /// 20 ms frames that lie flat on the input's own ceiling
    pub flat_frame_ratio: f64,
    /// 50 ms frames whose peak is within 0.5 dB of the input's
    pub ceiling_frame_ratio: f64,
    pub likely_clipped: bool,
    pub likely_limited: bool,
    pub confidence: Confidence,
}

#[derive(Serialize, Debug)]
pub struct Modulation {
    pub centroid: Option<Wobble>,
    pub bandwidth: Option<Wobble>,
    pub level: Option<Wobble>,
    /// one held note's pitch, in cents
    pub pitch: Option<Wobble>,
    /// the share of sounding frames with one clear pitch
    pub voiced_share: f64,
    pub onsets_per_s: f64,
    pub confidence: Confidence,
}

#[derive(Serialize, Debug, Clone)]
pub struct Wobble {
    pub rate_hz: f64,
    /// peak, in `unit`
    pub depth: f64,
    pub unit: &'static str,
    /// how much of the curve's movement this one rate explains, 0..1
    pub periodic_share: f64,
    /// the same rate as the notes come (or a multiple): more likely the playing than an LFO
    pub near_note_rate: bool,
}
