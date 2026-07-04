# Tracken: text events — arbitrary annotation boxes in the score

> **Fresh-session note.** Self-contained plan (file:line refs verified 2026-07-04,
> branch `phase-4-instruments`, after the measure-numbers commit 3bd0f90).
> Commit this document first as `docs/plans/text-events.md`.

## Context

Text events from `feature_ideas.md`: arbitrary text boxes placed in the score, no
playback effect, saved in the file. They are the **presentation + interaction layer**
that later sub-features reuse (pitch-bend annotation, MIDI program change, CC
controls — the program/CC *data* already exists as `StaffEventKind::RawMidi`).

**User decisions (settled — do not re-ask):**
1. **Time-anchored, relative box**: anchor = a musical time on a staff; box stored as a
   staff-space offset from the anchor, so it rides spacing/zoom/scroll.
2. **Model**: new `StaffEventKind::Text(TextEvent)`; `TextEvent` is a self-contained,
   embeddable struct.
3. **Editing**: click-to-select + a dockable "Text Event" inspector panel; box dragged
   on canvas.
4. **First pass = minimal core**: box, text, time anchor, bg/outline colors+alpha,
   font size, single straight optional leader. Multi-joint articulated leaders and the
   bend/program/CC reuse are later phases.
5. Creation: right-click empty canvas → "Add text event" (anchors at that time+staff).
   Inspector is a new dockable panel. `TextEvent` carries a stable id. Leader (first
   pass) points to `(x-at-onset, top staff line)`. Colors use the existing rgba `Color`.
6. **Font size uses `set_window_font_scale`** (scales draw-list text too) — NO FFI, a
   change from the earlier note.

## Current state (verified)

- `StaffEvent { onset: MusicalTime, kind: StaffEventKind }` per staff (staff.rs:81);
  `StaffEventKind` = ClefChange/KeyChange/TechniqueText/RawMidi (staff.rs:87). Serde
  on all. Adding a `Text(TextEvent)` variant is backward-compatible (old files lack it).
- Commands `AddStaffEvent { clip, part, at, value }` / `RemoveStaffEvent { clip, part,
  at }` exist (command.rs:635, 660). No `SetStaffEvent` yet — this plan adds one
  (mirror `SetNote` at command.rs:539).
