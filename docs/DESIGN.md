# Tracken — Design

A music tracker & editor that lets you **edit music as notation** (in self-contained
fragments) and **arrange those fragments tracker-style** on a 2D (track × time) timeline.

This document captures the refined specification and the data model. It is a living
design doc; the architecture and implementation plan are developed separately.

---

## 1. Refined specification — decisions locked

- **Clips are notation-canonical.** Music content lives as notated *fragments* (clips),
  authored once, stored in a clip library, and placed many times on the timeline. The
  notation editor edits clips; the *fragment arranger* places them.
- **Clips are multi-part and sparse.** A clip carries one or more parts (e.g. guitar +
  bass together) and need not cover every track in the piece. Instrument and percussion
  clips can be authored and arranged independently.
- **Arranger = "Framing A" (instrument-centric).** The arranger's vertical axis is
  **Tracks**. A placement renders as linked segments across the lanes its parts target.
  - **Time is shared across a placement** (a clip is one fragment — all its parts start
    together). **Track is remappable per part.** Per-placement chromatic transpose.
  - Cohesive single block when parts land on adjacent default tracks; **linked segments**
    (shared color, name, link badge, group-highlight) when parts are scattered. The clip's
    musical content is never "unlocked" — only its arranger footprint splits.
  - Double-clicking any segment opens the whole clip (all parts) in the notation editor.
- **Timing: rational source + project PPQ.** Note onsets/durations are exact rationals
  (quarter-notes); the project carries a PPQ resolution used for playback, grid snapping,
  and (later) chip-frame quantization.
- **Tempo is global; meter is per-clip and display-only.** The composition owns a global
  tempo map (quarter-note BPM, optional ramps). Each clip carries its own meter map purely
  for barlines/beaming. This mirrors how trackers decouple real-time rate from grouping.
- **v1 backend: SoundFont/MIDI** via `rustysynth` + `cpal`. Chips (2A03, SID) and raw MIDI
  out are modeled but deferred.

### Virtual Polyphony Groups (VPG)

The novel concept: gang multiple monophonic channels so one notated staff can express
polyphony, mapping deterministically onto constrained hardware (classic sound chips) — and,
as a natural side effect, onto per-channel-bend microtonal MIDI.

- A **Track is always one lane = one staff.** What varies is its *backing*: a single
  channel (naturally polyphonic, e.g. SoundFont) or a **VPG** = an ordered pool of member
  channels.
- A **VPG with M members is exactly M monophonic voices**, each bound **1:1** to a member
  (voice *i* → member *i*) — deterministic, authored, no runtime allocator.
- A **chord on a VPG staff is simultaneity** — the M voices each sounding a note on the
  same beat. This maps directly onto how a chip chord physically works.
- **Color = voice = member channel.** Noteheads are colored by voice so the composer reads
  channel assignment directly off the staff. A small legend documents it.
- **Microtonal MIDI falls out for free:** members are N copies of one program, each voice's
  channel carries its own pitch bend (driven by `Pitch.cents`).

**Note entry on a VPG staff** is best-effort auto-assignment at *edit* time, baked into the
note's stored voice (so the result is fully deterministic):

- On insert, assign the **lowest-index free voice** over the new note's `[onset, onset+dur)`
  interval (ties/sustains count).
- If no voice is free, **reject** the note with a ghost + reason that names the blockers —
  either *simultaneity* (every voice has an onset at this beat) or *sustain block* (a longer
  note from an earlier beat overlaps).
- Blocking is **strict** (the notated duration is sacred). A per-note explicit override
  (`cut_prev`) provides deliberate retrigger/steal behavior; it is never silent.
- Notes are freely reassignable to another voice afterward.

---

## 2. Data model

Conventions: exact rational timing; stable typed IDs everywhere (clean undo + JSON
serialization); `// v1` vs `// future` mark first-build scope vs anticipated extensions.

