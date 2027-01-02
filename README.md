# specscope

**See what is in a recording.** Take a song apart into instruments and notes, find out why your version does not sound
like the original, or check a synth's tuning and timing. One fast program for the command line, written in Rust.

![The page specscope makes of a song: every instrument's patterns, bar by bar](docs/img/song-page.png)

## Start here

You need [Rust](https://rustup.rs).

```sh
git clone https://github.com/joakimeriksson/specscope
cd specscope
cargo install --path .
```

Then look at any WAV or FLAC file:

```sh
specscope spec song.wav -o song.png        # a picture of the sound
specscope tempo song.wav                   # how fast is it?
specscope map song.wav --bpm auto -o map.png   # its sections, bar by bar
```

## What do you want to know?

| Question | Command |
| --- | --- |
| Which notes, drums and chords are in this song? | `specscope song song.wav -o out --worker examples/specscope-separate` |
| Can I have these chords as MIDI? | `specscope part keys.wav --kind chords --midi keys.mid --bpm 120` |
| Where are the drops, breaks and stops? | `specscope map song.wav --bpm auto -o map.png` |
| What are the tempo, key and chords? | `specscope tempo song.wav`, `key song.wav`, `chords song.wav --bpm auto` |
| Does my version play the same rhythm as the original? | `specscope steps original.wav mine.wav --bpm 120 -o steps.png` |
| Where does the sound differ? | `specscope ab original.wav mine.wav -o ab.png` |
| Is my playing early or late? How long is the latency? | `specscope analyze take.wav --bpm 120` |
| Is there reverb, echo or clipping on it? | `specscope analyze take.wav` |
| Is this synth note in tune? What is it made of? | `specscope pitch note.wav`, `partials note.wav`, `envelope note.wav` |
| How loud is it? | `specscope stats song.wav` |

The first one splits the song with an example program, so run it in the `specscope` folder; it needs
[uv](https://docs.astral.sh/uv/) ([how it works](docs/song.md)).

Add `:30:45` to a file name to look at second 30 to 45 only: `song.wav:30:45`.

## Guides

- **[Take a song apart](docs/song.md)**: instruments, notes, patterns and chords, and how right they are
- **[Compare two recordings](docs/compare.md)**: from a reference to a render that grooves the same
- **[Check a recording](docs/analyze.md)**: timing, latency and signs of effects
- **[All commands](docs/commands.md)**: every command, the file formats, and how it works inside
- **[What is new](CHANGELOG.md)**

## Good to know

- **Notes, chords, sections and effects are estimates.** The guides say how they were measured and what fools them.
- **Nothing leaves your machine** unless you ask for it with `--ssh`.
- **Python is only needed for `song` and `stems`**, when they have to split a recording. Everything else, the reading of
  chords with a neural network too, is the one program.

## License

MIT. The chord reader's network is [Basic Pitch](https://github.com/spotify/basic-pitch), © Spotify, under the
[Apache License 2.0](src/song/basic_pitch/README.md). The example programs use [Demucs](https://github.com/adefossez/demucs)
and [SubRoFormer](https://github.com/ArchiMickey/SubRoformer), which have their own licences.
