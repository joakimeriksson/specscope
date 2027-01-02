# specscope

Fast spectrogram views and audio analytics, for tuning synths and taking music apart. One Rust binary, no Python.

Made for comparing a synth engine's renders against references (hardware recordings, an emulator, a song to be
recreated): look at them as spectrograms side by side, map a track's sections, measure a tone's pitch, harmonics
and envelope, and read the notes and chords of a recording.

```sh
cargo install --path .        # or: cargo build --release  ->  target/release/specscope
```

An `INPUT` is `FILE` or `FILE:START:END` (seconds, either may be empty): WAV (16/24/32-bit, float), FLAC, or raw
16-bit little-endian (`.raw`, with `--raw-rate` / `--raw-channels`). Analysis commands print a readable summary, and
`--json FILE` writes its numbers for scripts and CI.

## Views

| Command | What |
| --- | --- |
| `spec INPUT... -o out.png` | Log-frequency spectrograms, stacked at one width; each panel scaled to its own loudest point (level-free), or `--top` dBFS for all. `--bpm N\|auto` draws bar lines and bar numbers; `--downbeat` once for each input (seconds in its file) when they start at different points. |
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

## Diagnosing a recording

```sh
specscope analyze take.wav --json take.json                       # timing and signs of effects
specscope analyze take.wav --bpm 120 --beat-at 0.5                # early or late against a known grid
specscope analyze loop.wav --ref-midi pattern.mid --json loop.json  # MIDI to audio: latency, jitter, drift
specscope analyze loop.wav --ref-audio click.wav                  # the same against a click track
```

**Timing.** Onsets are peaks of the spectral flux over a threshold that follows its surroundings, each then placed on
the waveform where it can be seen there, with its 10–90 % rise. Against a beat grid (`--bpm`, or estimated;
`--division` lines a beat): mean, 95th percentile and largest deviation, the shares early and late, the drift, and the
tempo the onsets really keep. Without `--beat-at` the grid is fitted to the onsets, so a constant offset cannot show.

**Latency.** `--ref-midi` (type 0 or 1, tempo changes followed; `--ref-channel N` for one channel) or `--ref-audio`
pairs every expected event with an onset: the median latency, the jitter around the drift line, the drift, and the events
missed and added. The reference and the recording must start together: to measure an instrument such as an FM-1, record
with the same take a click that does not pass through it, and subtract that click's own latency. Use an
**uneven** pattern: an even pulse fits one pulse later nearly as well, which the report then says.

**Signs of effects** are estimates from the sound alone, each with a confidence and its other explanations. Compare
a recording with the same notes dry before believing one.

| Part | Read from | Also caused by |
| --- | --- | --- |
| `decay` | the slope after each sound that is left alone, in three bands, as the time for 60 dB; late against early energy | a long release |
| `echo` | peaks of the power cepstrum 20–1500 ms, and how loud the repeats are; with a tempo, the nearest note length | a part that repeats itself (equal repeats are marked `likely_rhythm`) |
| `dynamics` | crest factor, frames lying flat on the input's ceiling, frames near it | square waves, a steady tone |
| `modulation` | the strongest regular movement of brightness, bandwidth, level and a single voice's pitch | the notes' own rate (marked `near_note_rate`), filter envelopes, bends |

`--json` without a file name writes to standard output. Times are the file's, also for `FILE:START:END`.

## Comparing a reference and a render

Use A for the reference and B for the render. Times start at zero **within each selected clip**.
The analysis commands run locally. They accept WAV, FLAC and raw PCM, including slices.

```sh
specscope align reference.wav render.wav --max-lag 0.1 --json alignment.json
specscope compare reference.wav render.wav --bpm 113 --downbeat 0.32 --max-lag 0.1 --json beats.json
specscope review reference.wav render.wav --bpm 113 --downbeat 0.32 --max-lag 0.1 -o listening
specscope timbre reference.wav:3:4 render.wav:4:5 --hz 440 --json tone.json
```

**align** compares spectral attacks on a 5 ms grid. A positive offset means B plays the event later.
For example, +100 ms with +30 ms/min drift maps 60 seconds in A to 60.130 seconds in B.
The JSON includes each window's correlation and its margin above the next peak at least 30 ms away.
The fit uses median pairwise slopes, with zero drift assumed for fewer than three usable windows.
Use at least one second of audio and preferably 24 seconds or more for drift.

