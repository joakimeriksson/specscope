# Check a recording: timing, latency, effects

[Back to the README](../README.md)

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
