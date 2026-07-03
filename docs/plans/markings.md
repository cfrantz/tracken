# Tracken: dynamics, articulation marks, technique text

> **Fresh-session note.** This plan is self-contained: it records the current state of the
> code (file:line refs verified 2026-07-03, branch `phase-4-instruments` after the
> notation-changes plan landed in full), the decisions already made, and the
> implementation phases. First step: commit this document as `docs/plans/markings.md`.

## Context

The notation-changes plan (key signatures, clef/key/meter changes, key-aware spelling) is
complete. The last deferred Phase-3 sub-milestone from `docs/PLAN.md` is expressive
markings. As with that plan, the **model and compiler are ahead of the editor**: notes
already carry markings, dynamics already drive MIDI velocity, and technique text already
switches articulations — what's missing is rendering and editing UI.

**Decisions (settled — do not re-ask):**
1. Entry UI = a **note context menu** (right-click on the notation canvas; new — the
   canvas has none today, but the arranger provides the exact pattern to copy). No
   keybinds in v1.
2. A note holds **at most one dynamic**: setting one replaces any existing
   `Marking::Dynamic`; "Clear" removes it. Other markings are independent toggles.
   In playback a dynamic applies **staff-wide** (all voices) from its onset until the
   next dynamic; notes before the first dynamic default to mf (added post-Phase-1 at
   the user's request — `velocity_of` originally read only the note's own marking).
