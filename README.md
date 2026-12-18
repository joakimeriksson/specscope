# specscope

Fast spectrogram views and audio analytics, for tuning synths and taking music apart. One Rust binary, no Python.

Made for comparing a synth engine's renders against references (hardware recordings, an emulator, a song to be
recreated): look at them as spectrograms side by side, map a track's sections, measure a tone's pitch, harmonics
and envelope, and read the notes and chords of a recording.

```sh
cargo install --path .        # or: cargo build --release  ->  target/release/specscope
```

An `INPUT` is `FILE` or `FILE:START:END` (seconds, either may be empty): WAV (16/24/32-bit, float), FLAC, or raw
16-bit little-endian (`.raw`, with `--raw-rate` / `--raw-channels`). Every command prints a readable summary, and
`--json FILE` writes its numbers for scripts and CI.

## Views

| Command | What |
| --- | --- |
| `spec INPUT... -o out.png` | Log-frequency spectrograms, stacked at one width; each panel scaled to its own loudest point (level-free), or `--top` dBFS for all. `--bpm N\|auto` draws bar lines and bar numbers. |
| `ab A B -o out.png` | A, B and their difference (B − A, dB: red louder, blue quieter), and each band's share in A and B. |
| `map INPUT --bpm auto -o map.png` | A whole track bar by bar: low / mid / high / width / kick lanes under the spectrogram, and sections labelled `drop`, `beat`, `break`, `lowcut` (stop-gaps: the low end cut while the rest plays), `silence`, `quiet`. `--units` prints every bar. |

## Synth tuning

| Command | What |
| --- | --- |
| `pitch INPUT [-o curve.png]` | A voice's pitch over time (YIN): the note, its tuning in cents (`--a4`), spread, drift, vibrato rate and depth; the curve drawn on a spectrogram. |
| `partials INPUT [--f0 HZ]` | A steady note's harmonics: each one's level and its deviation from n × f0 (inharmonicity), even/odd balance, the slope in dB/octave (saw ≈ −6, triangle ≈ −12), harmonic-to-noise. |
| `envelope INPUT [--release-at S]` | Attack (10–90 %), decay, sustain level, release time (to −40 dB), and the curve. |
| `stats INPUT...` | Loudness (integrated LUFS, short-term max, loudness range; BS.1770), RMS, peak, crest factor, stereo width, brightness (spectral centroid), each band's share. |

## Music

| Command | What |
| --- | --- |
| `tempo INPUT` | Tempo (refined to 0.002 BPM over the whole track, so the grid does not drift), the beat grid's phase and the first downbeat. |
| `onsets INPUT [--lo --hi]` | Onset times, in a band if asked (30–150 Hz: kicks). |
| `key INPUT` | The key (Krumhansl–Kessler profiles) and the pitch-class profile. |
| `chords INPUT --bpm auto [--per beat\|bar]` | A chord a bar or beat (triads, 7ths, maj7, m7, sus2/4, dim, power), with the bass note. |
| `notes INPUT [--templates DIR] [--midi out.mid --grid 4] [-o roll.png]` | Polyphonic notes: the spectrogram (drums removed by harmonic/percussive separation) explained as a non-negative mix of one template a key. Templates are harmonic combs, or a synth's own notes rendered one at a time (`DIR/60.wav`, `DIR/C4.wav` …), which carries its timbre into the fit. Writes a note list, a MIDI file (quantised if asked) and a piano roll over the spectrogram. |

## Examples

```sh
# where are the drops, stops and breaks of a song?
specscope map song.wav --bpm auto -o map.png

# a render against a reference, the same bars
specscope ab ref.wav:62:77 render.wav:46.9:61.9 -o ab.png --json ab.json

# is the oscillator in tune, and what are its harmonics?
specscope pitch note.wav && specscope partials note.wav

# a song's chord loop and its lead line as MIDI
specscope chords song.wav --bpm auto
specscope notes song.wav:61.4:76.4 --lo 60 --hi 96 --midi lead.mid --bpm 128 --grid 4 -o roll.png
```

## How

STFT with Hann windows (rustfft, frames in parallel with rayon); log-frequency resampling for the pictures (each
pixel column the max of its frames, so transients stay visible in long files); spectral flux for onsets;
autocorrelation plus a whole-track fold for tempo; YIN for pitch; KL-divergence NMF with fixed templates for
notes, after Fitzgerald's median-filter HPSS. The pictures are PNGs with a built-in bitmap font: no plotting
library.

## License

MIT
