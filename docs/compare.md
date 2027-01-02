# Compare two recordings

[Back to the README](../README.md)

A is the reference, B is what you made: a synth's render, a cover, a new version. Times start at zero **within each
selected clip**. Everything runs on your machine.

| The question | Command |
| --- | --- |
| Does B play the same rhythm as A? | [`steps`](#steps): run this first |
| The notes are right, so why does the bass not groove? | [`line`](#line) |
| Are the drums late, too long or too short? | [`pocket`](#pocket) |
| Where does the sound differ: bass, middle, top? | `ab`, see [all commands](commands.md#pictures) |
| How much later is B, and does it drift? | [`align`](#align) |
| Are the chords the same, and do they change together? | [`compare`](#compare) |
| Can I switch between them while I listen? | [`review`](#review) |
| Is this one tone the same? | [`timbre`](#timbre) |

## From a reference to a render, step by step

Use the reference recording and the unprocessed render. Compare the same eight bars, then repeat on a different
section. Keep the two original files and record the bar numbers, downbeats in seconds and BPM of each. Start with the
map and listen before adjusting anything. Compare the separated drums and bass with native solos. A separated stem can
contain other parts.

```sh
specscope analyze render.wav --json timing.json
specscope steps drums-a.wav drums-b.wav --bpm 152 --first-bar 9 --patterns -o grid.png
specscope pocket drums-a.wav drums-b.wav --bpm 152 --first-bar 9 --json strikes.json
specscope part drums-a.wav --kind drums --json drums.json
specscope part bass-a.wav --kind voice --fmin 32 --fmax 260 --json bass.json
specscope line bass-a.wav bass-b.wav --bpm 152 --first-bar 9 --cycle 4 -o bass.png
specscope review drums-a.wav drums-b.wav --bpm 152 --offset-ms 0 -o drum-loops
```

Recheck bass starts, gaps, octave and filter motion separately. Audition suspected octave differences against the
isolated voice and score. Use fixed-grid loops for groove and gain-matched spectrograms for tone. Retain the previous
bank until a listener accepts the change.

## steps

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

## line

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

## pocket

**pocket** pairs strikes of the same class once each, nearest first, within 45 ms by default. Use drum stems at 32 kHz
or higher, preferably 44.1 or 48 kHz. Set `--downbeat` and `--downbeat-b` relative to each selected clip, and
`--bpm-b` if necessary. Timing uses A's clock over the common duration, allowing 15 ms of pickup. Bar and step
identify the nearest sixteenth in 4/4, numbered from one. The JSON lists the largest absolute timing differences
first. Positive lateness means B trails A. Unmatched times are in milliseconds from the downbeat. Check those against
the grid before changing the sequencer.

Hold measures from the detected start to a sustained 6 dB drop after the initial peak. Fall measures the next 12 dB
drop. The measurement uses three consecutive frames below each threshold, a 1024-sample Hann window, a 128-sample hop
and at most 500 ms or the next strike in the same frequency region. At 44.1 kHz each frame advances about 2.9 ms.
These are acoustic estimates. Overlap, leakage and window smoothing affect them. Missing crossings stay null. Hold and
fall columns give paired median B minus A in real milliseconds. A negative hold and positive fall suggest trying a
longer hold and faster release. Check the sample counts, listen to individual hits and change one parameter at a time.
Snare and clap share a class. A hat can switch classes when its length changes.

## align

```sh
specscope align reference.wav render.wav --max-lag 0.1 --json alignment.json
```

**align** compares spectral attacks on a 5 ms grid. A positive offset means B plays the event later.
For example, +100 ms with +30 ms/min drift maps 60 seconds in A to 60.130 seconds in B.
The JSON includes each window's correlation and its margin above the next peak at least 30 ms away.
The fit uses median pairwise slopes, with zero drift assumed for fewer than three usable windows.
Use at least one second of audio and preferably 24 seconds or more for drift.

Repetition can give multiple plausible matches. If you already trimmed the count-in, try a search radius
shorter than one subdivision. For a known delay use `--offset-ms 120` or `--offset-ms=-120` with
compare or review to bypass the fit. Large tempo changes or rearrangements need separate clips.

## compare

```sh
specscope compare reference.wav render.wav --bpm 113 --downbeat 0.32 --max-lag 0.1 --json beats.json
```

**compare** reports complete overlapping beats. Each row gives the chord, strongest low and upper
spectral peaks (C1–G#3 and A3–C6), and distance between normalized pitch-class profiles
(0 identical, 1 disjoint). Peaks can be overtones. JSON also contains the 12 pitch-class weights
in C through B order, dominant bass class and both timelines. Change time is the strongest
redistribution of pitch classes within half a beat of the boundary. A positive delta means B changed
later after alignment. A missing delta means at least one side lacked a distinct change.
Attacks, long releases and overlapping voices can all shift these estimates.

## review

```sh
specscope review reference.wav render.wav --bpm 113 --downbeat 0.32 --max-lag 0.1 -o listening
```

**review** creates a new directory. Open `listening/index.html` in a browser. Use 1 and 2 to switch
sources and click any beat to loop up to four beats. B follows A's clock using the fitted playback
rate. This is a listening aid with browser-level sync. The directory includes **audio copies**
of both selected clips as 16-bit WAVs at their original sample rates. Keep it private for private material.

## timbre

```sh
specscope timbre reference.wav:3:4 render.wav:4:5 --hz 440 --json tone.json
```

**timbre** compares isolated tones. Supply the measured fundamental of A and optionally `--hz-b`
for B. Each harmonic level is relative to that clip's loudest partial. JSON includes both envelopes,
attack difference and up to 16 partial differences in dB (B minus A). Use a short clip starting just
before the attack. The partial estimator uses at most the first 1,048,576 samples.