- `insert_staff_event(part, bar, kind)` helper (app.rs:1560) finds the index and runs
  `AddStaffEvent`, de-duping same-kind events at that onset. Technique text uses it
  (app.rs:1619). For text events we want MULTIPLE at one onset, so creation inserts
  directly (don't de-dup) — see Step 4.
- `Color { r, g, b, a }` (track.rs:79) already has alpha; `VoicePalette`/`Color::rgb`
  exist. Reuse `Color` for bg/outline.
- `IdGen::fresh<T: From<u64>>()` (ids.rs:41); id newtypes live in ids.rs. Add
  `TextEventId`.
- Rendering: notation.rs `draw_layout` draws staff/glyphs; app.rs `draw_overlays`
  (app.rs:1113) draws cursor/playhead/selection in screen space using
  `self.layout.spacing.x(onset) * space` and per-staff `oy = origin[1] + y_offset*space`.
  Text events are interactive, so draw + hit-test them in an app overlay pass (like
  `draw_overlays`), NOT in core layout.
- Canvas origin: `origin = [cp[0] + 12.0, cp[1] + canvas_pad_y()]` (app.rs:900).
  `canvas_pad_y()` = 6 staff spaces headroom.
- `set_window_font_scale(scale)` (imgui fonts/mod.rs:33) scales draw-list `add_text`;
  `ui.current_font_size()` gives the base. Logical base font = 13.0; scale =
  `font_size / 13.0`. Reset to 1.0 after the overlay pass.
- Right-click context menus exist (note `notectx`, gutter). Click→staff mapping: staff
  `i` spans screen y `[origin[1] + y_offset_i*space, +4*space]`; click x → onset via
  `self.layout.spacing.quarters_at_x(x_rel / space)`.
- Dockable panels: `tracks_panel`/`instruments_panel` + `dock_builder_dock_window`
  (app.rs:2604). Add a "Text Event" window docked right.

## Data model (core)

```rust
// ids.rs
pub struct TextEventId(pub u64);   // + From<u64>, like the other id newtypes

// a new module or in note.rs / staff.rs:
pub struct TextEvent {
    pub id: TextEventId,
    pub text: String,
    /// Box top-left as an offset (staff spaces) from the anchor point
    /// (anchor = x at the owning StaffEvent's onset, top line of its staff).
    pub box_dx: f32,
    pub box_dy: f32,
    pub font_size: f32,          // logical px (13.0 = UI default)
    pub bg: Color,               // fill (rgba)
    pub outline: Color,          // box outline (rgba)
    pub outline_thickness: f32,  // default 1.0
    pub leader: bool,            // straight leader box→anchor; color/thickness = outline
}
// StaffEventKind gains: Text(TextEvent)
```

Defaults on create: `text: "text"`, `box_dx: 1.5`, `box_dy: -5.0` (above staff),
`font_size: 13.0`, `bg`: dark semi-transparent (e.g. 0.12/0.12/0.16/0.85), `outline`:
light (0.7/0.7/0.78/1.0), `outline_thickness: 1.0`, `leader: true`.

## Phase 1a — model, command, rendering, create/select/delete

1. ids.rs: `TextEventId` newtype (+`From<u64>`).
2. Core: `TextEvent` struct (serde, PartialEq, Clone) + `StaffEventKind::Text(TextEvent)`.
   Keep `Color` for colors.
3. command.rs: `SetStaffEvent { clip, part, at, value: StaffEvent }` mirroring `SetNote`
   (apply swaps `staff.events[at]`, inverse restores the old value). Needed for edits/drag.
4. App creation: canvas right-click on empty space (no note hit) opens a context menu
   with "Add text event". On choose: onset = `spacing.quarters_at_x` at the click
   (grid-snapped like other placement), part = staff under the click y; build a
   `TextEvent` (fresh id, defaults) and insert as a `StaffEvent` via `AddStaffEvent`
   at the correct sorted index (do NOT de-dup — multiple text events per onset are
   allowed). Select the new event.
5. App state: `selected_text_event: Option<TextEventId>`, default None.
6. Rendering + hit-test (new overlay pass, e.g. `draw_text_events`, called from the
   canvas render after `draw_overlays`): for each part's staff, for each
   `StaffEventKind::Text`:
   - anchor screen = `[origin.x + spacing.x(onset)*space, oy]` (oy = that staff's top).
   - box top-left = `anchor + [box_dx*space, box_dy*space]`.
   - box size: set font scale = `font_size/13.0`, `ui.calc_text_size(text)` (+ padding
     ~4px), then reset scale after drawing. Draw filled rect (bg), rect outline
     (outline color, `outline_thickness`), and the text via `add_text` at the scaled
     size (wrap the text draw in set_window_font_scale/reset).
   - leader (if `leader`): line from the box's anchor-facing edge midpoint to the
     anchor point, color = outline, thickness = outline_thickness.
   - selection: if `selected_text_event == Some(id)`, draw a bright highlight rect
     just outside the box.
   - hit-test: record each box screen-rect; on left-click inside, set
     `selected_text_event = Some(id)` (and begin drag — Step in 1b). Click on empty
     canvas clears selection.
7. Delete: when a text event is selected and Delete/Backspace is pressed (guard like the
   existing note-delete path), `RemoveStaffEvent` at its index; clear selection.
8. Tests (core): TextEvent round-trips serde; a clip with a `Text` event serializes and
   deserializes equal; `SetStaffEvent` apply/inverse swaps and restores. (Rendering/UI
   is exercised manually.)
9. Commit: `Text events: model, staff-event variant, render + create/select/delete`.

## Phase 1b — inspector panel, drag, property editing

1. Dockable "Text Event" window (add to the window build list + `dock_builder_dock_window`
   right, near Tracks/Instruments). When `selected_text_event` resolves to a Text event,
   show fields; else show a hint ("Select a text event").
2. Inspector fields → each commits a `SetStaffEvent` with the mutated `TextEvent`
   (commit on `is_item_deactivated_after_edit` for text/sliders/colors so a drag of a
   slider is one undo entry):
   - multiline `input_text_multiline` for `text`
   - `slider`/`input_float` for `font_size` (e.g. 6–72)
   - `color_edit4` for `bg` and `outline` (alpha enabled)
   - `input_float`/`slider` for `outline_thickness`
   - `checkbox` for `leader`
3. Box drag: transient `text_drag: Option<{ id, press:[f32;2], orig_dx, orig_dy }>`.
   On left-press inside a box: select + start drag. While dragging: preview by
   offsetting box_dx/dy live (render reads the transient). On release: if moved beyond
   the 3px threshold, commit `SetStaffEvent` with the new `box_dx/dy`
   (`(cur-press)/space` added to orig). Mirror the arranger `arr_drag` discipline.
4. Manual check: create a text event; drag its box; edit text/size/colors/thickness/
   leader in the panel; toggle the leader; delete; save+reload (persists); undo/redo of
   create, move, edit, delete; confirm the box tracks its notes when the Spacing slider
   and horizontal scroll change.
5. Commit: `Text events: inspector panel, box drag, property editing`.

## Delegation

1a is well-specified and delegable (mostly core + a contained render/create pass). 1b is
imgui-interaction-heavy (drag preview, color pickers, font scaling, dockable panel) —
delegate with an extra-detailed brief OR implement directly if agy flails. Standard
flow: worktree + `AGENT_BRIEF.md`; start a pane with plain `bash`, then
`herdr pane run <pane> 'agy … --print "…"'`. **Check BOTH the worktree and main checkout
for the diff** (agy has written to the wrong tree). Brief: absolute worktree path; do
NOT commit; do NOT rustfmt untouched code; zero warnings; `cargo test --workspace`
green; History discipline; imgui popup/id scoping; symlink `assets/GeneralUser_LV2.sf2`
for worktree audio.

## Later phases (non-goals for this plan, but design for them)

- **Multi-joint articulated leader**: `leader` becomes a `Vec` of joint offsets;
  drag/insert/remove vertices; per-leader color/thickness overrides.
- **Pitch-bend refactor**: a note's cents annotation embeds/associates a `TextEvent`
  for display/control via the same box UI.
- **Program change / CC**: give `RawMidi` events an optional embedded `TextEvent`; the
  box hosts a program picker / CC value control instead of only free text (the box
  becomes a small widget container). Model data already exists.
