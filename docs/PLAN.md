# Tracken — Implementation Plan

Sequencing principles: **retire the scary risks first** (RT-safe synthesis in the audio
callback; bespoke notation rendering over imgui), and reach a **thin end-to-end "first
playable" slice** early (end of Phase 3) so the architecture is proven across all layers
before any one subsystem is deepened.

See `DESIGN.md` for the data model and architecture this plan implements.

---

## Phase 0 — Skeleton & risk-retirement spikes

Spikes graduate into real code, not throwaways.

- Cargo **workspace**: `tracken-core` / `tracken-engine` / `tracken-app`; lint/build setup.
- imgui-rs + cpal windows up ("hello triangle / hello tone").
- **Spike A (engine risk):** cpal callback → `rustysynth` rendering a hardcoded note;
  steady-state allocation check to confirm RT-safety. *Go/no-go for synth-in-callback.*
- **Spike B (render risk):** load Leland into the imgui font atlas; draw staff + notehead +
  stem via draw lists. Confirms pragmatic engraving is viable.

## Phase 1 — Core model

Foundation; fully headless-testable.

- All `Composition` types, typed IDs (slotmap), `IndexMap` orderings.
- **Command** trait (apply + inverse); infinite undo/redo journal.
- serde-JSON save/load (the file format).
- VPG occupancy logic + unit tests (strict-blocking / `cut_prev`).
- **Golden-test harness** for the (forthcoming) layout engine output.

## Phase 2 — Compile + engine pipeline → headless audio

Validates the entire non-GUI spine.

- **`compile()`**: shared lowering (transpose / articulation→program / VPG voice→member /
  `cents`→bend), channel-allocation pass, tempo-map→sample-frames → `Performance`.
- `Backend` trait + rustysynth impl; sequencer-in-callback; **`arc_swap`** handoff;
  transport (play/stop/seek) + playhead feedback.
- Test: build a 2-track + VPG composition in code, hear it. No UI required.

## Phase 3 — Notation editor (the heart) → ⭐ first playable

Largest phase; will be broken into sub-milestones when started.

- **Layout engine** (pragmatic): staff, clef, notes/rests, accidentals, beaming, ties,
  voice colors. Output is pure data (golden-testable).
- Render + **hit-test map** over imgui draw lists.
- **Interaction controller** (separate from imgui): abstract input + layout → Commands.
- **Step input** (QWERTY piano), duration/grid selection, selection/edit.
- **VPG entry UX**: auto-assign lowest free voice, strict-blocking rejection w/ reason,
  color-by-voice, `cut_prev` override.
- **Audition** via the live ring buffer (shared lowering, default-binding instrument).
- Sub-milestones for the deferred elements (each its own design pass over existing model
  fields): **dynamics** (`Note.markings`), **articulations/program changes**
  (`Articulation` + `TechniqueText`), **controller automation / custom MIDI**
  (`StaffEventKind::RawMidi`).

⭐ **First-playable gate:** open app → write notation into a clip → hear it on entry →
play the clip back.

## Phase 4 — Instruments, articulations, track roster

- Instrument/articulation model + UI; SoundFont loading; program/technique-text mapping.
- Track roster config: `Single` vs `Vpg` backing, member channels + colors.

## Phase 5 — Fragment arranger (the timeline)

- 2D track×time arranger; placements as **linked segments** (Framing A); move/drag,
  per-part **remap + transpose**, partial binding.
- Global **tempo map** editing; ruler + grid snapping; collision-detection visuals.

## Phase 6 — Input breadth & polish

- MIDI controller input; live-input recording mode.
- Command palette (user-arrangeable), keybinds, color theming, prefs persistence.
- MIDI export.

---

## Testing & interaction strategy

Push correctness out of the pixels into pure, headless code; keep the pixel surface small.

1. **Layout engine — golden tests.** `Layout` is plain data (positioned glyphs, beams,
   hit-test rects). Unit-test structure; snapshot-diff a serialized form against committed
   goldens. No font, no GPU.
2. **Interaction controller — headless.** Controller takes abstract input + layout, mutates
   via Commands. Drive with synthetic input in tests (click→select, drag→Command,
   key→insert+audition, full-VPG-beat→rejection).
3. **Pixels — confined.** A **glyph gallery** debug screen for visual QA; a few tolerant
   **screenshot golden** tests for canonical scores; a unit test on the SMuFL
   name→codepoint table built from Leland's `glyphnames` metadata.

**imgui interaction.** Two techniques by type:
- **Canvas editing** (notes on a staff, placements on the timeline): full-canvas
  **`InvisibleButton`** for mouse capture + `IsItemActive()`; own hit-testing against the
  layout map; explicit `Interaction` state machine; **preview-then-commit** (transient
  visual transform during drag, single Command on release).
- **Discrete drag between containers** (clip library → lane, instrument → track):
  imgui **`BeginDragDropSource`/`Target`** payload API.
The `Interaction` state machine is plain data over abstract input — i.e. the headless test
target in (2); `InvisibleButton` is only the adapter emitting `(pos, pressed, active, released)`.
