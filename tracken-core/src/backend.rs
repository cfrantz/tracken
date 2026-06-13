//! Sound backends referenced by channels. v1 is SoundFont only.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backend {
    pub name: String,
    pub kind: BackendKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackendKind {
    /// A SoundFont rendered by rustysynth.
    SoundFont { path: PathBuf },
    // future: Nes2A03, Sid, RawMidiOut
}
