# Tracken: multi-joint articulated text-event leaders

> Self-contained plan (file:line refs verified 2026-07-04, branch
> `phase-4-instruments`, after text events merged at cef2ed7). Commit this doc first.

## Context

Extend the text-event leader (currently a single straight box→onset line) into an
articulated polyline with draggable joints and a draggable tip, plus per-leader
color/thickness overrides. **User decisions (settled):**
1. **Draggable tip**: the leader's score-end is a draggable vertex stored as an
   offset from the onset anchor (rides the score, can be aimed at a specific note).
2. **Double-click editing**: double-click a segment inserts a joint there;
   double-click a vertex removes it.
3. Handles show only when the event is selected. Leader color/thickness default to
   the box outline (overridable in the panel). Implemented directly (not delegated).

## Model (tracken-core/src/staff.rs, `TextEvent`)

Keep `leader: bool` (on/off). Add (all `#[serde(default)]` for back-compat):
```rust
pub leader_points: Vec<[f32; 2]>,      // vertices after the box, offsets (staff
                                       // spaces) from the anchor; last = tip,
                                       // earlier = joints. Empty ⇒ tip at onset.
pub leader_color: Option<Color>,       // None ⇒ use outline color
pub leader_thickness: Option<f32>,     // None ⇒ use outline_thickness
```
Polyline = box edge (auto, nearest side toward points[0]) → points[0] → … →
points[last]. Update the two `TextEvent` literals (composition.rs demo, app.rs
`add_text_event_at`: default `leader_points: vec![[0.0, 0.0]]`, colors None).

## Coordinate helpers (app.rs)

- point→rel: `[spacing.x(onset)*space + p[0]*space, ps.y_offset*space + p[1]*space]`.
- rel→point offset: `[rel[0]/space - spacing.x(onset), rel[1]/space - ps.y_offset]`.
- screen = origin + rel. Geometry reads the MODEL `te.leader_points` (canvas-edited);
  box appearance + leader color/thickness read `disp` (te_edit live preview).

## Commit 1 — model + polyline rendering + panel override

1. Add the three fields; update literals; `commit_text_event_props` also writes
   `leader_color`/`leader_thickness` (keeps `leader_points` — canvas-owned — and the
   box offset).
2. `draw_text_events`: when `disp.leader`, build the polyline from `te.leader_points`
   (empty ⇒ `[[0,0]]`). Box attach = nearest box edge toward the first point's screen
   pos. Draw segments with `disp.leader_color.unwrap_or(disp.outline)` /
   `disp.leader_thickness.unwrap_or(disp.outline_thickness)`. When selected, draw a
   small handle (filled square ~4px) at each vertex.
3. Panel: a "Leader" section — the existing on/off checkbox, plus an "Override
   color/width" checkbox that, when on, shows a `color_edit4` + width `slider` writing
   `Some(...)`; off writes `None`. Commit on deactivate.
4. Build/tests green, zero warnings. Commit:
   `Text-event leaders: multi-point polyline model + rendering + overrides`.

## Commit 2 — joint interaction (drag + double-click add/remove)

1. `Interaction::DragLeaderPoint { id, index, start, cur, orig }`; update the three
   Interaction matches (active updates cur; deactivated commits; preview arm empty).
2. Hit helpers (only for the selected event): `leader_vertex_at(id, rel) ->
   Option<usize>` (within handle radius of a vertex); `leader_segment_at(id, rel) ->
   Option<(usize, [f32;2])>` (near a segment, returns insert index + the point offset
   at the click).
3. Press priority in `is_item_activated`: selected event's leader vertex → start
   DragLeaderPoint; else text box → DragText; else note/marquee (existing).
4. Drag preview: `draw_text_events` applies the live delta to the dragged vertex
   (helper `effective_leader_point`). Commit on release (one undo entry) via a
   `commit_leader_points` that reads the model event, replaces `leader_points`,
   `SetStaffEvent`.
5. Double-click (`ui.is_mouse_double_clicked(Left)`) while a text event is selected:
   vertex hit ⇒ remove it (keep ≥1 point); else segment hit ⇒ insert a joint at the
   click offset (split that segment). Each commits `leader_points`.
6. Manual check: add/drag/remove joints; drag the tip; override color/width; the whole
   leader rides Spacing/scroll; undo/redo each op; save+reload. Commit:
   `Text-event leaders: draggable joints/tip, double-click add/remove`.

## Non-goals

- Curved/bezier leaders, arrowheads, per-joint styling, snapping joints to notes.
