# Tracken: pitch-bend annotation as an embedded text event

> Self-contained plan (file:line refs verified 2026-07-04, branch
> `phase-4-instruments`, after the text-event leader work at b32dc06). Commit this
> doc first as `docs/plans/pitch-bend-textevent.md`.

## Goal

Refactor the note **cents annotation** so it displays and is controlled through an
embedded `TextEvent` box — reusing the text-event rendering, drag, leader, and
inspector machinery. This is the first of the three text-event follow-ons
(feature_ideas.md); it proves the "TextEvent as a reusable, datum-bound
annotation/control host" thesis and de-risks the program-change / CC features that
reuse the same pattern.

**Non-goal:** changing playback. `Pitch.cents` stays the authoritative value that
drives pitch bend (compile.rs `bend_of`); the box is a display/control surface over it.

## Current state (verified)

- Cents lives on `Pitch.cents: Option<i16>` (pitch.rs:53), per-pitch, playback-affecting.
- Core layout **auto-renders** a `"{c:+}¢"` `TextLabel` above the note at
  `CENTS_TEXT_Y = -3.0` (layout.rs:55, emission at layout.rs:583, taking the first
  non-zero cents across the note's pitches).
- Edited via a right-click **"Pitch offset…"** menu item (app.rs:1207) → `cents_popup`
  (app.rs:1694) → `apply_cents(Option<i16>)` (app.rs:1727), which writes the same cents
  to every pitch of every targeted note as one `SetNote` undo step.
- `Note` struct (note.rs:34): `id, onset, duration, pitches, tie_to_next, gliss_to_next,
  articulation, markings, cut_prev`. All serde with defaults on the optional fields.
- `TextEvent` (staff.rs:103) carries `id: TextEventId` and box/leader fields. It is
  currently only ever wrapped in `StaffEventKind::Text` and stored in
  `part.staff.events`.
- App text-event machinery, all keyed on `TextEventId` but assuming a **staff-event**
  owner and committing via `SetStaffEvent`:
  - state: `selected_text_event: Option<TextEventId>` (app.rs:177),
    `te_edit: Option<(TextEventId, TextEvent)>` (app.rs:180),
    `Interaction::DragText { id, .. }` / `DragLeaderPoint { id, .. }`.
  - `find_text_event(id) -> Option<(ClipId, PartId, usize, StaffEvent)>` (app.rs:2617) —
    the single lookup every mutation funnels through.
  - render: `draw_text_events` (app.rs:2321); hit-test: `text_event_at` (app.rs:2285);
    box offset: `text_event_box_offset` (app.rs:2602),
    `effective_box_offset` (app.rs:2429); leader: `effective_leader_point` (app.rs:2440),
    `leader_points_of` (app.rs:2450).
  - commits: `commit_text_event_offset` (app.rs:2633), `commit_text_event_props`
    (app.rs:2647), `delete_text_event` (app.rs:2265) — all resolve via `find_text_event`
    and `SetStaffEvent`.
  - inspector: `text_event_panel` (app.rs:2666); dockable "Text Event" window.
- `SetNote { clip, part, voice, note, value }` command exists (used by `apply_cents`).
  `SetStaffEvent` exists (text-event edits).

## Design decision (settled for this plan)

**Ownership: embed `Option<TextEvent>` on `Note` (`cents_label`).** The annotation
belongs to its note and rides note moves. Because an embedded `TextEvent` still carries
a globally-unique `TextEventId` (`IdGen::fresh`), we keep **all** selection/drag/edit
state keyed on `TextEventId` and only generalize the single `find_text_event` lookup to
report *where* the event lives, branching the commit between `SetStaffEvent` (staff
owner) and `SetNote` (note owner).

**A non-zero-cents note always has a `cents_label`.** `apply_cents` materializes a
default label when it sets a non-zero value and drops it (→ `None`) when it clears cents.
Old files (cents present, no label) are migrated on load. This keeps rendering and
selection uniform — every visible cents annotation is a real stored `TextEvent` with an
id — and avoids phantom-id / lazy-materialization complexity.

**Derived text.** For a `cents_label`, the displayed string is derived from the note's
cents (`format!("{c:+}¢")`); the `TextEvent.text` field is ignored for these boxes and
the inspector shows a **cents control** instead of the free-text field. All other box
properties (position, colors, font, outline, leader) behave exactly like a free text
event.

**Default label appearance** = today's bare label: transparent bg + no outline
(`outline_thickness: 0.0`), no leader, positioned near `CENTS_TEXT_Y` above the onset so
the visual is unchanged until the user styles it. Defaults:
`box_dx: 0.0, box_dy: -4.0, font_size: 13.0, bg: {0,0,0,0}, outline: light/1.0 but
outline_thickness: 0.0, text_color: white, leader: false, leader_points: []`.

The existing right-click **"Pitch offset…"** popup stays (fast entry / multi-select);
the inspector cents control is an additional, equivalent editing path. Both write
`Pitch.cents` via the same `apply_cents`-style `SetNote`.

## Phase 1 — core model + migration + suppress core label

1. **note.rs**: add to `Note`:
   ```rust
   /// Positionable/styleable annotation box for this note's microtonal cents
   /// offset. Present iff some pitch has non-zero cents. Text is derived from
   /// the cents value; the `TextEvent.text` field is unused here.
   #[serde(default, skip_serializing_if = "Option::is_none")]
   pub cents_label: Option<TextEvent>,
   ```
   Set it to `None` in `Note::single` and any other `Note` literals (grep the workspace;
   include composition.rs demo + tests).
2. **Derived-text + default helpers** (note.rs or staff.rs):
   `TextEvent::default_cents_label(id)` producing the default appearance above; a free
   function `cents_label_text(cents: i16) -> String` = `format!("{c:+}¢")`.
3. **layout.rs**: stop emitting the auto `¢` `TextLabel` (remove/guard the
   layout.rs:583 block). The app overlay now owns cents display. Keep `CENTS_TEXT_Y`
   only if still referenced; otherwise delete it and its uses. Update/keep the
   `cents_labels` layout test (layout.rs:2315) — it now asserts the label is **absent**
   from core `texts` (display moved to the app layer), or is repurposed. Adjust rather
   than delete so cents layout regressions stay covered.
4. **Migration on load**: in the composition/file load path, walk every note; if any
   pitch has non-zero cents and `cents_label` is `None`, set it to a fresh default label.
   (Find the load/deserialize entry point; mirror any existing post-load fixups.)
5. **Tests (core)**: a `Note` with cents + `cents_label` round-trips serde equal; a note
   with cents but no label round-trips (old-file shape) and the migration helper fills a
   default; `cents_label_text` formats `+37¢` / `-12¢`.
6. Build + `cargo test --workspace` green, zero warnings.
   Commit: `Pitch bend: embed cents annotation as a note-owned TextEvent (model)`.

## Phase 2 — generalize the text-event lookup + render note annotations

1. **Owner enum** (app.rs): replace the `find_text_event` return with an owner-tagged
   result, e.g.
   ```rust
   enum TeOwner { Staff { part: PartId, at: usize }, Note { part: PartId, voice: VoiceId, note: NoteId } }
   fn find_text_event(&self, id: TextEventId) -> Option<(ClipId, TeOwner, TextEvent)>
   ```
   Search staff events first (existing), then notes' `cents_label`. Update the three
   commit helpers (`commit_text_event_offset`, `commit_text_event_props`,
   `delete_text_event`) to branch on `TeOwner`: `Staff` → `SetStaffEvent` (unchanged);
   `Note` → clone the note, replace `cents_label`, `SetNote`.
   - `delete_text_event` on a `Note` owner should **not** hard-delete: clearing the box
     while cents is set would strand the value. Either (a) disable Delete for cents boxes
     (recommended — deletion is meaningless; clearing is done by setting cents to 0), or
     (b) map it to `apply_cents(None)` on that note. Pick (a); document it.
2. **Extract the box renderer**: pull the per-event body of `draw_text_events`
   (app.rs:2331–2422) into `draw_text_box(&self, dl, ui, te: &TextEvent, disp: &TextEvent,
   anchor: [f32;2], selected: bool)` and call it from the existing staff-event loop.
3. **Render note annotations**: in `draw_text_events`, after the staff-event loop, walk
   each part's voices/notes; for a note with a `cents_label`, compute
   `anchor = [origin.x + spacing.x(note.onset)*space, oy]`, build a **display** copy whose
   `.text = cents_label_text(cents)` (respecting `te_edit` live buffer for style, but text
   stays derived), and call `draw_text_box`. Reuse `effective_box_offset` /
   `effective_leader_point` unchanged (keyed on the label's id).
4. **Hit-test**: extend `text_event_at` to also test note-annotation boxes (same box-rect
   math) and return the label id.
5. **Drag**: `DragText` / `DragLeaderPoint` already key on `TextEventId`; with
   `find_text_event`/commits generalized (step 1) and `text_event_box_offset` reading the
   note owner, box/leader drag works for cents boxes with no interaction-code changes.
   Verify the press path (app.rs:1029) selects note-annotation hits.
6. Build + launch **visual check** (this is a UI change): a cents note shows the `¢`
   value as a box; select, drag the box, drag/add a leader joint, confirm it rides the
   Spacing slider + horizontal scroll; the value still plays back bent.
   Commit: `Pitch bend: render + drag note cents annotations via the text-event overlay`.

## Phase 3 — inspector cents control + polish

1. **Inspector** (`text_event_panel`, app.rs:2666): when the selected label resolves to a
   `Note` owner, replace the multiline free-text field with a **cents control**
   (`input_int` / `slider_int`, range -2400..=2400, reusing the `cents_popup` widget
   feel). On deactivate-after-edit, commit via `apply_cents`-style `SetNote` on that note
   (one undo entry). Setting it to 0 clears cents **and** drops the `cents_label`
   (`apply_cents(None)`), which deselects. Show a small read-only note that the text is
   derived. All other style controls (colors, font, outline, leader override) reuse the
   existing panel code unchanged.
2. `apply_cents`: when setting non-zero cents on a note with `cents_label == None`,
   populate a default label; when clearing, set `cents_label = None`. Keep it one
   `SetNote` per note. Confirm the right-click "Pitch offset…" path and the inspector
   path both go through this.
3. **Manual check**: right-click a note → Pitch offset → box appears; edit cents from the
   inspector and from the popup (agree); style the box (bg/outline/font/leader); drag +
   articulate the leader to point at the note; clear cents (box disappears); undo/redo of
   create/move/style/clear; save + reload (persists; old file with bare cents migrates to
   a box); multi-note selection still sets cents on all.
4. Build + launch visual check. Zero warnings, `cargo test --workspace` green.
   Commit: `Pitch bend: cents inspector control + create/clear via annotation box`.

## Delegation

Phase 1 (core model + migration + tests) is well-specified and delegable to gemini via
the standard worktree + `AGENT_BRIEF.md` flow (symlink `assets/GeneralUser_LV2.sf2`).
Phases 2–3 are imgui-interaction-heavy (owner-enum refactor, render extraction, drag
state, inspector) — implement directly. Standard brief discipline: absolute worktree
path; do NOT commit; do NOT rustfmt untouched code; zero warnings; `cargo test
--workspace` green; check BOTH the worktree and main checkout for the diff.

## Sets up (later phases)

The `TeOwner` generalization + `draw_text_box`/style-control extraction + "derived text +
bound control in the inspector" pattern are exactly what **program change** and **CC**
reuse: those add a third owner (a `RawMidi` staff event with an embedded `TextEvent`)
whose inspector hosts a program picker / CC value control instead of a cents field.