```rust
// ============ Timing ============
type Rat = num_rational::Rational64;       // exact; no rounding drift
struct MusicalTime(Rat);                   // quarter-notes from a reference origin
struct MusicalDuration(Rat);               // quarter-notes
struct Ppq(u32);                           // project resolution (e.g. 960); ticks = pos * ppq

struct TempoMap { points: Vec<TempoPoint> }       // sorted; implicit point at 0
struct TempoPoint {
    pos: MusicalTime,
    bpm: f64,                              // quarter-note BPM at/after pos
    curve: TempoCurve,                     // Step (default) | LinearTo(next)  // ramps = accel/rit
}

// ============ Composition (root, = the JSON file) ============
struct Composition {
    meta: ProjectMeta,                     // title, author, timestamps
    ppq: Ppq,
    tempo_map: TempoMap,                   // global, by musical time
    tracks: IndexMap<TrackId, Track>,      // arranger vertical axis, ordered
    instruments: IndexMap<InstrumentId, Instrument>,  // embedded => file is self-contained
    clips: IndexMap<ClipId, Clip>,         // the clip library
    arrangement: Arrangement,              // placements on the timeline
}

// ============ Tracks & Instruments (playback destination) ============
struct Track {
    name: String,
    instrument: InstrumentId,
    backing: TrackBacking,
    state: TrackState,                     // mute, solo, gain, pan
}
enum TrackBacking {
    Single(ChannelSpec),                   // naturally polyphonic (SoundFont) or plain mono
    Vpg(VirtualPolyphonyGroup),
}
struct VirtualPolyphonyGroup {
    members: Vec<VpgMember>,               // index i == voice i (deterministic, 1:1)
}
struct VpgMember {
    channel: ChannelSpec,
    label: String,                         // "Pulse 1"
    color: Color,                          // <-- the voice color shown in the notation editor
    caps: ChannelCaps,                     // future: pitched/noise/etc. for chip compatibility
}
struct ChannelSpec {                       // backend-agnostic destination
    backend: BackendId,                    // v1: a SoundFont backend instance
    midi_channel: u8,                      // v1 MIDI/SoundFont; chips reinterpret this
}

struct Instrument {
    name: String,
    default_articulation: ArticulationId,
    articulations: IndexMap<ArticulationId, Articulation>,  // Violin: arco/pizz/tremolo...
}
struct Articulation {
    name: String,                          // "pizz."
    trigger: ArticulationTrigger,          // technique text / explicit selection
    midi: MidiArticulation,                // v1: bank+program (+ optional keyswitch, fixed CCs)
}
struct MidiArticulation { bank: u16, program: u8, /* keyswitch, transpose, cc presets */ }

// ============ Clips (notation-canonical content library) ============
struct Clip {
    name: String,
    meter_map: MeterMap,                   // shared barline grid for all parts (DISPLAY ONLY)
    length: MusicalDuration,               // explicit; may exceed content (trailing space)
    parts: IndexMap<PartId, Part>,
    default_binding: Vec<DefaultBind>,     // part -> track, captured at authoring
}
struct Part {                              // an abstract slot == one staff
    name: String,                          // "lead", "bass"
    kind: PartKind,                        // Pitched | Percussion | DrumMap (binding compat)
    voice_count: u8,                       // expected polyphony (must be <= target VPG members)
    staff: Staff,                          // (future: Vec<Staff> for grand-staff instruments)
}
struct Staff {
    clef: Clef,
    default_key: KeySignature,
    voices: IndexMap<VoiceId, Voice>,      // voice i color/binds to VPG member i
    events: Vec<StaffEvent>,               // positioned: clef/key changes, raw MIDI, technique text
}
struct Voice {
    index: u8,                             // 0..M ; drives color & VPG member binding
    elements: Vec<Element>,                // time-ordered; monophonic when on a VPG
}
enum Element { Note(Note), Rest(Rest) }
struct Note {
    id: NoteId,
    onset: MusicalTime,                    // quarters from staff start
    duration: MusicalDuration,
    pitches: SmallVec<[Pitch; 1]>,         // 1 = note; >1 = chord (Single-backed staves only)
    tie_to_next: bool,                     // sustain across boundary
    articulation: Option<ArticulationId>,  // overrides part default
    markings: Vec<Marking>,                // staccato, accent, dynamic, slur ref, ...
    cut_prev: bool,                        // <-- the explicit strict-override (retrigger/steal)
}
struct Pitch {                             // spelled, so F# != Gb is preserved
    step: Step,                            // C D E F G A B
    alter: i8,                             // semitone accidental -2..+2
    octave: i8,
    cents: Option<i16>,                    // microtonal deviation -> per-channel bend (via VPG)
}
struct Rest { onset: MusicalTime, duration: MusicalDuration }

enum StaffEventKind {
    ClefChange(Clef),
    KeyChange(KeySignature),
    TechniqueText(String),                 // selects an articulation
    RawMidi { target_voice: Option<u8>, msg: MidiMessage },  // arbitrary CC/PB/program/sysex
}

// ============ Arrangement (the fragment arranger) ============
struct Arrangement { placements: IndexMap<PlacementId, Placement> }
struct Placement {
    clip: ClipId,
    start: MusicalTime,                    // global; ALL parts share this (time-locked)
    bindings: Vec<PartBinding>,            // omit a part => it's silent here (partial/sparse)
}
struct PartBinding {
    part: PartId,
    track: TrackId,                        // remappable per placement (Framing A)
    transpose: i8,                         // chromatic semitones (v1); diatonic+key later
    // voice i -> VPG member i is implicit by index
}
```

