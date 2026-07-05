# Tracken: MIDI CC / effects controls (score-placed continuous controllers)

> Self-contained plan (file:line refs verified 2026-07-05, branch
> `phase-4-instruments`, after the leader-tips commit cef225d).
> Commit this doc first as `docs/plans/cc-effects.md`.

## Goal

Let the user place a **control-change** in the score: a box, anchored at a time on
a staff, that sets a MIDI continuous controller (reverb=91, chorus=93, volume=7,
pan=10, …) for that part (or one VPG voice) at its onset. Third and **last** of the
text-event follow-ons. It reuses everything the program change built: the text-event
**box/overlay/leader/inspector** machinery and the retime/box-drag/leader-tip
machinery that every staff-event annotation now shares.

**User decisions (settled — do not re-ask):**
1. **Playback-affecting**: at its onset the target channel(s) receive one CC message.
   CC is **stateful on the synth**, so it is a **one-shot emit** — unlike the program
   change (which restates per note), a CC needs no per-note carry-forward. The value
   sticks until the next CC on that controller/channel or an all-notes-off reset.
2. **Reuse `RawMidi`, don't add a new variant**: the data lives in the existing
   `StaffEventKind::RawMidi { target_voice, msg: MidiMessage::ControlChange { controller,
   value } }` (staff.rs:95, 208). We **add an embedded `label: TextEvent`** to `RawMidi`
   so it can host a box (this is the "give RawMidi an embedded TextEvent" later-phase
   from text-events.md). We only ever create/compile the `ControlChange` `msg` variant;
   other `MidiMessage` variants stay UI-less and uncompiled as today.

## Current state (verified)

- `StaffEventKind::RawMidi { target_voice: Option<u8>, msg: MidiMessage }` (staff.rs:95)
  exists but is **never compiled/played** and has no UI — the same starting point the
  program change had. `MidiMessage::ControlChange { controller: u8, value: u8 }`
  (staff.rs:208) already exists.
- **The engine already dispatches CC end-to-end.** `PerfMsg::ControlChange { controller,
  value }` exists (perf.rs:23) with a tie-break `rank()` of 2 — after Program(1), before
  PitchBend(3)/NoteOn(4), so a CC at a note's onset lands before the note starts. The
  engine backend already handles it: `synth.process_midi_message(ch, 0xB0, controller,
  value)` (tracken-engine/src/backend.rs:87). **Nothing in perf/engine needs changing** —
  compile just has to emit the event.
- `lower_part` (compile.rs:290) gathers per-onset lists (`texts`/`dyns`/`keys`/`progs`)
  and loops voices × notes. `channel_for(track, voice.index)` (compile.rs:57) maps a
  voice to its MIDI channel (Single = one channel; VPG = per-member). `seconds_at(tempo,
  base + onset)` (compile.rs:25) converts musical time → seconds. A CC emit is a small
  independent pass over `part.staff.events` (not tied to the note loop).
- Program change is the template and is fully wired: `TeOwner::ProgramChange { part, at }`
  (app.rs:127) with `staff_location` (app.rs:135) and a `staff_event_label_mut` arm
  (app.rs:149); `collect_text_events` walks it (app.rs:2741) with a derived `display`;
  `edit_text_event` routes it (app.rs:2906); `delete_text_event` handles it (app.rs:2401);
  `add_program_change_at` (app.rs:2372) + a "Add program change" `canvasctx` item
  (app.rs:1283); `set_program_change` (app.rs:2932); an inspector branch (app.rs:3067).
  **Adding a CC owner is exactly this shape** — retiming, box drag, and leader tips come
  for free the moment the arm is in `staff_event_label_mut`.
- No composition/test/demo constructs `RawMidi` today (grep: only staff.rs def +
  lib.rs re-export), so adding a required `label` field is safe (like `ProgramChange`'s
  `label`, no serde default needed).
