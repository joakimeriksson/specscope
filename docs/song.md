# Take a song apart

[Back to the README](../README.md)

`specscope song` splits a recording into its instruments and writes down what each of them plays.

![The page it makes: patterns of the drums and the bass, bar by bar](img/song-page.png)

## Try it

You need [uv](https://docs.astral.sh/uv/) for the example program that splits the song. Run this in the `specscope`
folder, where `examples` is. It downloads Demucs and its model the first time; your recording stays on your machine.

```sh
specscope song track.wav -o track --worker examples/specscope-separate
open track/index.html          # Linux: xdg-open
```

`track` must be a new directory. An 85-second song took nine seconds on an M-series Mac, once the models were there.

Have the instruments apart already? Put `bass.wav`, `drums.wav`, `other.wav` and `vocals.wav` in a directory (those you
have), and nothing but specscope is needed:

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
| `drums` | what rises in each of six bands, and how long the top rings | kick 0.98–1.00, snare 0.69–0.99, closed hat 0.48–0.91, open hat 0.91–0.97 |
| `other` | Basic Pitch, a small neural network, built in | chords 0.85; leads 0.46–0.52 |

1.00 is perfect. Measured after the split on four songs by one FM-1 synthesizer, whose own notes are the answer. The tempo
and the bar's first beat were right in those and in three more. **Expect less from other music.** Chords were measured on one song.

What it gets wrong:

- Demucs splits a little differently each time, so two runs on one song can differ by ten notes or so. To repeat a reading
  exactly, give the first run's directory with `--stems`.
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
specscope part keys.wav --kind chords --midi keys.mid
```

It is still experimental. `notes` also reads several notes at once, from a range and templates you choose: see
[all commands](commands.md#music).

## Another splitter

`examples/specscope-separate-subroformer` uses [SubRoFormer](https://github.com/ArchiMickey/SubRoformer), which is newer
and scores higher than Demucs on recorded bands:

```sh
specscope song track.wav -o track --worker examples/specscope-separate-subroformer
```

It is some nine times slower on a Mac. On the four synthesizer songs (SDR in dB, higher is better) it split the drums
better in three, and the bass worse in two: a TB-303 is no bass guitar, and it put much of it in `other`.

| Song | Drums: Demucs | Drums: SubRoFormer | Bass: Demucs | Bass: SubRoFormer |
| --- | --- | --- | --- | --- |
| ACID FUNK | **14.3** | 5.4 | **12.0** | 0.9 |
| SVEP | 18.3 | **19.8** | **18.7** | 10.6 |
| ACID | 16.9 | **23.8** | 18.3 | **18.9** |
| BREAKER | 13.1 | **16.3** | −3.1 | **−0.6** |

So start with Demucs for electronic music, and try this one when a band's drums or bass come out poorly.

## Tried, and not used

On the same songs, specscope's own rules did better than these networks. They may do better on other music.

| Network | For | What happened |
| --- | --- | --- |
| [ADT_STR](https://github.com/pier-maker92/ADT_STR) | drums | 0.24–0.72 of all hits right after the split, against 0.79–0.89 here; open hats were missed |
| [Beat This!](https://github.com/CPJKU/beat_this) | beats and bars | missed beats or bars in four of seven songs, against none here |
| [SwiftF0](https://github.com/lars76/swift-f0) | pitch | no better on a bass or a lead; often an octave off on the lowest notes |

## Workers

`stems` keeps the worker's ZIP as it is; `song` reads it. A separator takes a WAV on stdin and writes an uncompressed
ZIP of WAVs on stdout. Chords are read by specscope itself; to use another reader, `--notes-worker PROGRAM` takes a WAV and writes `[{"start", "end", "midi", "amp"}]`. Workers are never run
unless named, and nothing is overwritten. Use a program and a host you trust: with `--ssh` the whole recording is sent
there, to the fixed command `specscope-separate` in batch mode. No other command needs Python or a worker.

The built-in chord reader is [Basic Pitch](https://github.com/spotify/basic-pitch) by Spotify, its network computed in
Rust. On seven songs it found the same 1081 notes as the original program; two of them started or ended at another
moment.

```sh
specscope stems track.wav --worker examples/specscope-separate -o stems.zip
specscope stems track.wav --ssh gpu-host -o stems.zip    # specscope-separate must be on its PATH
```
