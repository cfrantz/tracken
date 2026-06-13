//! Clips: notation-canonical fragments authored once and placed many times.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::ids::{PartId, TrackId};
use crate::staff::Staff;
use crate::timing::{MusicalDuration, MusicalTime};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub name: String,
    /// Shared barline grid for all parts — display only, no playback effect.
    pub meter_map: MeterMap,
    /// Explicit length; may exceed content (trailing space).
    pub length: MusicalDuration,
    pub parts: IndexMap<PartId, Part>,
    /// part -> track, captured at authoring; a Placement may override per part.
    #[serde(default)]
    pub default_binding: Vec<DefaultBind>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    pub kind: PartKind,
    /// Expected polyphony; must be <= the member count of a target VPG track.
    pub voice_count: u8,
    pub staff: Staff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartKind {
    Pitched,
    Percussion,
    DrumMap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultBind {
    pub part: PartId,
    pub track: TrackId,
}

/// Time-signature changes within a clip (barlines / beaming only).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeterMap {
    pub points: Vec<MeterPoint>,
}

impl Default for MeterMap {
    fn default() -> Self {
        MeterMap {
            points: vec![MeterPoint { pos: MusicalTime::ZERO, numerator: 4, denominator: 4 }],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeterPoint {
    pub pos: MusicalTime,
    pub numerator: u8,
    pub denominator: u8,
}