- `preset_name` (app.rs:2772) is the derived-display precedent; a CC needs an analogous
  `cc_label(controller, value)` → e.g. `"Reverb: 64"`.

## Data model (core, staff.rs)

Add an embedded label to the existing variant:
```rust
RawMidi {
    target_voice: Option<u8>,
    msg: MidiMessage,
    /// The visible score box (only meaningful for `ControlChange`, the one msg
    /// we give UI/compile). Its `text` is unused — display derives from the
    /// controller name + value in the app layer.
    label: TextEvent,
},
```
Backward-compatible in practice (nothing old serializes `RawMidi`). Add
`TextEvent::default_cc_label(id)` next to `default_program_label` — identical visible
callout defaults (semi-transparent fill, light outline, leader on).

## Phase 1 — core model + compile emit + tests  *(delegable to gemini)*

1. staff.rs: add `label: TextEvent` to `RawMidi`; add `TextEvent::default_cc_label`
   (copy `default_program_label`).
2. compile.rs `lower_part`: after the voice/note loop, add a one-shot CC pass:
   ```rust
   for e in &part.staff.events {
       let StaffEventKind::RawMidi { target_voice, msg: MidiMessage::ControlChange { controller, value }, .. } = &e.kind
           else { continue };
       let time = seconds_at(&comp.tempo_map, base + e.onset);
       // Distinct target channels (a Single track shares one channel across voices).
       let mut channels: Vec<u8> = part.staff.voices.values()
           .filter(|v| target_voice.is_none() || *target_voice == Some(v.index))
           .map(|v| channel_for(track, v.index))
           .collect();
       channels.sort_unstable();
       channels.dedup();
       for channel in channels {
           events.push(PerfEvent { time, channel,
               msg: PerfMsg::ControlChange { controller: *controller, value: *value } });
       }
   }
   ```
   (Import `MidiMessage` into compile.rs's `use crate::staff::…`.)
3. Tests (compile.rs, mirroring `program_change_*`):
   - **emit**: a one-note clip + a `RawMidi/ControlChange { controller: 91, value: 64 }`
     at beat 1 → exactly one `PerfMsg::ControlChange { 91, 64 }` at `time == 1.0` on the
     voice's channel.
   - **target one voice**: a 2-member VPG (channels 3/5), a CC with `target_voice:
     Some(1)` → the CC lands only on channel 5; `None` → on both 3 and 5 (one each).
   - Serde round-trip of the variant (composition.rs, mirror `program_change_round_trips`).
4. `cargo test --workspace` green, zero warnings.
   Commit: `CC/effects: RawMidi label + compile ControlChange emit`.

## Phase 2 — creation + overlay rendering (fourth owner)

1. app.rs `TeOwner`: add `RawMidi { part: PartId, at: usize }`; extend `staff_location`
   (app.rs:137) to include it (it retimes like the others).
2. `staff_event_label_mut` (app.rs:146): add `StaffEventKind::RawMidi { label, .. } =>
   Some(label)`. (This one line grants retiming + box drag + leader-tip editing.)
3. `collect_text_events` (app.rs:2724): walk `RawMidi` events whose `msg` is
   `ControlChange`, pushing a `TeInstance { te: label.clone(), display:
   self.cc_label(controller, value), derived_text: true, owner: TeOwner::RawMidi{..} }`.
   Skip non-`ControlChange` `RawMidi` (none exist; no box).
4. `cc_label(&self, controller, value) -> String` + `cc_name(controller) -> Option<&'static str>`
   (near `preset_name`): a small named-CC table (1 Modulation, 7 Volume, 10 Pan, 11
   Expression, 64 Sustain, 71 Resonance, 74 Cutoff, 91 Reverb, 93 Chorus, 94 Detune, …);
   `cc_label` = `"{name}: {value}"`, falling back to `"CC{controller}: {value}"`.
5. `edit_text_event` (app.rs:2883): add a `TeOwner::RawMidi { part, at }` arm that rebuilds
   the `RawMidi` event with the mutated `label`, preserving `target_voice`/`msg` (mirror
   the `ProgramChange` arm at app.rs:2906).
6. `delete_text_event` (app.rs:2398): add `Some((TeOwner::RawMidi { part, at }, _))` to the
   deletable match.
7. Creation: `add_cc_at(pos)` mirroring `add_program_change_at` (app.rs:2372): onset/part
   from the click; default `msg: ControlChange { controller: 91 /*Reverb*/, value: 64 }`,
   `target_voice: None`, `label: default_cc_label(fresh id)`; insert at the sorted index;
   select it. Add "Add CC / effect" to the `canvasctx` popup (app.rs:1283).
8. Build + launch **visual check** on real display :0: add a CC box, see "Reverb: 64" +
   its leader; drag the box; retime via leader tip; delete it. Zero warnings.
   Commit: `CC/effects: create + render control-change boxes in the overlay`.

## Phase 3 — inspector (controller picker + value slider)

1. `text_event_panel` (app.rs:2981): add a `cc_owner: Option<(u8, u8, Option<u8>)>`
   (controller, value, target_voice), read like `program_owner` (app.rs:3008), and a
   `cc_change: Option<(Option<u8>, u8, u8)>` accumulator like `program_change`. Reuse the
   same `program_voices`-style target list (factor the voice-index gather so both branches
   share it, or duplicate the small block).
2. In the `if cents_owner … else if program_owner … else if cc_owner …` chain, add the CC
   branch (before the free-text `else`):
   - a **controller combo**: the named-CC table entries (labelled "091 Reverb") plus keep
     the current controller selectable if it's an unnamed one; selecting commits a new
     controller. A raw fallback `input_int` ("Controller 0–127") for arbitrary numbers.
   - a **value slider** `0..=127` (commit on `is_item_deactivated_after_edit`, one undo).
   - a **target-voice** combo identical to the program-change one (All voices / Voice n).
3. Commit path `set_raw_midi_cc(id, target_voice, controller, value)` mirroring
   `set_program_change` (app.rs:2932): find the event, `SetStaffEvent` rebuilding
   `RawMidi { target_voice, msg: ControlChange { controller, value }, label }`, one undo
   entry, `recompute()`.
4. Wire `cc_change` → `set_raw_midi_cc` at the bottom of the panel (next to the
   `program_change` dispatch at app.rs:3229). Keep the shared style controls + Delete.
5. Manual check: create → pick Reverb/Chorus/Volume (box renames) → confirm the effect is
   audible after its onset → set a raw controller number + value → target a VPG voice
   (only that member) → style the box + leader + tip → retime (leader tip + Time field) →
   delete → undo/redo each → save+reload persists.
6. Build + launch visual check. Zero warnings, `cargo test --workspace` green.
   Commit: `CC/effects: controller picker + value slider inspector`.

## Delegation

Phase 1 (core model + compile emit + tests) is well-specified and delegable to gemini
(worktree + `AGENT_BRIEF.md`, symlink `assets/GeneralUser_LV2.sf2`). Phases 2–3 are
imgui-interaction-heavy (overlay owner, combo picker, value slider, inspector) —
implement directly. Brief discipline: absolute worktree path; do NOT commit; no rustfmt
of untouched code; zero warnings; `cargo test --workspace` green; check BOTH the worktree
and main checkout for the diff.

## Non-goals

- CC **automation curves** / ramps over time (single set-point events only; multiple CC
  events approximate a curve).
- 14-bit (MSB/LSB paired) controllers — single 7-bit value per event.
- CC affecting audition/live-preview (only the compiled `Performance`).
- RPN/NRPN, or UI for the non-`ControlChange` `MidiMessage` variants.

## Completes

This is the final text-event follow-on. After it, `feature_ideas.md` "Midi effects
controls" is done and the text-event infrastructure (box/overlay/leader/retime + three
data owners: free text, program change, CC) is complete.