### Computed, never stored (deliberately kept out of the model)

- **VPG occupancy / entry rejection** — derived from each voice's `onset+duration` intervals
  (incl. ties). Strict blocking; `cut_prev` is the explicit override.
- **Arrangement collisions** — two placements feeding the same Track over overlapping time;
  same interval logic, one level up.
- **Barlines / beam groups** — derived from `Clip.meter_map`.
- **Real-time schedule** — `MusicalTime` → ticks (`* ppq`) → seconds (integrate `tempo_map`),
  per backend.

### Standard-piece defaults (chosen; open to revision)

1. **Voice-centric model with derived barlines** (vs measure-container). Best fit for
   rational timing + occupancy; notes need not exactly fill a measure.
2. **Tempo = quarter-note BPM**, ramps optional; meter purely display, per clip.
3. **Spelled pitch + optional `cents`** — preserves enharmonic spelling; `cents` is the
   microtonal MIDI hook.
4. **Partial binding = silent**; transpose is **chromatic** for v1.
5. **Instruments embedded in the file** (self-contained), sourced from app-level libraries;
   SoundFont referenced by path/id.
6. **One staff per Part** for now; grand-staff/multi-staff instruments deferred.
7. **Command/undo & file format**: every edit is a `Command` producing an inverse (infinite
   undo via an inverse journal); file = serde-JSON of `Composition`. Detailed in architecture.

---

## 3. Application architecture

The spine of the app is the boundary between a rich, mutable editing world and a hard
real-time audio callback that cannot lock, allocate, or block. The governing rule:
**the audio thread never touches `Composition`** — it only reads an immutable, pre-compiled
`Performance` snapshot.

### Thread model — two threads, one immutable handoff

```
   UI / EDIT THREAD                         AUDIO CALLBACK (cpal, hard RT)
 ┌──────────────────────┐                 ┌──────────────────────────────┐
 │ Composition (mutable) │                 │ sequencer cursor + transport │
 │   ▲ Commands          │   arc_swap      │   reads Arc<Performance> ─────│──┐
 │   │ (apply + inverse) │  ───────────▶   │   emits events in [t, t+buf) │  │
 │ Undo/redo journal     │  Arc<Performance>│            │                 │  │
 │   │                   │   (immutable)   │            ▼                 │  │
 │ compile() ────────────│                 │   rustysynth.render() ──▶ out │  │
 │ imgui render + layout │                 └──────────────────────────────┘  │
 │ live input ───────────│──── rtrb ring buffer (timed input events) ────────┘
 └──────────────────────┘   ◀──── rtrb ring buffer (playhead pos, meters) ───
```

- **`Composition`** lives on the UI thread, mutated *only* through **Commands** (each
  produces its inverse → infinite undo journal). After a command, recompile.
- **`compile()`** flattens the arrangement (placements × bindings × transpose, clips →
  voices → notes, articulation → program, tempo map → sample-frame timing) into a
  **`Performance`**: a flat, time-sorted list of timestamped backend events. v1 does a
  **full recompile per edit** (cheap); incremental/region recompile only if needed later.
- The new `Performance` is handed across via **`arc_swap`** — an atomic pointer swap, no
  locks. The callback `load()`s the current `Arc<Performance>` each buffer (RT-safe).
- **The sequencer runs inside the audio callback.** Each buffer it advances the playhead,
  cursors into the `Performance` for events in the sample window, feeds `rustysynth`, and
  renders. Sample-accurate, no third thread.
- **Editing during playback** just produces a new snapshot; audio keeps playing the old one
  until the swap lands. No glitches, no shared mutable state.

### Audition (note-entry / live input)

Hearing entered notes does **not** wait on `compile()`. It rides the **direct live-input
ring buffer** to the callback, so entry is instant regardless of recompile latency.

