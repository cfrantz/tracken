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

impl MeterMap {
    /// The meter in effect at `at`.
    pub fn meter_at(&self, at: num_rational::Rational64) -> (u8, u8) {
        let mut cur = (4u8, 4u8);
        for p in &self.points {
            if p.pos.0 <= at {
                cur = (p.numerator, p.denominator);
            } else {
                break;
            }
        }
        cur
    }

    /// Length in quarters of the measure containing `at`.
    pub fn measure_len_at(&self, at: num_rational::Rational64) -> num_rational::Rational64 {
        let (num, den) = self.meter_at(at);
        num_rational::Rational64::new(num as i64 * 4, den.max(1) as i64)
    }

    /// The smallest barline position `>= t` (t itself when it sits on one).
    pub fn bar_ceil(&self, t: MusicalTime) -> MusicalTime {
        let zero = num_rational::Rational64::from_integer(0);
        let mut bar = zero;
        let mut guard = 0;
        while bar < t.0 && guard < 100_000 {
            let mlen = self.measure_len_at(bar);
            if mlen <= zero {
                break;
            }
            bar += mlen;
            guard += 1;
        }
        MusicalTime(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_ceil_rounds_up_in_common_time() {
        let m = MeterMap::default(); // 4/4
        assert_eq!(m.bar_ceil(MusicalTime::frac(7, 2)), MusicalTime::quarters(4));
        assert_eq!(m.bar_ceil(MusicalTime::quarters(4)), MusicalTime::quarters(4));
        assert_eq!(m.bar_ceil(MusicalTime::frac(17, 4)), MusicalTime::quarters(8));
        assert_eq!(m.bar_ceil(MusicalTime::ZERO), MusicalTime::ZERO);
    }

    #[test]
    fn bar_ceil_follows_meter_changes() {
        // 4/4 for one bar, then 3/4
        let m = MeterMap {
            points: vec![
                MeterPoint { pos: MusicalTime::ZERO, numerator: 4, denominator: 4 },
                MeterPoint { pos: MusicalTime::quarters(4), numerator: 3, denominator: 4 },
            ],
        };
        assert_eq!(m.bar_ceil(MusicalTime::quarters(5)), MusicalTime::quarters(7));
        assert_eq!(m.bar_ceil(MusicalTime::quarters(8)), MusicalTime::quarters(10));
    }
}
