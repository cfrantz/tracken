# Tracken: retiming text-event annotations (general onset editing)

> Self-contained plan (file:line refs verified 2026-07-05, branch
> `phase-4-instruments`, after program change merged at 72f4946). Commit this doc
> first.

## Goal

Let the user change **when** a text-event-infrastructure annotation happens (its
`onset`), which currently is fixed at creation. Two surfaces (user chose "both"), built
on **one general mechanism** so every current and future staff-event-based annotation
(free text events, program changes, later CC/effects) gets it automatically:

1. An inspector **Time** field (grid-snapped).
2. **Horizontal box drag** retimes (snaps onset to the grid); vertical drag stays a
   visual `box_dy` offset.

**Not retimeable:** a note's cents box (`TeOwner::Note`) — its time *is* the note's, so
its drag keeps today's free `box_dx/box_dy` visual offset.

## Current state (verified)

- Onset is set once at creation (`add_text_event_at` / `add_program_change_at`) and never
  edited. `DragText` release commits `box_dx/box_dy` only (app.rs:1114); the leader tip is
  a visual offset from the anchor and does not move `onset`.
- `TeOwner` = Staff{part,at} / Note{part,voice,note} / ProgramChange{part,at} (app.rs:123).
  Staff and ProgramChange both carry the `StaffEvent` location `(part, at)`.
- `StaffEvent { onset, kind }`; the embedded box lives at `Text(TextEvent)` and
  `ProgramChange { .., label: TextEvent }`.
- `MusicalTime::as_quarters_f64()` (timing.rs:68) and `MusicalTime::frac(num, den)` exist;
  creation snaps via `effective_grid().as_quarters_f64()` and
  `MusicalTime::frac((snapped*5040).round() as i64, 5040)`.
- `spacing.x(onset)` maps onset→x (staff spaces); `spacing.quarters_at_x(x)` inverts it.
- `AddStaffEvent`/`RemoveStaffEvent` exist; `staff.events` is kept sorted by onset (the
  creation code inserts at `take_while(|x| x.onset <= onset).count()`).

## Design — one generic retime path

1. **Retimeability + location** (app.rs, `impl TeOwner`):
   ```rust
   /// The (part, staff-event index) for owners whose onset is their own and can
   /// be retimed: every staff-event annotation. None for note-owned boxes.
   fn staff_location(&self) -> Option<(PartId, usize)> {
       match *self {
           TeOwner::Staff { part, at } | TeOwner::ProgramChange { part, at } => Some((part, at)),
           TeOwner::Note { .. } => None,
       }
   }
   ```
2. **Generic label accessor** (app.rs free fn) — the single extension point; future
   annotations add one arm:
   ```rust
   fn staff_event_label_mut(kind: &mut StaffEventKind) -> Option<&mut TextEvent> {
       match kind {
           StaffEventKind::Text(te) => Some(te),
           StaffEventKind::ProgramChange { label, .. } => Some(label),
           _ => None,
       }
   }
   ```
3. **`text_event_onset(&self, id) -> Option<MusicalTime>`**: `find_text_event`→owner→
   `staff_location`→read `staff.events[at].onset`.
4. **`retime_text_event(&mut self, id, new_onset, box_dy: Option<f32>)`** — kind-agnostic:
   - `staff_location` → `(part, at)`; clone `staff.events[at]`.
   - Set `ev.onset = new_onset`; if `Some(dy)`, set the label's `box_dy = dy`
     (via `staff_event_label_mut`); leave `box_dx` alone.
   - `history.begin("Retime")`; `RemoveStaffEvent { at }`; recompute the sorted insert
     index for `new_onset` among the remaining events; `AddStaffEvent { at: idx, value }`;
     `commit`; `recompute`. One undo entry. The label's `TextEventId` is preserved, so the
     selection stays valid. Because it operates on the whole `StaffEvent`, every kind is
     covered.

## Surface 1 — inspector Time field

In `text_event_panel`, compute `retime_onset: Option<MusicalTime>` = `text_event_onset(id)`
(alongside `cents_owner`/`program_owner`). When `Some`, render a **Time** control for all
retimeable owners (text events AND program changes):
```
ui.text("Time (beats)"); input_float of onset.as_quarters_f64();
on deactivate → snap to effective_grid → retime_text_event(id, snapped, None)
```
Snap identically to creation. (Bar:beat display is a later refinement; beats/quarters is
unambiguous now.) Place it near the top; it coexists with the text/cents/preset field.

## Surface 2 — horizontal box drag retimes

In the `DragText` release (app.rs:1114): if the dragged event's owner
`staff_location().is_some()` (retimeable):
- `ndy = orig_dy + (cur.y - start.y)/space` (vertical → visual box_dy, as now).
- New onset from the horizontal delta:
  `q = spacing.quarters_at_x((spacing.x(orig_onset)*space + (cur.x - start.x)) / space)`,
  snap to `effective_grid`, `.max(0.0)`, → `MusicalTime`.
- `retime_text_event(id, new_onset, Some(ndy))` (box_dx unchanged). Skip if `new_onset ==
  orig_onset && ndy == orig_dy` (no-op).
Else (cents box): keep the current `commit_text_event_offset(ndx, ndy)`.

Live preview during the drag is unchanged (box follows the cursor via `effective_box_offset`
in both axes); on release a retimeable event snaps onset to the grid — the same
snap-on-release feel as note placement/drag. (Optional polish: preview the snapped onset;
out of scope for a first cut.)

## Steps

1. Add `TeOwner::staff_location`, `staff_event_label_mut`, `text_event_onset`,
   `retime_text_event`.
2. Inspector Time field.
3. Horizontal-drag retime branch in the `DragText` release.
4. Build + `cargo test --workspace` green, zero warnings. Launch **visual check**:
   drag a text event / program change horizontally (snaps to beats, leader re-aims, and a
   program change's instrument switch moves in time on playback); edit its Time in the
   panel; confirm a cents box still drags freely and is unaffected; undo/redo; save+reload.
5. Commit: `Text events: retime staff annotations via inspector Time + horizontal drag`.

## Non-goals

- Retiming note cents boxes (their time is the note's).
- Bar:beat-formatted time entry (beats/quarters for now).
- Cross-staff/part moves via drag (vertical drag stays a visual offset, not a part change).
