# Take a song apart

[Back to the README](../README.md)

`specscope song` splits a recording into its instruments and writes down what each of them plays.

![The page it makes: patterns of the drums and the bass, bar by bar](img/song-page.png)

## Try it

You need [uv](https://docs.astral.sh/uv/) for the two example programs that run the neural networks. Run this in the
`specscope` folder, where `examples` is. The programs download Demucs, Basic Pitch and their models the first
time; your recording stays on your machine.

```sh
specscope song track.wav -o track --worker examples/specscope-separate --notes-worker examples/specscope-notes
open track/index.html          # Linux: xdg-open
```

`track` must be a new directory. An 85-second song took nine seconds on an M-series Mac, once the models were there.

Have the instruments apart already? Put `bass.wav`, `drums.wav`, `other.wav` and `vocals.wav` in a directory (those you
have), and no neural network is needed:

```sh
specscope song track.wav -o track --stems stems/
```

## What you get

| File | What |
| --- | --- |
| `index.html` | The page: hear one instrument alone, press a bar to start there, see which bars repeat |
| `bass.wav`, `drums.wav` … | The instruments, and `mix.wav` |
| `song.mid` | A track an instrument, starting on a bar: open it in any music program |
| `song.png` | Each instrument's spectrogram with the notes found |
| `song.json` | Everything, for scripts |

An instrument 24 dB or more under the song is left out as what the split leaves over, and the report says so.

![Spectrograms of drums, bass and the rest, with the notes found drawn in](img/song.png)

## Reading the patterns

Each bar has sixteen steps, and bars that are alike share a letter.

```text
drums                              bass
D   kick       x...x...x...x...    A   A1^ A1 A2 - G#2/ - . .
    snare/clap ....x.......x...
```

| Sign | Drums | Bass and melodies |
| --- | --- | --- |
| `x` | a hit | |
| `A1` | | a new note |
| `^` | | an accent |
| `/` | | slid into, as on a TB-303 |
| `-` | | the note is held |
| `+` | | notes together: a chord |
| `.` | silent | a rest |

## How right is it?

| Part | Read by | Share right, pitch and time (F1) |
| --- | --- | --- |
| splitting | Demucs, a neural network | |
| `bass`, `vocals` | pitch (YIN), cut at real attacks; the instrument's tuning is taken out first | bass 0.78–0.87 |
| `drums` | what rises in each of six bands, and how long the top rings | kick 0.74–0.98, snare 0.65–0.98, closed hat 0.48–0.91, open hat 0.91–0.97 |
| `other` | Basic Pitch, a small neural network; harmonic templates without `--notes-worker` | chords 0.85; leads 0.46–0.52 |

1.00 is perfect. Measured after the split on four songs by one FM-1 synthesizer, whose own notes are the answer; the
tempo and the bar's first beat were right in all four. **Expect less from other music.** Chords were measured on one song.

What it gets wrong:

- A note struck again at the same pitch without a dip in level is heard as one; several notes at once in `bass` are not.
- Two instruments in one range can end up in one track: a lead as low as the bass goes to the bass.
- Toms, rims and bells are taken for the drum nearest to them; a closed hat under an open one is not heard.
- Bars are 4/4. Where the one is not clear the report says so: give `--downbeat`, and `--bpm` for the tempo.

If the patterns look shifted, give the time of any bar's first beat with `--downbeat`. If the tempo is half or double,
give it with `--bpm`.

## One instrument alone

`part` reads the notes of one track, without a page:

```sh
specscope part bass.wav --kind voice --fmin 32 --fmax 260 --json bass.json --midi bass.mid --bpm 120
specscope part drums.wav --kind drums --json drums.json
```

It reads one voice at a time, or drums, and is still experimental. For several notes at once there is `notes`, see
[all commands](commands.md#music).

## Workers

`stems` keeps the worker's ZIP as it is; `song` reads it. A separator takes a WAV on stdin and writes an uncompressed
ZIP of WAVs on stdout; a notes worker takes a WAV and writes `[{"start", "end", "midi", "amp"}]`. Workers are never run
unless named, and nothing is overwritten. Use a program and a host you trust: with `--ssh` the whole recording is sent
there, to the fixed command `specscope-separate` in batch mode. No other command needs Python, a worker or a network.

```sh
specscope stems track.wav --worker examples/specscope-separate -o stems.zip
specscope stems track.wav --ssh gpu-host -o stems.zip    # specscope-separate must be on its PATH
```
