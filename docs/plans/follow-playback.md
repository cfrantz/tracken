# Tracken: follow playback — notation view tracks the composition playhead

> **Fresh-session note.** Self-contained plan (file:line refs verified 2026-07-04,
> branch `phase-4-instruments`, after the tuplets plan landed at e7110a1).
> Commit this document first as `docs/plans/follow-playback.md`.

## Context

"See notation during playback" from `feature_ideas.md`: optionally, while the whole
arrangement plays, the clip editor activates the clip tab under the playhead and
draws the playhead in it. **User decisions (settled — do not re-ask):**
1. **Stability-first tab policy.** Keep the currently shown clip while it has an
   active placement at the playhead; only when it goes inactive, switch to the
   active placement on the topmost arranger track. Never thrash between
   simultaneously-active clips.
2. **Page-flip auto-scroll.** When the playhead crosses ~90% of the visible
   notation width, jump the horizontal scroll so the playhead sits at ~10%.
   No continuous centering.
3. **Default off.** A transient UI toggle (like `play_scope`), not persisted.

## Current state (verified)

- Fragment playback already draws a playhead line in the notation canvas
  (app.rs:1095-1105): green vertical line at
  `q = e.playhead_seconds() * bpm / 60.0` (bpm = first tempo point — the
  flat-tempo assumption used by ALL UI seconds<->quarters conversions; keep it),
  x via `self.layout.spacing.x(...)`, alpha 0.9 playing / 0.45 paused. Gated on
  `self.play_scope == PlayScope::Fragment`.
- Programmatic tab activation: `select_clip` (app.rs:502-518) sets
  `pending_tab`, which `fragment_tabs` (editor.rs:45-48) turns into
  `TabItemFlags::SET_SELECTED`. `select_clip` also resets cursor/selection and
  recomputes — same as a manual tab click; acceptable on follow-switch.
- `Placement { clip, start, bindings: Vec<PartBinding> }`
  (arrangement.rs:13-20); `PartBinding.track: TrackId`. A placement has no
  single track — its "row" for the topmost-track policy is the minimum index of
  its bindings' tracks in `comp.tracks` (an IndexMap; arranger row order).
- Clip length: `comp.clips[id].length: MusicalDuration`. A placement is active
  at `t` iff `p.start <= t < p.start + clips[p.clip].length`.
- Composition transport cluster: `transport_cluster(ui, "comp", ...)`
  (app.rs:354) in the arranger window; the follow toggle goes right after it.
  `selected_button` (app.rs:2537) is the toggle-style button helper;
  `fa::ICON_LOCATION_ARROW` is available.
- Notation scroll region: `ui.child_window("notation").size([0.0, h])
  .horizontal_scrollbar(true)` (editor.rs:178); the canvas draws inside it.
  Inside the closure `ui.scroll_x()`, `ui.set_scroll_x(f32)`, and
  `ui.window_size()` give what page-flip needs.
- `PlayScope::Composition` playback state: `self.play_scope`, engine
  `is_playing()`/`playhead_seconds()` — see the fragment playhead block for the
  exact pattern.

## Phase 1 — Core: active placements at a musical time

1. arrangement.rs: 
   `impl Arrangement { pub fn placements_at(&self, clips: &IndexMap<ClipId, Clip>, at: MusicalTime) -> Vec<(PlacementId, MusicalTime)> }`
   returning every placement active at `at` (rule above) with the clip-local
   time (`at - p.start`), in the map's iteration order. Doc-comment it.
   (Import `Clip` / IndexMap as needed; check what arrangement.rs already has.)
2. Tests (in arrangement.rs or the existing core test home for it): placement
   active mid-span; boundary exactness — active at `start`, inactive at
   `start + length`; two overlapping placements both returned with correct
   local times; empty result when past everything. Use exact rationals
   (e.g. a placement starting at 1/3) to prove no float creep.
3. Commit: `Follow playback: placements_at lookup on the arrangement`.

## Phase 2 — App: follow toggle, tab switching, playhead, page-flip

1. State: `follow_playback: bool` on `App`, default `false` (init near
   `play_scope`, app.rs:245).
2. Toggle: after the composition `transport_cluster` match (app.rs:354-362),
   `ui.same_line()` + `selected_button(ui, fa::ICON_LOCATION_ARROW, self.follow_playback)`
   toggles it; tooltip "Follow playback in the clip editor".
3. Follow logic, once per frame while
   `self.follow_playback && self.play_scope == PlayScope::Composition` and the
   engine `is_playing()` (a good spot: right before the editor windows draw, or
   at the top of `frame` after `handle_keys`):
   - `t_q` from `playhead_seconds` via the first-bpm pattern; build
     `MusicalTime` with the 5040 quantization used elsewhere.
   - `active = comp.arrangement.placements_at(&comp.clips, t)`.
   - If the currently shown `self.clip` has an entry in `active`: do nothing.
   - Else if `active` is non-empty: pick the placement whose minimum
     track-index among `bindings` (position of `binding.track` in
     `comp.tracks`) is smallest; tie-break by earliest `start`; then
     `select_clip(that placement's clip)`.
   - Else (no active placement): do nothing.
4. Composition playhead in the clip editor: extend the fragment playhead block
   (app.rs:1095-1105) — when `self.play_scope == PlayScope::Composition`, and
   `placements_at` for the current playhead contains a placement of
   `self.clip`, draw the same line at the clip-local time (first matching
   placement). Same alpha rules. Do NOT require `follow_playback` for the
   drawing itself — if the shown clip is playing, the playhead is true
   information. (The toggle governs only tab switching + auto-scroll.)
5. Page-flip scroll, inside the `"notation"` child (editor.rs:178), when
   `follow_playback` is on and a playhead was drawn this frame (either scope):
   compute the playhead x in content coordinates (same `spacing.x(...) * space`
   plus the canvas x padding used by the drawing code); with `vis =
   ui.window_size()[0]` and `sx = ui.scroll_x()`: if playhead-x > sx + 0.9*vis
   or playhead-x < sx, `ui.set_scroll_x((playhead-x - 0.1*vis).max(0.0))`.
   Plumb the playhead content-x from the canvas code to the child scope the
   way other canvas state is shared (a small `Option<f32>` field on `App`
   set during drawing is fine).
6. Manual check: two clips placed sequentially on different tracks +
   an overlap; follow on: tab switches at the boundary, stays put during the
   overlap while the shown clip is active, playhead line tracks in-clip, page
   flips on a long clip. Follow off: no tab switches, no scrolling, but the
   playhead still shows when the open clip happens to be playing.
7. Commit: `Follow playback: tab tracking, clip playhead, page-flip scroll`.

## Delegation notes (agy/gemini)

Both phases delegable. Worktree + AGENT_BRIEF.md + launch agy via
`herdr pane run <pane> 'agy --dangerously-skip-permissions --print-timeout 45m
--print "…"'` into a pane started with a plain `bash` (direct `herdr agent
start … -- agy` loses the cwd — scratch-workspace failure). Verify a diff
exists before trusting a run. Brief must include: do NOT commit; do NOT
rustfmt untouched code; zero warnings; History discipline; imgui popup/id
scoping. For app testing in a worktree, symlink
`assets/GeneralUser_LV2.sf2` from the main checkout (untracked, 32 MB) or the
engine silently fails and transport does nothing.

## Non-goals (this plan)

- Exact seconds<->quarters under varying tempo (UI keeps the first-tempo-point
  assumption everywhere; fix globally in a future tempo-map pass).
- Vertical scroll-follow (parts/staves), persisted follow setting, per-track
  pinning.
