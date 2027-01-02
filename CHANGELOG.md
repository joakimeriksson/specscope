# What is new

## Not released yet

- **Chords without Python.** `song` reads chords itself, with Spotify's Basic Pitch network built in.
- **`part --kind chords`** reads a recording of one instrument that plays several notes at once, and can write MIDI.
- **Better kicks.** A kick whose low end comes after its click is no longer missed.
- **Another splitter to choose:** `examples/specscope-separate-subroformer`, [measured against Demucs](docs/song.md#another-splitter).
- **Removed:** `examples/specscope-notes`. Leave `--notes-worker examples/specscope-notes` out of your command; nothing
  else changes. `--notes-worker` still takes a program of your own.