Repetition can give multiple plausible matches. If you already trimmed the count-in, try a search radius
shorter than one subdivision. For a known delay use `--offset-ms 120` or `--offset-ms=-120` with
compare or review to bypass the fit. Large tempo changes or rearrangements need separate clips.

**steps** is the check to run first when a render should play what the reference plays. It lays each recording on its
own grid (`--bpm`, `--bpm-b`, `--downbeat`, `--downbeat-b`) and compares every sixteenth in every band:

```sh
specscope steps ref.wav render.wav --bpm 140 --downbeat 1.616 --patterns -o steps.png --json steps.json
specscope steps ref-bass.wav render-bass.wav --bpm 140 --downbeat 1.616 --notes 30,260
```

It counts hits both play (score 1: the same pattern), **holes** (A sounds and B is silent) and **spills** (the
reverse), and names the worst bars. Levels are taken against each clip's loudness, so gain does not matter.
`--notes LO,HI` compares the strongest note of each step: run it on separated stems, where it finds a part an octave
off. In a full mix the kick or the bass hides the other notes. `--patterns` prints bars that differ: `X` a hit, `=` held,
`.` silent. The picture has a bar a row and a step a column: A, B, and B - A (red: B louder). Two mixes can share an
average spectrum and still play different rhythms; `stats` and `ab` do not show that, this does.

**line** reads one voice note by note, where `steps` only sees levels on a grid. Use it on a stem with a bass line or a
riff when a render has the right notes and still does not groove:

```sh
specscope line ref-bass.wav render-bass.wav --bpm 110.085 --cycle 4 -o line.png --json line.json
```

It prints the riff that comes back every `--cycle` bars: each note's step, how late it is, pitch, real length, level, how
open the filter is at four points of the note, and how many times it opens inside the note (`wah at 0.1 2.2`: twice). With a second recording
it says how many of A's **gaps** B keeps, how long B's notes are against A's, how many are in another octave, and whether
the filters move together. The picture has a piano roll for each, coloured by how open the filter is. A voice with a loud
octave under it can be read in either octave; stems that leak (kicks in the bass) add notes. `--notes` lists every bar.

