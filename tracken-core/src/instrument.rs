//! Instruments and their articulation -> backend mappings.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::ids::ArticulationId;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instrument {
    pub name: String,
    pub default_articulation: ArticulationId,
    pub articulations: IndexMap<ArticulationId, Articulation>,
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
