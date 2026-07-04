//! The fragment arranger: placements of clips on the (track x time) timeline.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::clip::Clip;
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

impl Arrangement {
    /// Returns every placement active at `at`, paired with its clip-local time,
    /// in the `placements` iteration order.
    ///
    /// A placement is active at `at` if `p.start <= at < p.start + clips[p.clip].length`.
    /// Placements whose clip ID is missing from `clips` are skipped.
    pub fn placements_at(&self, clips: &IndexMap<ClipId, Clip>, at: MusicalTime) -> Vec<(PlacementId, MusicalTime)> {
        self.placements
            .iter()
            .filter_map(|(&id, p)| {
                let clip = clips.get(&p.clip)?;
                let end = p.start + clip.length;
                if p.start <= at && at < end {
                    Some((id, MusicalTime(at.0 - p.start.0)))
                } else {
                    None
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::MeterMap;
    use crate::timing::MusicalDuration;

    #[test]
    fn test_placements_at_mid_span_and_boundary() {
        let clip_id = ClipId(1);
        let clip = Clip {
            name: "Test Clip".to_string(),
            meter_map: MeterMap::default(),
            length: MusicalDuration::quarters(4),
            parts: IndexMap::new(),
            default_binding: vec![],
        };

        let mut clips = IndexMap::new();
        clips.insert(clip_id, clip);

        let placement_id = PlacementId(1);
        let placement = Placement {
            clip: clip_id,
            start: MusicalTime::quarters(2),
            bindings: vec![],
        };

        let mut arrangement = Arrangement::default();
        arrangement.placements.insert(placement_id, placement);

        // Query before start (not active)
        let active = arrangement.placements_at(&clips, MusicalTime::quarters(1));
        assert!(active.is_empty());

        // Query exactly at start (active, local time 0)
        let active = arrangement.placements_at(&clips, MusicalTime::quarters(2));
        assert_eq!(active, vec![(placement_id, MusicalTime::ZERO)]);

        // Query mid-span (active, local time 1)
        let active = arrangement.placements_at(&clips, MusicalTime::quarters(3));
        assert_eq!(active, vec![(placement_id, MusicalTime::quarters(1))]);

        // Query exactly at start + length (inactive)
        let active = arrangement.placements_at(&clips, MusicalTime::quarters(6));
        assert!(active.is_empty());

        // Query after start + length (inactive)
        let active = arrangement.placements_at(&clips, MusicalTime::quarters(7));
        assert!(active.is_empty());
    }

    #[test]
    fn test_placements_at_overlapping_and_non_dyadic() {
        let clip_id_1 = ClipId(1);
        let clip_1 = Clip {
            name: "Clip 1".to_string(),
            meter_map: MeterMap::default(),
            length: MusicalDuration::frac(4, 3),
            parts: IndexMap::new(),
            default_binding: vec![],
        };

        let clip_id_2 = ClipId(2);
        let clip_2 = Clip {
            name: "Clip 2".to_string(),
            meter_map: MeterMap::default(),
            length: MusicalDuration::quarters(2),
            parts: IndexMap::new(),
            default_binding: vec![],
        };

        let mut clips = IndexMap::new();
        clips.insert(clip_id_1, clip_1);
        clips.insert(clip_id_2, clip_2);

        let pl_id_1 = PlacementId(1);
        let pl_id_2 = PlacementId(2);

        let placement_1 = Placement {
            clip: clip_id_1,
            start: MusicalTime::frac(1, 3),
            bindings: vec![],
        };

        let placement_2 = Placement {
            clip: clip_id_2,
            start: MusicalTime::frac(2, 3),
            bindings: vec![],
        };

        let mut arrangement = Arrangement::default();
        arrangement.placements.insert(pl_id_1, placement_1);
        arrangement.placements.insert(pl_id_2, placement_2);

        // Query at 2/3 quarters (non-dyadic)
        // Placement 1: active, local time = 2/3 - 1/3 = 1/3
        // Placement 2: active, local time = 2/3 - 2/3 = 0
        let active = arrangement.placements_at(&clips, MusicalTime::frac(2, 3));
        assert_eq!(
            active,
            vec![
                (pl_id_1, MusicalTime::frac(1, 3)),
                (pl_id_2, MusicalTime::ZERO),
            ]
        );
    }
}
