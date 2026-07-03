# Tracken: key signatures, clef changes, key changes, meter editing

> **Fresh-session note.** This plan is self-contained: it records the current state of the
> code (file:line refs verified 2026-07-03, branch `phase-4-instruments`), the decisions
> already made with the user, and the implementation phases. First implementation step:
> commit this document as `docs/plans/notation-changes.md` so it lives with the repo.

## Context

The GUI rework (DAW-style editor with fragment tabs + per-staff gutter, docking, transport
seek) is complete. Next: let the user set clefs and key signatures per staff, and insert
clef/key/meter changes inside a fragment. The **data model already supports all of it** —
what's missing is layout/rendering, undo commands, and editing UI.

**User decisions (settled — do not re-ask):**
1. Changes (clef, key, meter) may be inserted at **measure boundaries only** in v1
   (the bar containing the edit cursor). Mid-measure clefs can come later.
2. Horizontal room is made by a **Spacing map owned by Layout** (see Phase 1) — the
   fixed-grid model becomes "pure function of onset **plus** furniture widths inserted at
   boundaries"; note edits still never reflow.
3. **Key-aware pitch spelling** (entry + transpose prefer flats in flat keys) is in scope
   as the final phase.
4. UI = **both**: gutter/tab context menus as the full editing surface, plus compact
   toolbar indicators showing (and popup-editing) the key & meter at the cursor.

## Current state (verified)

Model — ready, nothing to add:
- `tracken-core/src/staff.rs`: `Staff { clef: Clef, default_key: KeySignature, voices,
  events: Vec<StaffEvent> }`; `Clef::{Treble,Bass,Alto,Tenor,Percussion}`;
  `KeySignature { fifths: i8 }` (+ = sharps, − = flats); `StaffEventKind::{ClefChange,
  KeyChange, TechniqueText, RawMidi}` with `onset: MusicalTime`. All serialized
  (`events` has `skip_serializing_if empty`, so old files load fine).
- `tracken-core/src/clip.rs`: `MeterMap { points: Vec<MeterPoint> }`,
  `MeterPoint { pos: MusicalTime, numerator: u8, denominator: u8 }`; `meter_at`
  (clip.rs:67, **assumes sorted points**, no validation anywhere), `measure_len_at`,
  `bar_ceil`. Default = 4/4 at ZERO.
- Playback: clef/key are display-only. `compile.rs` consumes only `TechniqueText`
  (compile.rs:219-227) — **no compile changes needed**.

Layout (`tracken-core/src/layout.rs`, ~943 lines) — the work is here:
- Fixed-grid spacing: `proportional_x(onset) = NOTES_START + quarters*QUARTER_WIDTH`
  (layout.rs:367) and inverse `x_to_quarters` (layout.rs:372); `NOTES_START=6.0`,
  `QUARTER_WIDTH=6.0`, `TS_X=3.3`, `TS_DIGIT_W=1.7` (layout.rs:29-40). Everything
  (notes, rests, barlines, hit_rects, grid, cursor) derives x from it.
- Initial clef drawn at x=0.5 via `clef_glyph`/`clef_y` (layout.rs:631-648; Alto/Tenor
  share `Glyph::CClef` with different y — already correct).
- Mid-clip meter changes are already drawn but **overlap notes**: layout.rs:232-239
  places a mid-staff TS at `proportional_x(pos) + 0.4` (`push_time_sig`, layout.rs:599).
- Accidentals: **stateless** — every `alter != 0` pitch gets a glyph via
  `accidental_glyph` (layout.rs:650), no key/measure awareness, `AccidentalNatural`
  never emitted. Drawn at `x - accidental_w - ACCIDENTAL_GAP` (layout.rs:261-281).
- `pitch_y(clef, pitch)` (layout.rs:377-390) supports all five clefs already, but takes
  the staff's single clef — **no per-onset clef lookup**.
- `measure_starts` (layout.rs:432) + barlines (layout.rs:324-327) + beam grouping
  (`beam_beat`, layout.rs:619) + rest decomposition already follow the MeterMap, so
  meter edits propagate automatically once the map changes (`App::recompute` rebuilds
  the layout on every edit).
