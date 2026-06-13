//! `tracken-core` — pure data model, commands, compilation, and notation layout.
//!
//! This crate is intentionally free of any GUI or audio dependencies so that the
//! model, command/undo system, compilation, VPG occupancy logic, and notation
//! layout engine can all be unit-tested headlessly. See `docs/DESIGN.md`.

pub mod timing;

pub use timing::{MusicalDuration, MusicalTime, Ppq};
