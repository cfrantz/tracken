# Tracken: horizontal spacing — adjustable time-axis density in the clip editor

> **Fresh-session note.** Self-contained plan (file:line refs verified 2026-07-04,
> branch `phase-4-instruments`, after the arranger-scroll commit b3e6400).
> Commit this document first as `docs/plans/horizontal-spacing.md`.

## Context

Dense 16th-note runs are cramped in the clip editor. Add a control to stretch the
time axis so dense passages get more air. **User decisions (settled — do not
re-ask):**
1. **Horizontal spacing only**, NOT overall zoom — noteheads/staff height stay the
   same size; only the spacing between onsets changes.
2. **Continuous slider** (not stepped buttons).
3. **Session-wide** view preference — not persisted to the file, not per-clip.

## Architectural note (why uniform)

Tracken uses a **fixed proportional grid**: a note at time `t` always lands at the
same x, edits never reflow (invariant in the `Spacing` doc comment, layout.rs:296).
So the control is a single uniform multiplier on the time axis — dense AND sparse
regions stretch together (sparse regions just mean more horizontal scroll, which
the new arranger/editor h-scroll already handles). Density-adaptive (Gould-style)
spacing is explicitly out of scope: it would break the no-reflow invariant.

## Current state (verified)

- `QUARTER_WIDTH: f32 = 6.0` (layout.rs:32) — staff-spaces per quarter, a private
  const. Sixteenths sit `QUARTER_WIDTH/4 = 1.5` staff spaces apart (the density
  complaint). Used by `Spacing::x`/`quarters_at_x` (layout.rs:317, 344, 353) and by
  the `proportional_x` test ref (layout.rs:966).
- `Spacing { gutter, inserts }` (layout.rs:300) is the single onset→x mapping every
  glyph, rest, barline, beam, cursor, and hit-test routes through — so scaling it
  keeps everything consistent for free. Constructed at: `fixed()` (311), `layout_clip`
  (458), `layout_staff` (475), and test literals (1747, 1766, 2047, 2074).
- `layout_clip(clip, m)` (layout.rs:452) is the only app-facing layout entry; app
  callers: app.rs:213 (App::new), 528 (select_clip), 559 (recompute), 2182. Test
  caller: layout.rs:1918. `layout_staff` (474) is test-only.
- `recompute()` (app.rs ~557) rebuilds `self.layout` via `layout_clip`; it already
  re-runs on every edit, so re-running on a slider change is cheap.
- Rendering multiplies staff-space coords by `self.space` (px/staff-space, from
  `STAFF_SPACE = 12.0`). The follow-mode `playhead_content_x` uses
  `spacing.x(t) * space + 12.0` — stays correct automatically once `Spacing` carries
  the scaled width.
- Slider API in use: `ui.slider("Gain", 0.0, 2.0, &mut gain) -> bool` (editor.rs:296,
  roster.rs:145). Toolbar idiom: `ui.text("Dur:")` + `same_line` + widgets
  (`toolbar()` at app.rs:716; e.g. the Grid combo at app.rs:809).

## Phase 1 — spacing multiplier through layout + toolbar slider

1. **`Spacing` gains `pub quarter_width: f32`** (layout.rs:300). `x` and
   `quarters_at_x` use `self.quarter_width` in place of the `QUARTER_WIDTH` const.
   `fixed()` sets `quarter_width: QUARTER_WIDTH`. Add `quarter_width: QUARTER_WIDTH`
   to the `layout_staff` Spacing (475) and the four test literals (1747, 1766, 2047,
   2074). Keep the `QUARTER_WIDTH` const (default + `proportional_x` ref).
2. **`layout_clip` gains a trailing `h_scale: f32`** param: build its `Spacing` with
   `quarter_width: QUARTER_WIDTH * h_scale`. Update the five callers — App::new (213)
   and the test (1918) pass `1.0`; the live-relayout sites (528, 559, 2182) pass
   `self.h_spacing`.
3. **App state**: `h_spacing: f32` on `App`, default `1.0` (init near `self.space`
   setup). It is a unitless multiplier (1.0 = today's 6.0 staff-spaces/quarter).
4. **Toolbar slider** in `toolbar()` (app.rs:716), after the Grid control:
   `ui.same_line(); ui.text("Spacing:"); ui.same_line();
   ui.set_next_item_width(100.0);`
   then `if ui.slider("##hspace", 0.5, 3.0, &mut self.h_spacing) { self.recompute(); }`.
   (The slider's `&mut self.h_spacing` borrow ends before `recompute`'s `&mut self`.)
   Range 0.5–3.0, default 1.0.
5. **Tests** (layout.rs): a `Spacing` with `quarter_width: 12.0` doubles onset x
   spacing vs the default (`x(quarters(1))` gutter-relative delta is 12.0 not 6.0)
   and `quarters_at_x` inverts it; `layout_clip(clip, m, 2.0)` produces a staff whose
   note x-positions are stretched vs `layout_clip(clip, m, 1.0)` while notehead
   glyph choice is unchanged. Existing spacing tests (which use the default) stay
   green.
6. **Manual check**: a clip with a 16th run — dragging the slider up spreads the run
   out live, noteheads keep their size, the cursor still lands on the right notes
   (click-to-place uses `quarters_at_x`), and the h-scrollbar covers the widened
   content.
7. Commit: `Clip editor: adjustable horizontal spacing (time-axis slider)`.

## Delegation notes (agy/gemini)

Single phase, delegable. Worktree + `AGENT_BRIEF.md`; start a pane with plain
`bash`, then `herdr pane run <pane> 'agy --dangerously-skip-permissions
--print-timeout 45m --print "…"'` (direct `herdr agent start … -- agy` loses cwd).
**Check BOTH the worktree and the main checkout for the diff afterward** — agy has
written to the main checkout before despite reading the brief from the worktree;
state the absolute worktree path in the brief. Brief must include: do NOT commit;
do NOT rustfmt untouched code; zero warnings; `cargo test --workspace` green; the
exact list of `Spacing` construction sites to update; symlink
`assets/GeneralUser_LV2.sf2` for app audio in the worktree.

## Non-goals

- Overall zoom (scaling `self.space`), vertical spacing, per-clip or persisted
  settings, density-adaptive spacing, arranger spacing (separate `ARR_BEAT_PX`).
