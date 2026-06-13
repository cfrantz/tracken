//! The global tempo map (quarter-note BPM over musical time).

use serde::{Deserialize, Serialize};

use crate::timing::MusicalTime;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoMap {
    pub points: Vec<TempoPoint>,
}

impl Default for TempoMap {
    fn default() -> Self {
        TempoMap {
            points: vec![TempoPoint { pos: MusicalTime::ZERO, bpm: 120.0, curve: TempoCurve::Step }],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoPoint {
    pub pos: MusicalTime,
    /// Quarter-note BPM at/after `pos`.
    pub bpm: f64,
    pub curve: TempoCurve,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TempoCurve {
    /// Hold this tempo until the next point.
    Step,
    /// Linearly ramp from this tempo to the next point's tempo.
    LinearToNext,
}
