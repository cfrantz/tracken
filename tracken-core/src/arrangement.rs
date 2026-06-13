//! The fragment arranger: placements of clips on the (track x time) timeline.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::ids::{ClipId, PartId, PlacementId, TrackId};
use crate::timing::MusicalTime;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Arrangement {
    pub placements: IndexMap<PlacementId, Placement>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub clip: ClipId,
    /// Global start; ALL of the clip's parts share this (time-locked).
    pub start: MusicalTime,
    /// One entry per bound part; an omitted part is silent at this placement.
    pub bindings: Vec<PartBinding>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartBinding {
    pub part: PartId,
    pub track: TrackId,
    /// Chromatic transpose in semitones (v1).
    pub transpose: i8,
    // voice i -> VPG member i is implicit by index.
}
