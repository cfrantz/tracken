# Tracken — a music tracker & notation editor

Tracken lets you **edit music as staff notation** and **arrange a composition like a
tracker** — small fragments of music (clips) placed and repeated along a timeline. It
targets both conventional MIDI/SoundFont composition and the kind of channel-oriented,
polyphony-on-a-monophonic-voice workflow familiar from classic sound-chip music.

The differentiator: a real notation editor (clefs, keys, meters, voices, dynamics,
articulations, tuplets, microtones) sitting on top of a tracker-style arranger, backed by
a command model with infinite undo and a lock-free audio engine.

> Status: early and evolving (`0.0.0`). The feature list below reflects what is actually
> implemented today; a [Roadmap](#roadmap) at the end lists what is planned but not yet
> built. Ongoing feature notes live in [`feature_ideas.md`](feature_ideas.md) and design
> write-ups in [`docs/plans/`](docs/plans/).

---

## Features

**Notation editing**
- One staff per part; treble / bass / percussion clefs, key signatures, and time
  signatures (including custom meters), each changeable mid-piece.
- Multiple voices per part, each with its own color; voices can be **hidden** from the
  staff (right-click a voice button) to declutter dense passages without affecting
  playback.
- Durations from whole notes down to **64th notes**, augmentation **dots**, and
  **tuplets** (triplet 3:2, quintuplet 5:4, septuplet 7:4).
- **Ties**, **glissando/slides**, **trills**, **dynamics** (pppp–ffff), and
  **articulations** (staccato, accent, tenuto, marcato, fermata).
- **Enharmonic respelling** — respell a note in place (C♯ ↔ D♭) without changing its
  pitch or sound.
- Automatic accidental engraving (per-measure state, courtesy naturals, key awareness).

**Pitch & instruments**
- Fully **spelled pitches** (step + accidental + octave), so enharmonic intent is
  preserved in the document, not re-derived from a MIDI number.
- **Microtonal** support: a per-note cents offset realized as a pitch bend.
- **Configurable instruments**: articulations map to a SoundFont bank/program, selected
  by the instrument default or by **technique text** in the score (e.g. a "Violin" whose
  `pizz.` marking switches program).
- **Transposing instruments**: an instrument can sound a fixed number of semitones from
  its written notation (e.g. a bass written at pitch but sounding an octave lower).

**Percussion**
- Percussion tracks on **MIDI channel 9** using the General MIDI drum map, with per-drum
  staff rows and x / circle-x / diamond noteheads.
- A **drum palette** and home-row drum entry with audition.

**Virtual Polyphony Groups (VPGs)**
- Gang several monophonic channels together so a group can express polyphony on a single
  staff — useful for classic sound chips and for microtonal writing that spreads pitches
  across channels. Each VPG member carries its own voice color.

**Annotations & MIDI control**
- **Text events**: freely positioned annotation boxes with configurable font size,
  background/outline color and alpha, outline thickness, and an optional multi-jointed
  **leader line** (draggable endpoints and joints) pointing into the score.
- **Program-change** boxes (change instrument at a point in time, optionally per voice)
  and **CC / effect** boxes (named continuous-controller picker + value) placed in the
  score.

**Arranger**
- Place clips on a timeline; bind a clip's parts to tracks; apply a per-placement
  transpose. Horizontal spacing is adjustable.

**Playback**
- SoundFont synthesis (bundled `GeneralUser_LV2.sf2`) through a cross-platform audio
  callback. Play a single **fragment** or the whole **composition**, with follow-along
  notation and a moving playhead.

**Editing model & files**
- Every action is a command object → **infinite undo/redo**, plus copy / cut / paste /
  select-all.
- **Snap-to-grid** editing down to 1/64-note divisions.
- Docking UI whose panel layout persists across runs.
- Projects save as JSON (`.tracken`).

---

## Technology stack

| Area | Choice |
|------|--------|
| Language | Rust (2021 edition), a 3-crate Cargo workspace |
| GUI | [`imgui-rs`](https://github.com/imgui-rs/imgui-rs) (immediate-mode), rendered via `glow` / `glutin` / `winit` |
| Notation font | **Leland** (SMuFL-compliant); Font Awesome for transport icons |
| Audio I/O | [`cpal`](https://github.com/RustAudio/cpal) (cross-platform) |
| Synth backend | [`rustysynth`](https://github.com/sinshu/rustysynth) SoundFont synthesizer |
| Audio ↔ UI handoff | Lock-free: `rtrb` ring buffer + `arc-swap` (no locks in the audio callback) |
| Musical time | `num-rational` — exact rational beats, no tick rounding |
| Serialization | `serde` / `serde_json` |
| Misc | `indexmap`, `slotmap`, `smallvec`; `rfd` (native file dialogs), `directories` (config paths), `image` (toolbar glyphs) |

**Workspace layout**
- **`tracken-core`** — the model and music engine: pitches, notes, staves, clips,
  arrangement, the command system, notation **layout** (engraving), and **compile**
  (notation → timestamped MIDI events). No GUI or audio.
- **`tracken-engine`** — the audio backend: the `Backend` trait, the rustysynth
  SoundFont implementation, and the `cpal` playback thread.
- **`tracken-app`** — the `imgui` application: panels, toolbars, input handling, and
  rendering the layout produced by core.

---

## User manual

### Prerequisites & running

You need a Rust toolchain (`rustup`). On **Linux**, native file dialogs use GTK 3, so
install its development package (e.g. `gtk3-devel` / `libgtk-3-dev`).

Run from the **repository root** — assets (font, SoundFont, glyph images) are loaded from
`./assets`:

```sh
cargo run -p tracken-app            # debug
cargo run -p tracken-app --release  # smoother audio/UI
```

The window opens with an empty project. Sample pieces are included in the repo root
(`mary.tracken`, `six-4ths.tracken`, `mannfish_5over3.tracken`, `z2-palace.tracken`) —
open one via **File → Open…**, or use **File → New Demo** for a generated example.

Panel layout (dock positions, sizes) is saved to your config dir
(`~/.config/tracken/imgui.ini` on Linux) and restored on the next run.

### The workspace

Tracken is a set of dockable panels — the **notation editor** (the open clip, with a
toolbar), the **arranger** (clips on a timeline), and the **Tracks** and **Instruments**
panels. Drag tab bars to rearrange or float panels.

The **File** menu offers: New, New Demo, Open…, Save (`Ctrl+S`), Save As…, and **Set
SoundFont…** (choose a different `.sf2`).

### Notation toolbar

Above the staff: **duration** buttons (whole → 64th, shown as note glyphs), a **dots**
toggle, a **tuplet** combo, a **Grid** selector (No grid, 1/4 … 1/64) that sets both the
gridlines and the snap step, a **Spacing** slider, the **Voice** buttons (V0, V1, … in
each voice's color), and the current input octave.

### Keyboard input

The home row is a one-octave piano; the number row sets durations. Note-entry keys apply
when the notation editor has focus.

**Home-row piano** (semitone offset from the current octave's C):

```
 white keys :  Z=C  X=D  C=E  V=F  B=G  N=A  M=B
 black keys :  S=C♯ D=D♯      G=F♯ H=G♯ J=A♯
```

| Key(s) | Action |
|--------|--------|
| Home-row letters | Play/insert a pitch (chord: hold multiple) |
| `Shift` / `Alt` (with a piano key) | Shift that note an octave up / down |
| `1` `2` `3` `4` `5` | Duration: whole, half, quarter, eighth, sixteenth |
| `.` | Cycle augmentation dots (0 → 1 → 2) |
| `,` | Cycle tuplet (none → 3:2 → 5:4 → 7:4) |
| `←` / `→` | Move the cursor between events |
| `↑` / `↓` | Transpose selection ±1 semitone (`Shift` = ±1 octave) |
| `'` (apostrophe) | Respell the selection enharmonically (C♯ ↔ D♭) |
| `T` | Toggle a tie to the next note |
| `Backspace` / `Delete` | Delete the selection (notation, or a placement if the arranger is focused) |
| `Ctrl+Z` / `Ctrl+Shift+Z` or `Ctrl+Y` | Undo / redo |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / cut / paste |
| `Ctrl+A` | Select all |
| `Ctrl+S` | Save |

> Note: because the letters are the piano, respell is bound to `'` rather than
> MuseScore's `J` (which here plays A♯).

### Mouse & context menus

- **Click** a note to select it; **drag** vertically to change its pitch (diatonic
  step), horizontally to move it in time.
- **Right-click a note** → dynamics, articulations, gliss-to-next, **Respell
  (enharmonic)**, and **Pitch offset…** (microtonal cents).
- **Right-click the staff (empty space)** → add a **text event**, a **program change**,
  or a **CC / effect** box.
- **Right-click a voice button** → **Hide voice / Show voice** (hidden buttons appear
  darkened; hiding is display-only and never changes playback).
- **Arranger**: drag a clip to move it in time or remap it to another track;
  **right-click a placement** → transpose or delete.

### Percussion tracks

When the active part is a percussion track, a **drum palette** appears; clicking a drum
selects and inserts it, and the home-row keys map to common drums (kick, snare, hats,
toms, cymbals) with audition. Notes render on standard drum rows with the appropriate
noteheads.

### Instruments

In the **Instruments** panel, edit an instrument's name, its **Transpose** (sounding
offset in semitones — e.g. `-12` for an octave-lower bass), and its **articulations**.
Each articulation maps to a SoundFont preset and is triggered either as the instrument's
default or by matching **technique text** placed in the score.

### Playback

Use the transport to play the current **fragment** or the whole **composition**;
notation follows along with a moving playhead. Pause resumes from the same spot.

---

## Roadmap

Not yet implemented (tracked in [`feature_ideas.md`](feature_ideas.md)):

- **MIDI controller input** and **live input** (metronome/click track, optional
  quantization).
- **Tempo map** editing (changing tempo over a piece).
- Additional notation symbols: **hairpins** (cresc./dim.) and **octave lines**
  (8va/8vb/15ma/15mb).
- Additional sound-chip **backends** (e.g. NES 2A03, Commodore SID) via the existing
  `Backend` trait.
- **MIDI export**, an overall **editor zoom**, per-track/voice **default MIDI
  properties**, and **track-height** resizing.

---

## License

Licensed under either of MIT or Apache-2.0 at your option.