**compare** reports complete overlapping beats. Each row gives the chord, strongest low and upper
spectral peaks (C1–G#3 and A3–C6), and distance between normalized pitch-class profiles
(0 identical, 1 disjoint). Peaks can be overtones. JSON also contains the 12 pitch-class weights
in C through B order, dominant bass class and both timelines. Change time is the strongest
redistribution of pitch classes within half a beat of the boundary. A positive delta means B changed
later after alignment. A missing delta means at least one side lacked a distinct change.
Attacks, long releases and overlapping voices can all shift these estimates.

**review** creates a new directory. Open `listening/index.html` in a browser. Use 1 and 2 to switch
sources and click any beat to loop up to four beats. B follows A's clock using the fitted playback
rate. This is a listening aid with browser-level sync. The directory includes **audio copies**
of both selected clips as 16-bit WAVs at their original sample rates. Keep it private for private material.

**timbre** compares isolated tones. Supply the measured fundamental of A and optionally `--hz-b`
for B. Each harmonic level is relative to that clip's loudest partial. JSON includes both envelopes,
attack difference and up to 16 partial differences in dB (B minus A). Use a short clip starting just
before the attack. The partial estimator uses at most the first 1,048,576 samples.

## A whole song, taken apart

```sh
# on this machine, with the two example programs (uv fetches Demucs and Basic Pitch the first time)
specscope song track.wav -o track --worker examples/specscope-separate --notes-worker examples/specscope-notes
# the instruments are already apart: bass.wav, drums.wav, other.wav, vocals.wav in a directory
specscope song track.wav -o track --stems stems/
open track/index.html
```

It writes the instruments as WAVs, `song.json`, `song.mid` (a track an instrument, starting on a bar), `song.png` (each
instrument's spectrogram with the notes found) and `index.html`: hear one instrument alone, start at any bar, and see
which bars repeat. Every bar is a pattern of sixteen steps with a letter; a bass line reads
`A1^ A1 A2 - G#2/ - . .` (`^` an accent, `/` slid into, `-` held, `.` a rest), drums as rows of `x`.

| Part | Read by | Share right, pitch and time (F1) |
| --- | --- | --- |
| splitting | Demucs, a neural network | |
| `bass`, `vocals` | pitch (YIN), cut at real attacks; the instrument's tuning is taken out first | bass 0.78–0.87 |
| `drums` | what rises in each of six bands, and how long the top rings | kick 0.74–0.98, snare 0.65–0.98, closed hat 0.48–0.91, open hat 0.91–0.97 |
| `other` | Basic Pitch, a small neural network; harmonic templates without `--notes-worker` | chords 0.85; leads 0.46–0.52 |

Measured on the split instruments of four songs by one FM-1 synthesizer, whose own notes are the answer: expect less from
other music. All of it is an estimate:

- A note struck again at the same pitch without a dip in level is heard as one; several notes at once in `bass` are not.
- Two instruments in one range can end up in one track: a lead as low as the bass goes to the bass.
- Toms, rims and bells are taken for the drum nearest to them; a closed hat under an open one is not heard.
- Bars are 4/4. Where the one is not clear the report says so: give `--downbeat`, and `--bpm` for the tempo.

## Stem workers

`stems` keeps the worker's ZIP as it is; `song` reads it. A separator takes a WAV on stdin and writes an uncompressed
ZIP of WAVs on stdout; a notes worker takes a WAV and writes `[{"start", "end", "midi", "amp"}]`. Workers are never run
unless named, and nothing is overwritten. Use a program and a host you trust: with `--ssh` the whole recording is sent
there, to the fixed command `specscope-separate` in batch mode. No other command needs Python, a worker or a network.

```sh
specscope stems track.wav --worker examples/specscope-separate -o stems.zip
specscope stems track.wav --ssh gpu-host -o stems.zip    # specscope-separate must be on its PATH
```

## How

STFT with Hann windows (rustfft, frames in parallel with rayon); log-frequency resampling for the pictures (each
pixel column the max of its frames, so transients stay visible in long files); spectral flux for onsets;
autocorrelation plus a whole-track fold for tempo; YIN for pitch; KL-divergence NMF with fixed templates for
notes, after Fitzgerald's median-filter HPSS. The pictures are PNGs with a built-in bitmap font: no plotting
library.

## License

MIT

## GUNGA comparison workflow

Use the chosen ACE recording and the raw emulator render. Compare the same eight bars, then repeat on a different section. Keep the two original files and record the bar numbers, downbeats in seconds and BPM of each. Start with the map and listen before adjusting anything. Compare the separated drums and bass with native solos. A separated stem can contain other parts.

```sh
specscope analyze render.wav --json timing.json
specscope steps drums-a.wav drums-b.wav --bpm 152 --first-bar 9 --patterns -o grid.png
specscope pocket drums-a.wav drums-b.wav --bpm 152 --first-bar 9 --json strikes.json
specscope part drums-a.wav --kind drums --json drums.json
specscope part bass-a.wav --kind voice --fmin 32 --fmax 260 --json bass.json
specscope line bass-a.wav bass-b.wav --bpm 152 --first-bar 9 --cycle 4 -o bass.png
specscope review drums-a.wav drums-b.wav --bpm 152 --offset-ms 0 -o drum-loops
```

**part** is experimental. It detects one voice or classifies drum transients. **pocket** pairs strikes of the same class once each, nearest first, within 45 ms by default. Use drum stems at 32 kHz or higher, preferably 44.1 or 48 kHz. Set --downbeat and --downbeat-b relative to each selected clip, and --bpm-b if necessary. Timing uses A's clock over the common duration, allowing 15 ms of pickup. Bar and step identify the nearest sixteenth in 4/4, numbered from one. The JSON lists the largest absolute timing differences first. Positive lateness means B trails A. Unmatched times are in milliseconds from the downbeat. Check those against the grid before changing the sequencer.

Hold measures from the detected start to a sustained 6 dB drop after the initial peak. Fall measures the next 12 dB drop. The measurement uses three consecutive frames below each threshold, a 1024-sample Hann window, a 128-sample hop and at most 500 ms or the next strike in the same frequency region. At 44.1 kHz each frame advances about 2.9 ms. These are acoustic estimates. Overlap, leakage and window smoothing affect them. Missing crossings stay null. Hold and fall columns give paired median B minus A in real milliseconds. A negative hold and positive fall suggest trying a longer hold and faster release. Check the sample counts, listen to individual hits and change one parameter at a time. Snare and clap share a class. A hat can switch classes when its length changes.

Recheck bass starts, gaps, octave and filter motion separately. Audition suspected octave differences against the isolated voice and score. Use fixed-grid loops for groove and gain-matched spectrograms for tone. Retain the previous bank until a listener accepts the change.
