//! Instruments and their articulation -> backend mappings.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::ids::ArticulationId;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instrument {
    pub name: String,
    /// Sounding pitch offset from written notation, in semitones (a transposing
    /// instrument). Applied at compile only — notation stays as written. E.g. a
    /// bass that sounds an octave below its notation has `transpose: -12`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub transpose: i8,
    pub default_articulation: ArticulationId,
    pub articulations: IndexMap<ArticulationId, Articulation>,
}

fn is_zero(v: &i8) -> bool {
    *v == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Articulation {
    pub name: String,
    pub trigger: ArticulationTrigger,
    pub midi: MidiArticulation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArticulationTrigger {
    /// The instrument's default articulation.
    Default,
    /// Selected by a technique-text marking (e.g. "pizz.").
    TechniqueText(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiArticulation {
    pub bank: u16,
    pub program: u8,
}
