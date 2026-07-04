# Tracken: MIDI program change events (score-placed instrument changes)

> Self-contained plan (file:line refs verified 2026-07-04, branch
> `phase-4-instruments`, after the pitch-bend/text-event work at 58873d3).
> Commit this doc first as `docs/plans/program-change.md`.

## Goal

Let the user place a **program change** in the score: a box, anchored at a time on
a staff, that switches the MIDI instrument for that part (or one VPG voice) from its
onset until the next change. It reuses the text-event **box/overlay/leader/inspector**
machinery (the presentation + interaction layer) and the SoundFont **preset picker**
(roster.rs). Second of the three text-event follow-ons.

**User decisions (settled — do not re-ask):**
1. **Playback-affecting**: from its onset the target channel(s) play the chosen
   instrument until the next change — integrated into `compile` as a per-voice program
   override (resolved like the existing `TechniqueText`/`KeyChange` lists).
2. **Full preset (bank + program)**: a dedicated `StaffEventKind::ProgramChange`
   carrying a whole SoundFont preset, picked via the existing roster combo. Any preset
   works (incl. non-zero banks / drums). We do **not** reuse `MidiMessage::ProgramChange`
   (program-only, and `RawMidi` has no UI/compile support today); `RawMidi` stays free
   for the later CC/effects feature.

## Current state (verified)

- `StaffEventKind` = ClefChange/KeyChange/TechniqueText/RawMidi/Text (staff.rs:88).
  `RawMidi { target_voice: Option<u8>, msg: MidiMessage }` (staff.rs:95) exists but is
  **never compiled/played** and has no UI. `MidiMessage::ProgramChange(u8)` (staff.rs:137)
  is program-only.
- Compile emits program **per note** from its articulation: `lower_note` pushes
  `PerfMsg::Program { bank, program }` at every note onset (compile.rs:147, 178). So a
  mid-score change only "sticks" if it overrides the resolved program for subsequent
  notes — which the per-note restatement then carries forward for free.
- `lower_part` (compile.rs:290) already gathers onset-sorted `TechniqueText` (`texts`,
  :300) and `KeyChange` (`keys`, :326) lists and, per note, picks the latest ≤ onset
  (`resolve_articulation` at :346; `keys.iter().rev().find` at :348). **Add a `progs`
  list the same way** and let it override the per-note `program`.
- Engine `PerfMsg::Program { bank, program }` does a real bank-select (CC0 MSB / CC32
  LSB) + program change (backend.rs:76-79). So bank+program works end-to-end.
- Preset list: `self.presets: Vec<PresetInfo>` on `App` (app.rs:185), loaded from
  `soundfont_presets` (app.rs:340). `PresetInfo { bank, program, name }`. The roster
  program picker (roster.rs:409-440) is the combo to reuse.
- Text-event overlay (from the pitch-bend refactor) is owner-generic:
  `collect_text_events` yields `TeInstance { te, display, derived_text, onset,
  staff_index, owner }` (app.rs ~2631); `TeOwner` = Staff/Note (app.rs ~2120);
  `find_text_event(id) -> (TeOwner, TextEvent)`; `edit_text_event(id, label, f)` routes a
  label mutation to `SetStaffEvent` or `SetNote`. Draw/hit-test/drag/leader/inspector all
  key on `TextEventId` and iterate the collector. **Adding a third owner is the shape of
  Phases 2–3.**
- Creation precedent: right-click empty canvas → "Add text event" (`canvasctx` popup,
  app.rs:1218) → `add_text_event_at(pos)` (app.rs:2212) mints an id, builds a default
  `TextEvent`, inserts a `StaffEvent` at the sorted index, selects it.
- `IdGen::fresh` on `comp.ids`; `AddStaffEvent`/`RemoveStaffEvent`/`SetStaffEvent`
  commands exist.

## Data model (core, staff.rs)

```rust
StaffEventKind::ProgramChange {
    /// Which voice's channel to switch: None = every voice of the part
    /// (e.g. all VPG members), Some(v) = only voice index v.
    target_voice: Option<u8>,
    bank: u16,
    program: u8,
    /// The visible box. Its `text` is unused — display derives from the preset
    /// name (app layer). Carries the box position/style/leader.
    label: TextEvent,
}
```
Backward-compatible (old files lack the variant). `TextEvent::default_program_label(id)`
(staff.rs, next to `default_cents_label`): a visible box — semi-transparent bg, light
outline (thickness 1.0), leader **on** — matching the free text-event default so it reads
as a labeled callout.

## Phase 1 — core model + compile override + tests