3. Dynamics render **below the staff**, left-aligned at the notehead x, **voice-tagged**
   (colored by voice), in a default band at DYNAMIC_Y but dropped lower when a
   below-staff notehead, down-stem, or beam hangs into their column (added post-Phase-1
   at the user's request). Two voices' dynamics at one onset still overlap — out of
   scope for v1.
4. `SlurStart`/`SlurEnd` exist in the model but slur rendering (curves) is **out of
   scope** for this plan entirely.
5. Playback effects (Phase 2): staccato halves the sounded duration; accent/marcato bump
   velocity. Tenuto and fermata are display-only in v1 (no tempo model for fermata).
6. One commit per phase; `cargo test --workspace` green and a warning-free build before
   each commit.

## Current state (verified)

Model — ready, nothing to add:
- `tracken-core/src/note.rs`: `Note.markings: Vec<Marking>` (serde
  `skip_serializing_if empty` — old files load fine);
  `Marking::{Staccato,Accent,Tenuto,Marcato,Fermata,SlurStart,SlurEnd,Dynamic(Dynamic)}`;
  `Dynamic::{Pppp..Ffff}` (10 levels).
- Commands: markings live inside `Note`, so **`SetNote` covers all editing** — no new
  commands. Multi-note edits = one `History` transaction (`begin`/`execute`×n/`commit`,
  never nest `begin`; see `transpose_selected`, app.rs).

Compile — dynamics already work end-to-end:
- `velocity_of`/`dynamic_velocity` (compile.rs:67-88) read the first `Marking::Dynamic`
  → MIDI velocity (Pppp=8 … Ffff=127, default Mf=80).
- `lower_note` (compile.rs:101-131) computes `on`/`off` from `note.duration` and
  `velocity` from `velocity_of` — the Phase 2 hooks (shorten `off`, bump velocity) go
  here. Other markings are currently ignored everywhere.

Layout (`tracken-core/src/layout.rs`) — the render work goes here:
- Staff-space coords: y=0 top line … y=4 bottom line, y grows downward. Notehead x =
  `sp.x(onset)` inside `layout_staff_in`; the per-note draw loop over voices/elements is
  where marking glyphs attach. `GlyphInstance { glyph, x, y, voice: Option<u8> }` —
  `Some(v)` = voice color, `None` = staff furniture; the renderer
  (`tracken-app/src/notation.rs`) needs **no changes** for new glyphs.
- Stem direction is decided per note in the beaming/stem code (`StemCand`, stem `up`);
  Phase 2's above/below placement needs it. Fermata is always above the staff.
- Tests are assertion-based in `layout::tests`; `leland_json_covers_glyphs_we_use`
  (layout.rs:~1585) must gain any new glyph names.

Glyphs (`tracken-core/src/smufl.rs`): **invariant** — `Glyph::ALL` is a fixed-size array
(currently `[Glyph; 35]`) feeding the font-atlas ranges in `tracken-app/src/main.rs`
(built dynamically from `ALL`, no app change needed); new variants must be added to
`ALL` (bump the length), `codepoint()`, and `smufl_name()`, or they render as tofu.
All glyphs below verified present in `assets/Leland.json` `glyphBBoxes`.

App (`tracken-app/src/app.rs`):
- The notation canvas (`fn canvas`, ~app.rs:801) is an `invisible_button` with press/
  drag/marquee handling and a `note_at(rel)` hit test — but **no right-click menu**. The
  arranger shows the pattern (~app.rs:1962): `is_item_clicked_with_button(Right)` after
  the item → set selection → `ui.open_popup("arrctx")` → `ui.popup("arrctx", …)`
  declared at the same window scope.
- **imgui popup-id pitfall:** popup ids hash against the current window's id stack.
  `open_popup` and the matching `ui.popup` must sit at the same window scope; to open a
  popup from inside another popup/menu, defer through the existing
  `App::pending_popup: Option<String>` mechanism (see `custom_meter_popup`).
- `targets()` (app.rs:~1424) = the notes edit verbs act on (selection, else cursor
  note); `locate_note(nid)` returns `(part, voice, idx, Note)` clones for `SetNote`.
  `self.recompute()` after every mutation.

## Phase 1 — Dynamics (render + entry)

Playback already responds; this phase makes dynamics visible and editable.

1. **smufl.rs**: add 10 variants `DynamicPppp..DynamicFfff`; `ALL` 35→45. SMuFL
   codepoints / names (Leland-verified names):
   | variant | cp | name | | variant | cp | name |
   |---|---|---|---|---|---|---|
   | DynamicPppp | U+E529 | dynamicPPPP | | DynamicMf | U+E52D | dynamicMF |
   | DynamicPpp | U+E52A | dynamicPPP | | DynamicF | U+E522 | dynamicForte |
   | DynamicPp | U+E52B | dynamicPP | | DynamicFf | U+E52F | dynamicFF |
   | DynamicP | U+E520 | dynamicPiano | | DynamicFff | U+E530 | dynamicFFF |
   | DynamicMp | U+E52C | dynamicMP | | DynamicFfff | U+E531 | dynamicFFFF |
   Add a `Glyph::dynamic(d: Dynamic) -> Glyph` mapping (mirrors `time_sig_digit`).
2. **layout.rs**: const `DYNAMIC_Y: f32 = 6.0` (2 spaces below the bottom line). In the
   per-note draw loop, if the note has a `Marking::Dynamic(d)`, push
   `GlyphInstance { glyph: Glyph::dynamic(d), x: <notehead x>, y: DYNAMIC_Y, voice:
   Some(voice index) }`. Ledger lines/low notes may collide — accepted (decision 3).
3. **Tests** (layout.rs): a note with `Marking::Dynamic(Dynamic::P)` emits
   `DynamicP` at the note's x with `voice: Some(_)`; a note without markings emits no
   dynamic glyph; extend `leland_json_covers_glyphs_we_use` with a few dynamics.
4. **app.rs — note context menu**: in `canvas`, on right-click over a note
   (`note_at(rel)`), select it if unselected (same rule as left-press) and
   `ui.open_popup("notectx")`; declare `ui.popup("notectx", …)` at canvas scope.
   Menu v1: `Dynamic ▸` with the 10 levels (labels "pppp".."ffff") + separator +
   "Clear". Items call a new `set_dynamic(&mut self, d: Option<Dynamic>)` helper:
   one `History` transaction over `targets()`, per note `locate_note` → clone →
   `markings.retain(|m| !matches!(m, Marking::Dynamic(_)))` → push if `Some` →
   `SetNote`; then `recompute()`.
5. Commit: `Dynamics: render below the staff + note context menu`.

## Phase 2 — Articulation marks (render + playback)

1. **smufl.rs**: 10 variants (above/below pairs), `ALL` 45→55:
   articAccentAbove U+E4A0 / articAccentBelow U+E4A1, articStaccatoAbove U+E4A2 /
   articStaccatoBelow U+E4A3, articTenutoAbove U+E4A4 / articTenutoBelow U+E4A5,
   articMarcatoAbove U+E4AC / articMarcatoBelow U+E4AD, fermataAbove U+E4C0 /
   fermataBelow U+E4C1.
2. **layout.rs**: marks sit on the notehead side, opposite the stem (stem up → mark
   below, using the Below glyph; stem down → Above), just outside the staff or 0.75
   beyond the outermost notehead, whichever is farther. Fermata: always above the
   staff (above any other mark). Stack multiple marks outward in a fixed order
   (staccato closest, then tenuto/accent/marcato, fermata last). Voice-tagged.
3. **compile.rs**: staccato → `off` at half the duration; accent → velocity +15,
   marcato → +25 (clamp 127, applied after gain). Tests: staccato halves the gap
   between NoteOn/NoteOff; accent raises velocity.
4. **app.rs**: context menu gains toggle items (checkmark = present) for Staccato,
   Accent, Tenuto, Marcato, Fermata over `targets()` (same SetNote recipe; toggling
   adds/removes that one marking).
5. Layout tests: stem-up note gets Below glyph under the notehead; stem-down gets
   Above; fermata above the staff. Commit per phase.

## Phase 3 — Technique text (insert + render)

The commands (`AddStaffEvent`/`RemoveStaffEvent`) and compile support
(compile.rs:219-227 switches articulations on `TechniqueText`) already exist; the
notation-changes plan deliberately unlocked this.

1. **layout.rs**: new output `StaffLayout.texts: Vec<TextLabel { x, y, text }>` —
   technique text drawn above the staff (y ≈ −2.0) at `sp.x(onset)`, snapped like other
   staff events. **Renderer change required** (the one phase that needs one):
   `notation.rs::draw_layout` draws `texts` with the UI font, italic-styled color.
2. **app.rs/editor.rs**: gutter "Insert at cursor bar ▸" gains "Technique text…" —
   opens a text-input popup (deferred via `pending_popup`), commits on Enter/button via
   `AddStaffEvent` (replace same-kind at that bar, same recipe as `insert_staff_event`);
   "Remove change at cursor bar ▸" lists it. Bar 0 is allowed (unlike clef/key there is
   no "base value" — an event at ZERO is fine).
3. Tests: layout emits the label at the right x; round-trip through the roster's
   `ArticulationTrigger::TechniqueText` compile test still passes.
4. Commit.

## Verification

Per phase: `cargo test --workspace` green, warning-free build. GUI checks (rendering,
menu feel, collision severity) belong to the user. Save/load round-trip: `mary.tracken`
must still open (markings serialize with `skip_serializing_if`, so old files are safe).