- Renderer (`tracken-app/src/notation.rs::draw_layout`): draws `GlyphInstance { glyph,
  x, y, voice: Option<u8> }` (None = staff-color furniture) — new glyphs flow through
  with **no renderer change**.
- Tests: assertion-based in layout.rs:708-943 (`staff_one_voice` helper at :749,
  `to_debug` dump at :686, `renders_time_signature` at :876,
  `leland_json_covers_glyphs_we_use` at :924 — **add new glyphs to this list**).

Glyphs (`tracken-core/src/smufl.rs`): sharps/flats/naturals/double-accidentals and
`TimeSig0..9` all exist. **Missing:** cue-size change clefs `gClefChange \u{E07A}`,
`cClefChange \u{E07B}`, `fClefChange \u{E07C}`. **Invariant:** `Glyph::ALL` is a fixed
`[Glyph; 32]` array (smufl.rs:49) that feeds the font-atlas ranges in
`tracken-app/src/main.rs:72-76` — new variants must be added to `ALL` (bump the length),
`codepoint()`, `smufl_name()`, and the leland-coverage test, or they render as tofu.

Entry spelling: `pitch_from_midi` (app.rs:1949) is sharps-only; transpose re-spells
through it (app.rs:1255). No key-aware helper exists in pitch.rs.

Spacing blast radius (call sites to rewire in Phase 1): ~13 uses in layout.rs; app side
= `notation.rs` grid loop (:68-85), `app.rs` canvas/`draw_overlays`
(cursor/playhead/selection previews), `set_cursor_from_x` (app.rs:968-ish, uses
`x_to_quarters`), `apply_drag`'s dq computation. The arranger uses its own `ARR_BEAT_PX`
mapping — untouched.

