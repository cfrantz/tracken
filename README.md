# Tracken - A music tracker & editor

Tracken is a music tracker and editor.  Its differentiating feature is that
it permits editing music using music notation and allows arranging an overall
composition in the style of a tracker (that is to say: fragments of music can
be arranged on a timeline).

## 1. High-level features

Tracken is written in rust and uses the `imgui` library to display its gui.
- It uses the Leland SMuFL font to display music symbols.
- It has a configurable notion of Instrument, allowing different performance or articulation techniques to be mapped to an underlying instrument library (e.g. a "Violin" instrument mapps to MIDI program 41, but includes program 45 for tremolo and program 46 for pizzicato).
- It supports multiple sound backends so that it can be used for composing with MIDI or for sound chips for older systems (such as the Nintendo 2A03 APU or the Commodore SID chip).
- The notation editor will allow for inserting arbitrary MIDI event information to support special effects or fine control over midi automation.
- The track editor supports the idea of "virtual polyphony groups", allowing multiple monophonic channels to be ganged together to permit expressing polyphony on a single staff for a group of monophonic channels.
  - Use cases: polyphonic composition for classic sound chips; microtonal composition using MIDI pitch across different channels.
- Composition save files in JSON.
  - Support export to other formats (e.g. MIDI)
- Command architecture: user actions are implemented as command objects.
  - infinite undo/redo.
  - command palette: the gui command palette can be custom-arranged by the user
- Grid rendering: music editor permits snap-to-grid editing
- Input methods: mouse, QWERTY piano, midi controller.
- Input modes: step input mode and live input mode.
- User preferences: gui color theming, input keybinds, user-configurable instrument libraries.

## 2. Technology Stack
*   **Language:** Rust
*   **GUI Framework:** `imgui-rs` (Immediate Mode GUI for a highly responsive interface).
*   **Notation Font:** Leland (Standard SMuFL-compliant music font).
*   **Audio Output:** `cpal` (Cross-platform audio I/O).
*   **Initial Audio Backend:** `rustysynth` (A SoundFont MIDI synthesizer written in Rust).
*   **Concurrency:** Lock-free data structures (e.g., `crossbeam` or `rtrb`) for safe communication between the GUI/sequencer thread and the high-priority `cpal` audio callback.
*   Other recommended crates:
    - directories: location of different user and system directories.
    - rfd: native file dialogs for loading and saving (its ok that these block the imgui-based gui while open).
    - indexmap: hashmaps that need ordering stability.
