# Tracken: ornaments — bend range, trills, glissando

> **Fresh-session note.** Self-contained plan (file:line refs verified 2026-07-03,
> branch `phase-4-instruments`, after the quick-wins plan + cents-fallout fixes).
> Commit this document first as `docs/plans/ornaments.md`.

## Context

Trills and gliss/slides from `feature_ideas.md`, plus the configurable pitch-bend
range they need. **User decisions (settled — do not re-ask):**
1. Bend range becomes **24 semitones (±2400 cents)**, set via RPN; this also lifts the
   ±200 clamp on the per-note cents popup.
2. Trill playback alternates with the **diatonic-in-key upper neighbor** (key resolved
   from the staff, like dynamics/technique text are).
3. Gliss is **fully functional**: a pitch-bend ramp across the source note's duration.
4. One commit per phase; `cargo test --workspace` green + warning-free build each.

## Current state (verified)

- Engine: `tracken-engine/src/backend.rs` already forwards
  `PerfMsg::ControlChange { controller, value }` to
  `synth.process_midi_message(ch, 0xB0, ...)` (backend.rs:77-78); rustysynth 1.3.6
  implements RPN data entry for pitch-bend range natively (channel.rs
  `pitch_bend_range`, default 2 semitones, reset() restores the default). Stop sends
  CC123 + bend-center per channel (backend.rs:89-90) but does NOT reset RPN state.
- `compile::bend_of` (compile.rs:96) hard-codes ±2 semitones (`cents * 40.96`). Every
  note now (re)states its bend at note-on (reset-to-zero landed in 747ae3f) — gliss
  targets therefore self-correct.
- `lower_note` (compile.rs:106) takes `dynamic: Option<Dynamic>` resolved in
  `lower_part`, which already demonstrates the collect-sorted-events → resolve-per-note
  recipe (technique texts, dynamics). `seconds_at` converts any musical instant.
- `merge_tied` (compile.rs:164) carries `tie_to_next` forward when merging
  (compile.rs:182) — gliss needs the same treatment.
- Layout: `Marking`-based marks placement (artic pass with `stem_dirs`,
  `marking_order`); fermata is forced above the staff — trill follows that pattern.
  `GlissLine`-style outputs: model on `TieArc`/`StemLine` (struct + vec on
  `StaffLayout` + a loop in notation.rs `draw_layout`).
- App: `notectx` menu with generic `toggle_marking` (works for any new `Marking`
  variant); `toggle_tie` (app.rs:1922) is the pattern for a note-flag toggle; cents
  popup clamps at ±200 (app.rs `cents_popup`).
- Leland has `ornamentTrill` (U+E566); `Glyph::ALL` is `[Glyph; 55]`.

## Phase 1 — Configurable pitch-bend range (24 semitones)

1. `tracken-core/src/perf.rs`: `pub const BEND_RANGE_SEMITONES: i32 = 24;` (doc: the
   RPN range the engine programs; compile scales bends to it).
2. `compile.rs::bend_of`: value = `cents * 8192 / (BEND_RANGE_SEMITONES * 100)`
   (rounded, clamped ±8191). Update its doc comment.
3. Engine `backend.rs`: on `SoundFontBackend::new` AND after the stop/all-notes-off
   path, program all 16 channels: CC101=0, CC100=0, CC6=BEND_RANGE_SEMITONES,
   CC38=0, then CC101=127, CC100=127 (RPN null, good hygiene). Direct
   `process_midi_message` calls like the existing stop code.
4. App `cents_popup`: clamp becomes ±2400. (The layout label format is unchanged.)
5. Tests (compile.rs): `bend_of` scaling — 2400 → 8191/8192-ish (clamped), 100 →
   ≈341, 50 → ≈171; a `cents: Some(1200)` note emits PitchBend ≈ 4096.
6. Commit: `Pitch-bend range 24 semitones via RPN`.

## Phase 2 — Trills

1. `note.rs`: `Marking::Trill` variant (serde-compatible addition).
2. `staff.rs`: `impl KeySignature { pub fn alter_of(self, step: Step) -> i8 }` —
   sharps order F C G D A E B (+1 for the first `fifths` entries when positive),
   flats order B E A D G C F (−1 when negative). Refactor layout.rs's private
   `key_alter` to delegate to it (behavior identical; existing key-signature tests
   prove it).