Codebase conventions (for a fresh session):
- Commands live in `tracken-core/src/command.rs`: `Command::apply` returns the inverse;
  `map_commands!` / `set_command!` macros for Composition-level maps; hand-written ones
  (e.g. `AddPart`/`RemovePart`, `AddPlacement`) for nested state. `History::begin/commit`
  groups transactions — **never nest `begin`** (it would drop the open txn's inverses).
  Tests mirror `remove_preserves_order_on_undo` (command.rs:~520).
- `tracken-app/src/editor.rs` and `roster.rs` are `#[path]` child modules of `app.rs`
  (declared app.rs:29-38) so they reach private `App` fields; cross-module helpers are
  `pub(super)` (e.g. `exec_set_track`, `add_track_inner` in roster.rs).
- UI idioms: `selected_button` (app.rs, accent-colored toggle), widgets clone the entity
  and execute one Set command per committed change, text inputs commit on
  `is_item_deactivated_after_edit`, `self.recompute()` after every model mutation,
  `validate_ui_state` (app.rs) repairs stale ids each frame. Drop imgui tab tokens
  before opening popups so popup ids stay out of the tab id scope (see editor.rs
  fragment_tabs). Gutter row context menu = `gutter_row_menu` (editor.rs), fragment tab
  menu = `fragment_context_menu` (editor.rs).
- Commits: imperative subject + explanatory body, ending
  `Co-Authored-By: Claude Fable 5 <noreply@anthropic.com>`. One commit per phase below.

---

## Phase 1 — Spacing refactor (zero visual change)

New in layout.rs:

```rust
pub struct Spacing {
    /// Left gutter before onset 0 (clef + key sig + initial TS). Was NOTES_START.
    pub gutter: f32,
    /// (boundary onset, extra width) pairs, sorted by onset; the gap opens at
    /// that onset and shifts everything at or after it right.
    pub inserts: Vec<(MusicalTime, f32)>,
}
impl Spacing {
    pub fn x(&self, onset: MusicalTime) -> f32;        // gutter + q*QW + Σ inserts ≤ onset
    pub fn quarters_at_x(&self, x: f32) -> f64;        // inverse; x inside a gap maps to its boundary
    pub fn fixed() -> Self;                            // gutter 6.0, no inserts (today's layout)
}
```

- `Layout` gains `pub spacing: Spacing`; `layout_clip` computes ONE spacing for the whole
  clip (staves must stay column-aligned, so it is shared, not per-staff).
- Replace every `proportional_x`/`x_to_quarters` use in layout.rs with the spacing; keep
  thin free-fn wrappers only if tests need them, else delete and fix call sites.
- App side: `notation.rs` grid loop takes the spacing (via the `layout` it already
  receives); `app.rs` cursor/playhead/overlay x and `set_cursor_from_x`/`apply_drag`
  go through `self.layout.spacing`.
- With `Spacing::fixed()` output is pixel-identical; all existing tests must pass
  unmodified (any that assert absolute x prove the refactor is faithful).

## Phase 2 — Initial key signatures + measure-scoped accidentals

Layout only (reads `staff.default_key`; no events yet):
- Key-signature tables: sharps order F C G D A E B, flats B E A D G C F; a per-clef y
  table for each accidental position (standard engraving positions for Treble, Bass,
  Alto, Tenor; **Percussion draws no key signature**). Accidental advance ≈ 1.0 space
  (`KEY_ACC_W` const) + trailing pad.
- Draw `default_key` accidentals as furniture (`voice: None`) after the clef, starting
  x ≈ 3.3; initial TS moves right accordingly. Gutter = `6.0 + max over staves of
  key_sig_width` (aligned TS across staves at `gutter − 2.7`).
- Accidental state machine replacing the stateless emission (layout.rs:261-281): per
  staff, walk notes in onset order across ALL voices; state = `HashMap<(Step, i8 octave),
  i8 alter>`, cleared at every measure start (`measure_starts`); base alteration for a
  step comes from the key. Emit a glyph only when `pitch.alter` differs from the
  effective state (natural glyph when alter = 0 but state says otherwise); update state.
  Known v1 simplification: ties across barlines restate the accidental (acceptable).
- Tests: F# in G major shows no accidental; F natural in G major shows a natural;
  restatement resets at the barline; two voices share measure state; key-sig glyph
  count/positions for a sharp key and a flat key on treble + bass; percussion staff has
  no key sig; gutter grows with the widest key.

## Phase 3 — Commands (tracken-core/src/command.rs) + tests

Hand-written, following `AddPart`/`SetClipLength` patterns:
- `SetClef { clip, part, value: Clef }` and `SetKey { clip, part, value: KeySignature }`
  — whole-value replace on `clips[clip].parts[part].staff.{clef, default_key}`; inverse
  carries the old value.
- `SetMeterMap { clip, value: MeterMap }` — whole-map replace (one undo step; the app
  builds the new map sorted by pos, deduped, always keeping a point at ZERO — this
  preserves `meter_at`'s sorted-points assumption, which nothing else enforces).
- `AddStaffEvent { clip, part, at: usize, value: StaffEvent }` /
  `RemoveStaffEvent { clip, part, at: usize }` — index-based into `staff.events`, kept
  sorted by onset (compute `at` app-side like `sorted_index` does for notes). Inverses
  restore exact position. (Also unlocks TechniqueText insertion later.)
- Tests: round-trip equality + order preservation for each, mirroring
  `add_part_round_trips_with_default_binding`.

## Phase 4 — Mid-staff change rendering + room-making

- smufl.rs: add `GClefChange \u{E07A}`, `CClefChange \u{E07B}`, `FClefChange \u{E07C}`;
  bump `Glyph::ALL` to `[Glyph; 35]`, extend `codepoint()`/`smufl_name()`, add to the
  `leland_json_covers_glyphs_we_use` list (if Leland lacks them, fall back to the
  full-size clef glyphs and note it).
- `layout_clip` collects per-boundary furniture: meter points with pos > 0, plus each
  staff's `KeyChange`/`ClefChange` events (treat event onsets as snapped to measure
  starts; snap defensively with `bar_ceil` when reading). Spacing insert width at a
  boundary = max across staves of (change-clef width + new-key-sig width + TS width)
  present there, + padding.
- Draw at the inserted gap (just after the barline): change clef (cue glyph, y from
  `clef_y`), new key signature (new key's accidentals; cancellation naturals are a
  later nicety), TS via existing `push_time_sig` — and delete the `+ 0.4` overlap nudge
  at layout.rs:236.
- Per-onset clef: while walking a staff's notes, maintain current clef from
  `staff.clef` + sorted ClefChange events; feed it to `pitch_y` (and stem-direction
  logic which keys off y). Same for the accidental machine's key (KeyChange events).
- Tests: meter change no longer overlaps (glyph x > barline x, notes after it shifted
  by the insert width); clef change flips subsequent note y; key change updates
  accidental logic from its bar; hit-rect x consistency across an insert (click mapping
  round-trips through `quarters_at_x`).

## Phase 5 — Editing UI (tracken-app)

Gutter row context menu (`editor.rs::gutter_row_menu`) gains, after the ±bar items:
- `Clef ▸` five items → `SetClef` (initial clef).
- `Key ▸` 15 items, labeled with major-key names + accidental count ("E♭ (3♭)"), −7..+7
  → `SetKey`. Disabled for percussion-clef staves.
- `Insert at cursor bar ▸`: `Clef change ▸ (clefs)`, `Key change ▸ (keys)`,
  `Meter change ▸ (4/4, 3/4, 2/4, 2/2, 6/8, 9/8, 12/8 + "Custom…" popup with two
  int inputs)`. Cursor bar = last `measure_starts` entry ≤ cursor. **Bar 0 edits the
  base value instead** (SetClef/SetKey/replace ZERO meter point) so no event ever sits
  at ZERO. Inserting where a same-kind change exists replaces it (Remove+Add in one
  `History` transaction). Meter items appear in every staff's menu but act clip-wide.
- `Remove change at cursor bar ▸` listing what's actually there ("Clef change (Bass)",
  "Key change (D)", "Meter change (3/4)") → RemoveStaffEvent / meter-map rebuild.