- **Shared lowering:** one routine turns a note into `PerfEvent`s — applying transpose,
  articulation→program, VPG voice→member channel, microtonal `cents`→pitch-bend — and is
  used by **both** `compile()` and audition. So an auditioned note plays on the correct VPG
  member channel, chord entry auditions the simultaneity, and bends are applied — identical
  to arranged playback. No second, drifting code path.
- Audition routes through the part's **default-binding** instrument/articulation (preview
  instrument if unbound).
- **Duration:** note-on on key-down, note-off on key-up (performance feel); the *stored*
  duration is the selected rhythmic grid value, independent of hold time.

### Backend abstraction

```rust
trait Backend {
    fn handle_event(&mut self, ev: &PerfEvent);            // note on/off, CC, program, pitch-bend
    fn render(&mut self, out: &mut [f32], frames: usize);  // SoundFont/chip: fill samples
}
```
`rustysynth` is the v1 impl on the audio thread. Future MIDI-out is a degenerate sink
(dispatch + render silence); chip emulators (2A03/SID) implement the same trait and render
samples — where `VpgMember.caps` and frame-quantization matter.

### Channel budgeting

SoundFont/`rustysynth` exposes **16 MIDI channels**, but abstract destinations
(tracks × VPG members, plus per-note channels in the microtonal case) can exceed 16.
`compile()` runs a **channel-allocation pass** mapping destinations onto the pool — reusing
channels across non-simultaneous destinations, stealing when oversubscribed — and **reserves
a small block (2–3 channels) for audition** so entry always has somewhere to play.
v1 = **single `rustysynth` instance, 16-channel pool with allocation/stealing**; the
escalation path (if ever needed) is multiple summed instances.

### Notation rendering over imgui

imgui has no notation widget, so this is bespoke. A **layout engine** (pure, in `core`,
testable headless) consumes a clip and produces a `Layout` — positioned SMuFL glyphs
(Leland, in the imgui font atlas), staff lines, beams, stems — plus a **hit-test map**
(screen rects → `NoteId`/element) for selection/editing. The renderer walks the `Layout`
and issues imgui draw-list calls. Voice color comes from VPG member colors. Engraving is
**pragmatic, not engraving-grade** (readable spacing, basic beaming/accidentals/ties).

### Crate layout (workspace)

```
tracken-core     // data model, Commands+undo, compile()+lowering, notation layout engine — no GUI/audio
tracken-engine   // Performance, sequencer, Backend trait, rustysynth backend, cpal glue
tracken-app      // imgui shell, editors (notation / arranger), input, prefs, file dialogs
```
A GUI/audio-free `core` keeps the model, commands, compilation, occupancy logic, and
notation layout unit-testable headless.

---

## 4. GUI layout & assets

### Window layout (from the original `gui.png` mockup, reconciled with this design)

- **Single window**: notation editor (top) + fragment arranger / composition timeline (bottom).
- **Fragment tabs** across the top; a tab can be **duplicated to view one fragment while
  editing another**.
- Notation editor **left gutter**: per-track editable name + volume slider; color bands
  group related tracks.
- **Two transports**: a *Fragment/Track* transport (audition the open fragment) and a
  *Composition* transport (play the whole arrangement).
- **Scroll**: horizontal scrollbar scrolls only the notation area; vertical scrolls track
  names + notation together.

### VPG representation

A VPG is **one Track / one staff** whose backing is a pool of member channels; the members
need a GUI home for control, but the notation does not fragment.

- **Default — merged staff:** single color-coded staff (color = voice = member channel). The
  left gutter shows a **VPG bracket** + **expandable member sub-rows** (color swatch, label,
  mute/solo, per-member volume, and per-member instrument/articulation later for the
  heterogeneous chip case). Members live in the gutter; the staff stays single.
- **Optional — split rows:** a per-track toggle renders one staff row per member, bracketed
  (the mockup's look). Same voices, same edits, same auto-assign/occupancy rules — only a
  second layout pass. Merged-first in Phase 3, split as a fast-follow.

### Fonts & assets (user-provided, under `assets/`)

- **Leland** — SMuFL music-notation font (notation glyphs); mapped via its `glyphnames`
  metadata.
- **A SoundFont (`.sf2`)** — `rustysynth` playback (v1 backend).
- **Font Awesome 5 (free)** — UI toolbar / command icons (v5 preferred over newer releases).