3. `pitch.rs`: `pub fn diatonic_upper(p: Pitch, key: KeySignature) -> Pitch` — next
   step up (B wraps to C, octave +1), `alter = key.alter_of(step)`, `cents: None`.
   Test: in C major C4→D4 (+2 semis), E4→F4 (+1); in G major F#4→G4 (+1).
4. smufl.rs: `OrnamentTrill` (U+E566, "ornamentTrill"), `ALL` 55→56; extend the
   Leland coverage test.
5. layout.rs: `Marking::Trill` joins the artic candidates; like fermata it is
   **always above the staff**, ordered between marcato and fermata in
   `marking_order`. Test: trill glyph above the staff on both an up-stem and a
   down-stem note.
6. app.rs: "Trill" joins the `notectx` toggle list (generic `toggle_marking` — one
   array entry).
7. compile.rs: `lower_part` resolves the key per note (collect the staff's
   `KeyChange` events sorted by onset — same recipe as `texts`; base =
   `staff.default_key`) and passes `key: KeySignature` into `lower_note`. In
   `lower_note`, a note with `Marking::Trill` expands each pitch into alternating
   segments of 1/8 quarter (32nd notes) between the written pitch and
   `diatonic_upper(pitch, key)`, last segment truncated to the note's end; segment
   boundaries through `seconds_at`; velocity/bend/program handling per segment start
   as for a normal note (bend restated once at the trill start is fine). Staccato's
   halved duration applies to the whole span (use the existing `dur`).
   Tests: a quarter-note C4 trill in C major at 120bpm yields 8 segments alternating
   keys 60/62 with contiguous on/off times; F#4 in G major alternates 66/67.
8. Commit: `Trills: tr glyph + diatonic-in-key playback expansion`.

## Phase 3 — Glissando

1. `note.rs`: `Note.gliss_to_next: bool`, `#[serde(default)]` (mirrors
   `tie_to_next`); `Note::single` initializes false.
2. compile.rs `merge_tied`: carry `gliss_to_next` from the merged-in note exactly
   like `tie_to_next` (compile.rs:182).
3. layout.rs: `pub struct GlissLine { pub x0: f32, pub y0: f32, pub x1: f32,
   pub y1: f32, pub voice: u8 }` + `pub glisses: Vec<GlissLine>` on `StaffLayout`
   (+ lib.rs export). In the per-voice pass (model on how ties pair consecutive
   notes): a note with `gliss_to_next` whose **immediately next element in the voice
   is a note** emits a line from `(x + nw + 0.3, y of the first pitch)` to
   `(next_x - 0.3, y of the next note's first pitch)`; no line otherwise (rest
   follows, or last element). notation.rs: draw as a voice-colored `add_line`,
   thickness like stems. Test: two quarter notes with the flag emit one line with
   the expected endpoints; flag + following rest emits none.
4. app.rs: "Gliss to next" toggle in `notectx` with a checkmark when every target
   has it (model on `toggle_tie` + the marking-toggle checkmark idiom).
5. compile.rs: `lower_part` pairs each merged note with its successor's first-pitch
   midi (same voice) and passes `gliss_target: Option<i32>` into `lower_note`. When
   the note has `gliss_to_next` and a target: after the note-on bend, emit a ramp of
   16 PitchBend events at `dur/16` intervals from the note's own offset toward
   `(target − source) semitones` (as bend units, delta clamped to
   ±BEND_RANGE_SEMITONES), the last at the note's end. The following note restates
   its own bend (already guaranteed). Single-pitch v1: use each end's first pitch.
   Tests: C4→C5 gliss emits a monotonic ramp ending ≈ 12 semitones
   (`12 * 8192 / 24 ≈ 4096`) with the target note's bend back at 0.
6. Commit: `Glissando: line notation + pitch-bend ramp playback`.

## Verification

Per phase: `cargo test --workspace`, zero warnings. GUI/audio checks (user): cents
beyond ±200 audibly work (phase 1 changes the scale of ALL existing bends — old files
with cents now need the new engine, which is fine since both ship together); trills
sound at speed and read above the staff; gliss draws a line and sweeps smoothly;
same-channel polyphony caveat: a gliss/bend affects other notes sounding on that
channel (inherent MIDI; VPG members are per-channel mono and unaffected).
