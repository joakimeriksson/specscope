# All commands

[Back to the README](../README.md)

`specscope COMMAND --help` lists every option.

An `INPUT` is a file, or a part of one: `song.wav:30:45` is second 30 to 45, `song.wav:30:` is from 30 to the end. WAV
(16/24/32-bit, float), FLAC, or raw 16-bit little-endian (`.raw`, with `--raw-rate` and `--raw-channels`). MP3 and M4A
have to be converted first: `ffmpeg -i song.mp3 song.wav`.

Analysis commands print a summary to read, and `--json FILE` writes the numbers for scripts and CI.

## Pictures

| Command | What |
| --- | --- |
| `spec INPUT... -o out.png` | Log-frequency spectrograms, stacked at one width; each panel scaled to its own loudest point (level-free), or `--top` dBFS for all. `--bpm N\|auto` draws bar lines and bar numbers; `--downbeat` once for each input (seconds in its file) when they start at different points. |
| `ab A B -o out.png` | A, B and their difference (B − A, dB: red louder, blue quieter), and each band's share in A and B. |
| `map INPUT --bpm auto -o map.png` | A whole track bar by bar: low / mid / high / width / kick lanes under the spectrogram, and sections labelled `drop`, `beat`, `break`, `lowcut` (stop-gaps: the low end cut while the rest plays), `silence`, `quiet`. `--units` prints every bar. |

```sh
# a render against a reference, the same bars
specscope ab ref.wav:62:77 render.wav:46.9:61.9 -o ab.png --json ab.json
```

## One sound of a synth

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

```sh
# a song's chord loop, and its lead line as MIDI
specscope chords song.wav --bpm auto
specscope notes song.wav:61.4:76.4 --lo 60 --hi 96 --midi lead.mid --bpm 128 --grid 4 -o roll.png
```

## Whole songs, comparisons and recordings

| Command | What | Guide |
| --- | --- | --- |
| `song` | A whole song apart: instruments, notes, patterns, chords, and a page to hear it | [Take a song apart](song.md) |
| `part` | The notes of one instrument that has a track to itself: a single voice, several notes at once, or drums | [Take a song apart](song.md#one-instrument-alone) |
| `stems` | Only the split into instruments, as a ZIP | [Take a song apart](song.md#workers) |
| `steps` | A and B on a grid of sixteenths: hits, holes, spills | [Compare two recordings](compare.md#steps) |
| `line` | One voice note by note: start, length, gaps, filter | [Compare two recordings](compare.md#line) |
| `pocket` | Drum strikes in pairs: early or late, how long they hold and fall | [Compare two recordings](compare.md#pocket) |
| `align` | How much later B is than A, and how it drifts | [Compare two recordings](compare.md#align) |
| `compare` | Chords, bass and the times they change, beat by beat | [Compare two recordings](compare.md#compare) |
| `review` | A page to switch between A and B while listening | [Compare two recordings](compare.md#review) |
| `timbre` | The harmonics and envelopes of two single tones | [Compare two recordings](compare.md#timbre) |
| `analyze` | Timing, latency, and signs of effects | [Check a recording](analyze.md) |

## How it works

STFT with Hann windows (rustfft, frames in parallel with rayon); log-frequency resampling for the pictures (each
pixel column the max of its frames, so transients stay visible in long files); spectral flux for onsets;
autocorrelation plus a whole-track fold for tempo; YIN for pitch; KL-divergence NMF with fixed templates for
notes, after Fitzgerald's median-filter HPSS. The pictures are PNGs with a built-in bitmap font: no plotting
library.

**Chords** in `song` and `part --kind chords` are read by [Basic Pitch](https://github.com/spotify/basic-pitch), a small
neural network by Spotify, computed in plain Rust (`src/song/chords.rs`): a bank of pitch filters over nine octaves, six
convolutions, and rules that turn what sounds into notes. Its weights, 143 KB, are in the program, so nothing is
downloaded. `tools/basic_pitch_weights.py` shows how they were taken from the original file, and a test compares the
network with the original's own numbers.

**Drums** are what rises in each of six bands, and how long the top rings. A kick's low end is waited for 65 ms, as it can
come well after the click.
