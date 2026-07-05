
# Tracken: Percussion tracks (GM drum kit — notation, palette input, channel-9 playback)

> Self-contained plan (file:line refs verified 2026-07-05, branch
> `phase-4-instruments`, after commit 155d642). Commit this doc first as
> `docs/plans/percussion.md`.

## Goal

Let the user add a **percussion track**: a 5-line drum staff (percussion clef) whose
notes are GM drum sounds played on MIDI channel 9. A **drum palette** of named buttons
appears when the active part is percussion; clicking a button selects that drum and
inserts it at the cursor, and the home-row piano keys remap to common drums. Notation
follows standard drumset engraving: per-drum staff rows, x/circle-x/diamond noteheads
for cymbals, hands up-stem (voice 0) and feet down-stem (voice 1).

**Settled decisions:** fixed built-in GM drum map (no per-track editing); palette +
keyboard input; curated ~16-drum palette; full GM 35–81 table backs rendering/playback
of any key.

**Verified facts (settled — cite, don't re-derive):**
- Leland.json HAS `noteheadXBlack`, `noteheadCircleX`, `noteheadDiamondBlack/Half/Whole`;
  it LACKS `noteheadXWhole`/`noteheadXHalf` → X-shape drums at half/whole durations fall
  back to diamond heads (standard engraving practice).
- rustysynth 1.3.6 (verified in the crate's `channel.rs`): channel 9 is hardwired
  percussion; `set_bank(v)` adds 128 on that channel. So the drum-kit articulation
  stores **bank 0** (not 128); `program` selects the kit (GeneralUser: 0=Standard,
  8=Room, 16=Power, 24=Electronic, 25=TR-808, 32=Jazz, 40=Brush, 48=Orchestra). The
  existing Program-before-every-NoteOn compile path works on channel 9 with zero
  engine changes. `soundfont_presets()` lists kits as bank-128 presets, so the preset
  picker maps 128→0 on commit.
- `PartKind::DrumMap` is referenced only at its definition (clip.rs:36) — safe to delete.
- `held: HashMap<i32, (u8, u8)>` (app.rs:293) — drum MIDI keys fit the existing chord
  machinery as-is.

## Current state (verified)

- `PartKind { Pitched, Percussion, DrumMap }` (tracken-core/src/clip.rs:32-37):
  `Percussion`/`DrumMap` inert — nothing constructs or matches them. `DrumMap` never
  serialized → serde-safe to delete.
- `Clef::Percussion` half-wired: glyph U+E069 (smufl.rs:221,298), clef_y 2.0
  (layout.rs:1316), key sig suppressed (layout.rs:1345, 1375-1378), clef picker offers
  it (editor.rs:17-23), `key_at` returns C major (app.rs:1680-1682), toolbar key popup
  disabled (app.rs:1005-1015), gutter hides Key menus (editor.rs:472, 491).
- `pitch_y(clef, pitch)` (layout.rs:967-980) returns flat 2.0 for percussion.
- Noteheads duration-only: `classify(dur)` (layout.rs:1009-1037) →
  `NoteheadWhole/Half/Black`; emission loop (layout.rs:551-580) computes note-level
  `head`/`nw`, per-pitch `ys`. `FontMetrics::notehead_width` (layout.rs:118-124) knows
  three widths.
- **Accidental bug-in-waiting**: `accidental_plan` (layout.rs:1398-1442) treats
  percussion as C major but still emits accidentals — a hi-hat stored as
  `spell_midi(42)` = F#2 would draw a sharp. Percussion must emit none.
- Stems: `emit_single` (layout.rs:1176-1196): multi-voice → voice 0 up / voice 1 down
  (layout.rs:1184) — exactly the drumset hands/feet convention. `emit_beam_group`
  (layout.rs:1202) beams within a voice.
- `Glyph::ALL` is `[Glyph; 70]` (smufl.rs:93-164) feeding the font atlas
  (tracken-app/src/main.rs:74-77). New glyph = variant + ALL entry + count bump +
  `codepoint()` + `smufl_name()` arms. Coverage test
  `leland_json_covers_glyphs_we_use` (layout.rs:2163) lacks `PercussionClef` — add it.
- Compile: `channel_for` (compile.rs:57-66); `lower_note` (compile.rs:109) emits
  Program + PitchBend(0) + NoteOn/Off per pitch via `pitch.midi()`
  (compile.rs:173-183). PitchBend-0 reset on ch 9 is harmless. `spell_midi(k).midi()
  == k` by construction (pitch.rs:62, 75-109).
- Note entry: `HOME_ROW` (app.rs:77-90) → `handle_keys` (app.rs:1474; txn "input"
  begins :1577, commits in `finish_chord` :1620) → `pitch_for` (:1910) →
  `add_chord_note` (:1968; non-VPG inserts into `active_voice`, chords accumulate via
  `chord_single_note` :2009-2016; missing voices created via `AddVoice` :1993-2000).
  Audition: `audition_for` (:3660) + `engine.send_live` (:1587-1590). Held-key map:
  `held: HashMap<i32, (u8, u8)>` (:293).
- Tracks: `next_free_channel` (roster.rs:83-94) picks lowest unused 0..16, does not
  reserve 9. `add_track_inner` (:349-375), `default_instrument` (:101-113), preset
  picker (:490-508, commits `MidiArticulation { bank: p.bank, .. }` at :504).
- Parts: `add_part` (editor.rs:569-586) hardcodes Treble + Pitched, one voice. Gutter
  "Add track" menu at editor.rs:412-426.
- Pitch-assuming verbs: `transpose_selected` (app.rs:2112), `apply_drag` (:2222,
  `transpose_diatonic` :2246), note context menu Trill/Gliss/"Pitch offset…"
  (:1308-1335), octave +/- toolbar (:966-974).
- `ChannelCaps.pitched` (track.rs:57-66) stays inert (see Non-goals).
- Serialization: no new serialized fields (`PartKind::Percussion` already in the
  enum) → no migration needed.

## Data model (core)

**Percussion-ness lives in two places with one creation flow:**
- **Part side**: `Part.kind == PartKind::Percussion` drives *input mode* (palette,
  home-row remap, editing guards); `staff.clef == Clef::Percussion` drives *layout*
  (layout sees only `Staff`). "Add percussion track" sets both. Setting only the clef
  via the gutter menu gives drum-styled rendering but piano input — acceptable edge.
- **Track side (convention, not schema)**: a percussion track is an ordinary
  `Single`-backed track on **midi_channel 9** with a "Drum Kit" instrument (one
  articulation, **bank 0** program 0). No new Track fields. Binding a percussion part
  to a melodic track (or vice versa) stays legal and simply sounds wrong — no
  enforcement in v1.
- **Note storage**: drum notes are ordinary `Pitch`es whose `midi()` equals the GM key
  (`spell_midi(38, C)` = D2 for snare). Compile/audition/copy/paste unchanged. Chords
  (kick+crash, one onset, one voice) use the existing `Note.pitches` SmallVec —
  percussion tracks are Single-backed, where chords are allowed (note.rs:45-48).
- **`PartKind::DrumMap` is deleted.**

New module **`tracken-core/src/drums.rs`**:

```rust
//! Fixed GM percussion map: key -> name, staff row, head shape, default voice.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadShape { Normal, X, CircleX, Diamond }

#[derive(Clone, Copy, Debug)]
pub struct DrumDef {
    pub key: u8,               // GM MIDI key (channel 9)
    pub name: &'static str,
    pub y: f32,                // staff-space y, pitch_y units (0.0 = top line)
    pub head: HeadShape,
    pub voice: u8,             // 0 = hands (up-stem), 1 = feet (down-stem)
}

pub const GM_DRUMS: [DrumDef; 47] = [ /* keys 35..=81, table below */ ];

pub fn drum(key: i32) -> Option<&'static DrumDef>;   // None outside 35..=81
pub fn drum_y(key: i32) -> f32;                      // fallback 2.0 (middle line)
pub fn drum_head(key: i32) -> HeadShape;             // fallback X (generic hit)
pub const CURATED: [u8; 16] =
    [36, 38, 37, 42, 44, 46, 45, 48, 50, 49, 51, 53, 52, 56, 39, 54];
```

**Authoritative GM table** (y: 0.0 = top line, +0.5 per position down, 4.0 = bottom
line; kit rows follow MuseScore/Gould convention; rows for exotic keys 60–81 are
pragmatic ledger rows — tweakable style constants):

| key | name | y | head | voice |
|---|---|---|---|---|
| 35 | Acoustic Bass Drum | 3.5 | Normal | 1 |
| 36 | Bass Drum 1 | 3.5 | Normal | 1 |
| 37 | Side Stick | 1.5 | X | 0 |
| 38 | Acoustic Snare | 1.5 | Normal | 0 |
| 39 | Hand Clap | -2.5 | Diamond | 0 |
| 40 | Electric Snare | 1.5 | Normal | 0 |
| 41 | Low Floor Tom | 3.0 | Normal | 0 |
| 42 | Closed Hi-Hat | -0.5 | X | 0 |
| 43 | High Floor Tom | 2.5 | Normal | 0 |
| 44 | Pedal Hi-Hat | 4.5 | X | 1 |
| 45 | Low Tom | 2.0 | Normal | 0 |
| 46 | Open Hi-Hat | -0.5 | CircleX | 0 |
| 47 | Low-Mid Tom | 1.0 | Normal | 0 |
| 48 | Hi-Mid Tom | 0.5 | Normal | 0 |
| 49 | Crash Cymbal 1 | -1.0 | X | 0 |
| 50 | High Tom | 0.0 | Normal | 0 |
| 51 | Ride Cymbal 1 | 0.0 | X | 0 |
| 52 | Chinese Cymbal | -2.5 | X | 0 |
| 53 | Ride Bell | 0.0 | Diamond | 0 |
| 54 | Tambourine | -1.5 | Diamond | 0 |
| 55 | Splash Cymbal | -2.0 | X | 0 |
| 56 | Cowbell | -1.0 | Diamond | 0 |
| 57 | Crash Cymbal 2 | -1.5 | X | 0 |
| 58 | Vibraslap | -2.0 | Diamond | 0 |
| 59 | Ride Cymbal 2 | 0.0 | X | 0 |
| 60 | Hi Bongo | 5.0 | Normal | 0 |
| 61 | Low Bongo | 5.5 | Normal | 0 |
| 62 | Mute Hi Conga | 6.0 | X | 0 |
| 63 | Open Hi Conga | 6.0 | Normal | 0 |
| 64 | Low Conga | 6.5 | Normal | 0 |
| 65 | High Timbale | 7.0 | Normal | 0 |
| 66 | Low Timbale | 7.5 | Normal | 0 |
| 67 | High Agogo | -3.0 | Diamond | 0 |
| 68 | Low Agogo | -3.0 | X | 0 |
| 69 | Cabasa | -3.5 | X | 0 |
| 70 | Maracas | -3.5 | Diamond | 0 |
| 71 | Short Whistle | -4.0 | Diamond | 0 |
| 72 | Long Whistle | -4.0 | CircleX | 0 |
| 73 | Short Guiro | -4.5 | X | 0 |
| 74 | Long Guiro | -4.5 | CircleX | 0 |
| 75 | Claves | -5.0 | X | 0 |
| 76 | Hi Wood Block | -5.0 | Diamond | 0 |
| 77 | Low Wood Block | -5.5 | Diamond | 0 |
| 78 | Mute Cuica | -5.5 | X | 0 |
| 79 | Open Cuica | -5.5 | CircleX | 0 |
| 80 | Mute Triangle | -6.0 | Diamond | 0 |
| 81 | Open Triangle | -6.0 | CircleX | 0 |

**Head → glyph mapping** (per duration class, given Leland's coverage):

| HeadShape | whole | half | quarter & shorter |
|---|---|---|---|
| Normal | NoteheadWhole | NoteheadHalf | NoteheadBlack |
| X | NoteheadDiamondWhole | NoteheadDiamondHalf | NoteheadXBlack |
| CircleX | NoteheadCircleX | NoteheadCircleX | NoteheadCircleX |
| Diamond | NoteheadDiamondWhole | NoteheadDiamondHalf | NoteheadDiamondBlack |

## Phase 1 — core: drum map, glyphs, percussion layout *(delegable to gemini)*

1. **drums.rs**: new module exactly as specced. Register in lib.rs following the
   existing `pub mod` pattern.
2. **smufl.rs**: add 5 variants after `NoteheadBlack` (:21) — `NoteheadXBlack`
   (U+E0A9), `NoteheadCircleX` (U+E0B3), `NoteheadDiamondBlack` (U+E0DB),
   `NoteheadDiamondHalf` (U+E0D9), `NoteheadDiamondWhole` (U+E0D8). Add to `ALL`, bump
   `[Glyph; 70]` → `[Glyph; 75]`, add `codepoint()`/`smufl_name()` arms. Font atlas
   picks them up automatically.
3. **layout.rs `pitch_y`** (:967-980): percussion arm →
   `return crate::drums::drum_y(pitch.midi());`.
4. **layout.rs head substitution**: `fn percussion_head(shape, base: Glyph) -> Glyph`
   implementing the mapping table. In the emission loop (:551-580), when
   `clef == Clef::Percussion` (the per-onset `clef` local at :557), use a per-pitch
   glyph `percussion_head(drum_head(p.midi()), head)` for the notehead push (:561),
   its width for dots (:573) and hit rect (:579); stem candidate keeps the note-level
   `nw` of the first pitch. Pitched path untouched.
5. **`FontMetrics::notehead_width`** (:118-124): `NoteheadDiamondWhole` → whole width,
   `NoteheadDiamondHalf`/`NoteheadCircleX` → half width; existing `_` arm covers the
   black variants.
6. **`accidental_plan`** (:1398): return an empty plan immediately for
   `Clef::Percussion` (drums never draw accidentals).
7. **Tests** (inline, layout.rs + drums.rs style ~:1850+):
   - drums.rs: table covers 35..=81 exactly once, ascending; every `CURATED` key
     resolves; every voice ∈ {0,1}; `drum_y`/`drum_head` fall back to 2.0/X for keys
     0 and 127.
   - Snare (38) lays out at y == 1.5 with `NoteheadBlack`; closed hi-hat (42) at
     y == -0.5 with `NoteheadXBlack` and **no accidental emitted**; open hi-hat (46) →
     `NoteheadCircleX`; ride bell (53) half note → `NoteheadDiamondHalf`; half-note
     hi-hat → `NoteheadDiamondHalf`.
   - Two-voice percussion staff (snare v0, kick v1): v0 stem up, v1 stem down.
   - Extend `leland_json_covers_glyphs_we_use` with `PercussionClef` + the 5 heads.
8. `cargo test --workspace` green, zero warnings.
   Commit: `Percussion: GM drum map + drum-row/notehead layout on percussion staves`.

## Phase 2 — model plumbing: percussion tracks/parts, channel 9, kit instrument *(delegable to gemini)*

1. **clip.rs**: delete `PartKind::DrumMap` (:36).
2. **compile.rs tests** (no compile code changes — that's the point):
   `percussion_note_plays_on_channel_9`: Single track on channel 9, articulation
   `{ bank: 0, program: 0 }`, part `{ kind: Percussion, clef: Percussion }`, one
   `spell_midi(38, C)` note → `Program{0,0}` + `PitchBend 0` + `NoteOn{key:38}` +
   `NoteOff`, all channel 9. Mirror `one_note_comp` (:493).
3. **composition.rs test**: `PartKind::Percussion` part round-trips to_json/from_json.
4. **roster.rs `next_free_channel`** (:83-94): skip channel 9
   (`.filter(|c| *c != 9)`).
5. **roster.rs creation**: `fn drum_kit_instrument(&mut self) -> InstrumentId` (reuse
   existing "Drum Kit" instrument or create: articulation "kit",
   `MidiArticulation { bank: 0, program: 0 }` — bank 0 because rustysynth adds +128 on
   ch 9); `add_percussion_track_inner()` like `add_track_inner` (:349) but name
   "Drums", drum-kit instrument, `midi_channel: 9` (always 9; drum tracks share it);
   "Add Drums##track" button in the tracks panel (:119) in its own transaction.
6. **editor.rs**: `add_percussion_part()` next to `add_part` (:569): one txn creating
   the percussion track + a Part `{ name: "Drums", kind: Percussion, voice_count: 2,
   staff: Staff { clef: Percussion, voices: [Voice 0, Voice 1] } }`, bound via
   `AddPart`. "New percussion track" item in the gutter Add-track menu (:412-415).
7. **roster.rs preset picker** (:490-508): when the chosen preset has `bank == 128`,
   commit `MidiArticulation { bank: 0, program: p.program }` (comment why). Display
   "current" match: acceptable v1 = map on commit only; combo preview falls back to
   `0:program` text when no bank-0 preset matches.
8. Build; manual check: "Add Drums" → channel-9 track with Drum Kit; new melodic track
   skips channel 9. Tests green, zero warnings.
   Commit: `Percussion: drum-kit tracks on channel 9 + percussion parts (2 voices)`.

## Phase 3 — drum palette + keyboard input + audition

1. **App state** (~app.rs:298): `active_drum: u8` (default 38);
   `fn active_part_is_percussion(&self) -> bool`.
2. **Palette row** (end of `toolbar` :842-1041 or its own strip): when percussion,
   render `selected_button`s (:4008) for `drums::CURATED` with short labels ("Kick",
   "Snare", "Stick", "CHH", "PHH", "OHH", "TomL", "TomM", "TomH", "Crash", "Ride",
   "Bell", "China", "Cow", "Clap", "Tamb"), full name as tooltip, selected =
   `active_drum`. Click = set `active_drum` **and** insert at cursor:
   `history.begin("input")` → `add_drum_note(cursor, key)` → ensure clip length →
   `commit` → advance cursor by `effective_duration()` → `recompute()`, plus live
   audition (Program, NoteOn vel 90, NoteOff — GM drums are one-shots). Hide the
   octave controls (:966-974) in percussion mode.
3. **`add_drum_note(onset, key: u8)`** (next to `add_chord_note` :1968): pitch =
   `spell_midi(key as i32, KeySignature::default())`; target voice =
   `drums::drum(key).voice` (fallback 0), **ignoring `active_voice`** (v1 rule — the
   hands/feet split is the point). Create missing `Voice` via `AddVoice` inside the
   open txn (mirror :1993-2000). If a note exists in that voice at `onset`, merge the
   pitch via `SetNote` (dedupe on `midi()`; look up by (voice, onset) — drums span
   voices, so the single-id `chord_single_note` accumulator doesn't fit). Else
   `InsertNote`. Return `audition_for(track, vidx, pitch)` (:3660, unchanged).
4. **Keyboard remap** (`handle_keys` :1574-1601): when percussion, replace the
   HOME_ROW loop with a `DRUM_KEYS` const:
   `Z→36, X→38, C→42, V→46, B→44, N→45, M→48, S→37, D→50, G→49, H→51, J→53`.
   Reuse the chord machinery verbatim: begin "input" on first press, `held` keyed by
   the drum key (i32 map — cast), `add_drum_note(chord_onset, key)`, live
   NoteOn/NoteOff on press/release, `finish_chord` (:1611) advances the cursor.
   Shift/Alt octave modifiers ignored in percussion mode.
5. Manual check (real display): palette appears on percussion part; click Kick → low
   space, stem down; Z+C together → kick+hihat across voices; hold X, tap C → chord
   group; playback audible; undo steps one entry at a time. Tests green, zero
   warnings.
   Commit: `Percussion: drum palette + home-row drum entry with audition`.

## Phase 4 — percussion-aware editing guards *(core helper delegable)*

1. **drums.rs `step(key: i32, delta: i32) -> i32`** (+tests): move between drum rows —
   sort `GM_DRUMS` by `(y, key)` visually bottom→top, find entry (fallback: nearest by
   y), step `delta` entries, clamp at ends. Tests: `step(38, 1)` climbs toward hi-hat
   rows, never leaves 35..=81; unmapped key lands mapped; clamps both ends.
2. **`transpose_selected`** (:2112): percussion parts →
   `spell_midi(drums::step(p.midi(), semitones.signum()), C)` — Up/Down move to the
   adjacent drum row instead of chromatic/octave transpose.
3. **`apply_drag`** (:2222): percussion parts → `steps` applications of `drums::step`
   instead of `transpose_diatonic` (:2246); horizontal time-drag unchanged.
4. **Note context menu** (:1284-1336): in percussion parts hide "Trill" (diatonic
   expansion meaningless), "Gliss to next" (pitch bends), "Pitch offset…" (cents).
   Dynamics + staccato/accent/tenuto/marcato/fermata stay (velocity/duration —
   compile.rs:123-139).
5. Optional polish: append " (drums)" to channel-9 track names in the part-binding
   combo (editor.rs:342-366) as a soft mismatch hint.
6. Manual check: arrows walk snare → toms → cymbals and stop; drag moves rows; context
   menu gated on drums only. Tests green, zero warnings.
   Commit: `Percussion: row-stepping transpose/drag + hide pitch-only verbs`.

## Delegation

Phases 1 and 2 are fully specced core/model work — delegate to gemini (worktree +
AGENT_BRIEF.md; symlink `assets/GeneralUser_LV2.sf2` into the worktree before running
the app). Phase 4's `drums::step` + tests delegable alongside. Phases 3 and 4's app
side are imgui-interaction-heavy — delegate only with the exact widget specs above and
review closely. Brief discipline: absolute worktree path; do NOT commit; no rustfmt of
untouched code; zero warnings; `cargo test --workspace` green; after each run check
BOTH trees for the diff.

## Non-goals

- Per-track / user-editable drum maps (settled: fixed GM table).
- `PartKind::DrumMap` semantics (variant deleted).
- Reading `ChannelCaps.pitched` in compile — the harmless PitchBend-0 reset stays;
  percussion gating is part-level UI only.
- Drum rolls (tremolo slashes), flams/drags, ghost-note parentheses, buzz notation.
- Head shapes beyond Normal/X/CircleX/Diamond; true `noteheadXWhole/XHalf` (Leland
  lacks them — diamond fallback is the documented substitute).
- Guarding per-placement `PartBinding.transpose` on percussion parts (user-visible,
  user-fixable).
- MIDI-in drum recording; one-line percussion staves.

## Completes

`feature_ideas.md` "Percussion Tracks". After Phase 4: fixed GM drum map in core,
drum-row/notehead engraving on percussion clefs, palette + home-row drum entry with
audition, channel-9 drum-kit tracks through the existing compile path, pitch-only
verbs gated.

**Final manual verification checklist** (after Phase 4, real display):
1. `cargo build` + `cargo test --workspace` green, zero warnings.
2. "Add Drums" → channel-9 track with "Drum Kit"; gutter → "New percussion track" →
   percussion clef staff, no key signature.
3. Z (kick, low space, stem down), X (snare, 3rd space), C (closed hi-hat, x-head
   above staff) — hands beam up-stem, kick stems down, no accidentals.
4. Palette: every curated button lands on its documented row/head; half-note ride
   bell = hollow diamond.
5. Playback audible (Standard Kit); switch articulation to program 25 (TR-808) via
   the preset picker and hear the change.
6. Up/Down + vertical drag walk drum rows; no Trill/Gliss/Pitch-offset in drum
   context menu; melodic parts unaffected.
7. Save, reload, undo/redo coherent.

## Known risks

- rustysynth behavior if a bank-256 preset lookup ever happens (only if the picker
  mapping is missed) — smoke-test kit selection during Phase 2.
- Exotic GM rows (keys 60–81) are pragmatic, not engraving gospel — tweakable.
- 16 palette buttons may wrap on narrow windows (known 636px portrait window) — allow
  wrapping rather than clipping.
