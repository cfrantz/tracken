//! `tracken-engine` — the real-time playback side.
//!
//! Owns the compiled `Performance` snapshot, the sequencer that runs inside the
//! cpal audio callback, the `Backend` trait (rustysynth in v1), and the lock-free
//! handoff (`arc_swap` for the snapshot, `rtrb` for live input / feedback).
//! See `docs/DESIGN.md`.