Fragment tab context menu (`editor.rs::fragment_context_menu`): `Meter ▸` setting the
initial (ZERO) meter point.

Toolbar indicators (`app.rs::toolbar`, after the Rests checkbox): two small buttons
showing the active staff's key and the clip meter at the cursor (e.g. `G maj` `4/4`);
clicking opens popups reusing the same pickers (edit-at-cursor-bar semantics, bar 0 =
base). Follow the grid-combo width idiom (`calc_text_size` + frame padding).

After every mutation: `self.recompute()`. All inserts go through `History` (transactions
for replace-existing).

## Phase 6 — Key-aware pitch spelling

- pitch.rs: `pub fn spell_midi(midi: i32, key: KeySignature) -> Pitch` — flat keys
  (fifths < 0) spell black keys as flats (Bb Eb Ab Db Gb), sharp keys/C as today.
- app.rs: `pitch_from_midi` call sites (entry at ~app.rs:1100, `transpose_selected`
  at ~app.rs:1255, drag transpose) pass the **active staff's key at the cursor**
  (default_key + KeyChange events ≤ cursor; add a small `key_at(part, onset)` helper).
- Tests: Ab-major entry of MIDI 68 yields A♭ not G♯; transpose in flat key spells flats.

## Verification (each phase)

- `cargo test` (tracken-core layout + command tests are the main guard).
- `cargo run -p tracken-app`: File > New Demo (2-part clip), then per phase:
  key set via gutter menu shows the signature and suppresses in-key accidentals; enter
  F in G major → natural appears; insert a 3/4 meter change at bar 2 → barlines/beams
  re-derive, glyphs get their own room, clicking notes/cursor on both sides of the
  insert lands correctly; clef change flips note positions after its bar; undo every
  step; save/load round-trip (`mary.tracken` still opens).
- The agent cannot click the GUI (no input injection); GUI checks are the user's,
  model/layout checks are tests. A screenshot can be taken only via `import -window root`
  (X11) which captures the user's whole desktop — ask before using.

## Risks / notes

- The Phase 1 refactor is the only step touching many call sites — land it standalone
  and pixel-identical before anything visible changes.
- `quarters_at_x` for clicks inside an inserted gap: clamp to the boundary onset.
- Multi-staff alignment: spacing is clip-level; never compute per-staff x offsets.
- `meter_at` relies on sorted points — only mutate the map through the app-side builder
  feeding `SetMeterMap`.
- `Glyph::ALL` fixed-array/atlas invariant (see Current state).
- Commit per phase; Phase 0 = commit this plan as `docs/plans/notation-changes.md`.
