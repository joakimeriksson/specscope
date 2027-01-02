`weights.f32` holds the numbers of Basic Pitch's network (`nmp.onnx`, version 0.4.0, © 2022 Spotify AB), under the
Apache License 2.0 in `LICENSE`, with its `NOTICE`. Changed here: the numbers alone, in another file format, written by
`tools/basic_pitch_weights.py`. `../chords.rs` computes the network and turns its output into notes; that step is
rewritten in Rust from Basic Pitch's `note_creation.py`.

Basic Pitch: https://github.com/spotify/basic-pitch. Rachel M. Bittner, Juan José Bosch, David Rubinstein, Gabriel
Meseguer-Brocal and Sebastian Ewert, "A Lightweight Instrument-Agnostic Model for Polyphonic Note Transcription and
Multipitch Estimation", ICASSP 2022.