1. staff.rs: add the `ProgramChange` variant + `TextEvent::default_program_label`.
2. compile.rs `lower_part`: gather
   ```rust
   let mut progs: Vec<(MusicalTime, Option<u8>, u16, u8)> = part.staff.events.iter()
       .filter_map(|e| match &e.kind {
           StaffEventKind::ProgramChange { target_voice, bank, program, .. }
               => Some((e.onset, *target_voice, *bank, *program)),
           _ => None })
       .collect();
   progs.sort_by_key(|(t, ..)| *t);
   ```
   In the per-voice / per-note loop, after `let program = resolve_articulation(...)`,
   override it with the latest program change that is in effect for this voice:
   ```rust
   let program = progs.iter().rev()
       .find(|(t, tv, ..)| *t <= n.onset && (tv.is_none() || *tv == Some(voice.index)))
       .map(|(_, _, bank, prog)| MidiArticulation { bank: *bank, program: *prog })
       .unwrap_or(program);
   ```
   (Every note restates `PerfMsg::Program`, so the override persists until the next
   change with no extra event needed.)
3. Tests (compile.rs): a clip where notes precede and follow a `ProgramChange`; assert
   notes before it emit `Program{bank,program}` from the articulation and notes at/after
   emit the change's bank+program. A second test: `target_voice: Some(v)` only affects
   that voice's channel; `None` affects all. Serde round-trip of the variant (staff.rs or
   composition.rs demo).
4. `cargo test --workspace` green, zero warnings.
   Commit: `Program change: ProgramChange staff event + compile program override`.

## Phase 2 — creation + overlay rendering (third owner)

1. app.rs `TeOwner`: add `ProgramChange { part: PartId, at: usize }`.
2. `collect_text_events`: also walk `StaffEventKind::ProgramChange`, pushing a
   `TeInstance` whose `te = label.clone()`, `derived_text = true`, and
   `display = preset_name(bank, program)` — a helper that looks up `self.presets`
   (`{:03}:{:03} name` or a `bank:program` fallback).
3. `find_text_event` / `edit_text_event`: handle the `ProgramChange` owner. For an edit,
   read the existing staff event, replace only its `label` (keep target_voice/bank/
   program), and `SetStaffEvent`. (Box drag / leader / style edits then work unchanged —
   they all funnel through `edit_text_event`.)
4. Creation: add "Add program change" to the `canvasctx` popup (app.rs:1218) →
   `add_program_change_at(pos)` mirroring `add_text_event_at`: onset/part from the click,
   `target_voice: None`, default bank/program = the part's bound-track default
   articulation if easily resolved else `0/0`, `label = default_program_label(fresh id)`;
   insert at the sorted index; select it.
5. Delete: a program change **is** deletable (unlike cents boxes) — `delete_text_event`
   already removes a `Staff`-style owner; extend the guard so `ProgramChange` owners
   `RemoveStaffEvent` too.
6. Build + launch **visual check**: add a program change, see the preset-named box + its
   leader; drag the box; confirm notes after it change instrument on playback; delete it.
   Commit: `Program change: create + render program-change boxes in the overlay`.

## Phase 3 — inspector (preset picker + target voice)

1. `text_event_panel`: when the selected event resolves to a `ProgramChange` owner, show
   (instead of the text field):
   - a **preset combo** reusing the roster.rs:428-439 pattern over `self.presets`
     (current = matching preset name or `bank:program`); selecting one commits new
     bank/program.
   - a **target-voice** control: "All voices" (`None`) or a specific voice index
     (a combo of the part's voice indices).
   Then the shared style controls (font/colors/outline/leader) via `commit_text_event_props`
   as today, and the **Delete** button (kept for program changes).
2. Commit path `set_program_change(id, target_voice, bank, program)`: find the event,
   `SetStaffEvent` with the new fields (preserving `label`), one undo entry, `recompute()`
   (so the sound updates).
3. Manual check: create → pick a preset (box renames) → notes after it use it on playback
   → set target voice on a VPG part (only that member changes) → style the box + leader →
   delete → undo/redo each → save+reload persists.
4. Build + launch visual check. Zero warnings, `cargo test --workspace` green.
   Commit: `Program change: preset picker + target-voice inspector`.

## Delegation

Phase 1 (core model + compile override + tests) is well-specified and delegable to gemini
(worktree + `AGENT_BRIEF.md`, symlink `assets/GeneralUser_LV2.sf2`). Phases 2–3 are
imgui-interaction-heavy (overlay owner, combo pickers, inspector) — implement directly.
Brief discipline: absolute worktree path; do NOT commit; no rustfmt of untouched code;
zero warnings; `cargo test --workspace` green; check BOTH worktree and main for the diff.

## Sets up (later phase)

CC / effects controls reuse the same third-owner overlay + inspector pattern over the
generic `RawMidi { target_voice, MidiMessage::ControlChange { controller, value } }`
(making `RawMidi` compile-real, with its own embedded label and a value slider instead of
a preset picker).

## Non-goals

- Bank-select as separate CC events (we use the engine's combined `Program{bank,program}`).
- Program changes affecting audition/live-preview (only the compiled `Performance`).
- Cross-fading / smoothing instrument changes.
