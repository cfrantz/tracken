//! VPG voice-occupancy analysis: editor logic, never stored.
//!
//! Each note occupies its voice over `[onset, onset + duration)`. Inserting a
//! note picks the lowest-index voice free across that interval (strict blocking
//! — the notated duration is sacred). If none is free, the candidate is rejected
//! with one blocking note reported per voice, and the reason.

use crate::ids::NoteId;
use crate::note::Element;
use crate::staff::Staff;
use crate::timing::{MusicalDuration, MusicalTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    /// Another note starts at exactly this onset in that voice.
    Simultaneity,
    /// A longer note from an earlier onset still sounds at this onset.
    SustainOverlap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub voice_index: u8,
    pub blocking_note: NoteId,
    pub kind: BlockKind,
}

/// Outcome of trying to place a note on a VPG staff with `member_count` voices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceAssignment {
    /// Assign the candidate to this voice index.
    Assign(u8),
    /// No free voice; one blocker per occupied voice (in index order).
    Rejected(Vec<Block>),
}

fn overlaps(
    a_on: MusicalTime,
    a_dur: MusicalDuration,
    b_on: MusicalTime,
    b_dur: MusicalDuration,
) -> bool {
    let a_end = a_on.0 + a_dur.0;
    let b_end = b_on.0 + b_dur.0;
    a_on.0 < b_end && b_on.0 < a_end
}

/// First note in `elements` that blocks `[onset, onset + dur)`, if any.
fn blocker_in(
    elements: &[Element],
    voice_index: u8,
    onset: MusicalTime,
    dur: MusicalDuration,
) -> Option<Block> {
    for el in elements {
        if let Element::Note(n) = el {
            if overlaps(n.onset, n.duration, onset, dur) {
                let kind = if n.onset == onset {
                    BlockKind::Simultaneity
                } else {
                    BlockKind::SustainOverlap
                };
                return Some(Block { voice_index, blocking_note: n.id, kind });
            }
        }
    }
    None
}

/// Decide where a candidate note of `[onset, onset + dur)` goes on `staff`,
/// given a VPG of `member_count` voices (voice indices `0..member_count`).
pub fn assign(
    staff: &Staff,
    member_count: u8,
    onset: MusicalTime,
    dur: MusicalDuration,
) -> VoiceAssignment {
    let mut blocks = Vec::new();
    for vi in 0..member_count {
        let elements: &[Element] = staff
            .voices
            .values()
            .find(|v| v.index == vi)
            .map(|v| v.elements.as_slice())
            .unwrap_or(&[]);
        match blocker_in(elements, vi, onset, dur) {
            None => return VoiceAssignment::Assign(vi),
            Some(b) => blocks.push(b),
        }
    }
    VoiceAssignment::Rejected(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{NoteId, VoiceId};
    use crate::note::Note;
    use crate::pitch::{Pitch, Step};
    use crate::staff::Voice;
    use indexmap::IndexMap;

    fn t(q: i64) -> MusicalTime {
        MusicalTime::quarters(q)
    }
    fn d(q: i64) -> MusicalDuration {
        MusicalDuration::quarters(q)
    }
    fn note(id: u64, onset: i64, dur: i64) -> Element {
        Element::Note(Note::single(NoteId(id), t(onset), d(dur), Pitch::new(Step::C, 0, 4)))
    }
    fn staff_with(voices: Vec<(u8, Vec<Element>)>) -> Staff {
        let mut vs = IndexMap::new();
        for (i, (idx, els)) in voices.into_iter().enumerate() {
            vs.insert(VoiceId(i as u64), Voice { index: idx, elements: els });
        }
        Staff { voices: vs, ..Default::default() }
    }

    #[test]
    fn assigns_lowest_free_voice() {
        let s = staff_with(vec![(0, vec![note(1, 0, 1)]), (1, vec![])]);
        assert_eq!(assign(&s, 2, t(0), d(1)), VoiceAssignment::Assign(1));
    }

    #[test]
    fn free_after_note_ends() {
        // voice 0 note [0,1); candidate [1,2) does not overlap -> voice 0
        let s = staff_with(vec![(0, vec![note(1, 0, 1)]), (1, vec![])]);
        assert_eq!(assign(&s, 2, t(1), d(1)), VoiceAssignment::Assign(0));
    }

    #[test]
    fn rejects_on_simultaneity() {
        let s = staff_with(vec![(0, vec![note(1, 0, 1)]), (1, vec![note(2, 0, 1)])]);
        match assign(&s, 2, t(0), d(1)) {
            VoiceAssignment::Rejected(b) => {
                assert_eq!(b.len(), 2);
                assert!(b.iter().all(|x| x.kind == BlockKind::Simultaneity));
            }
            other => panic!("expected rejection, got {other:?}"),
        }
    }

    #[test]
    fn distinguishes_sustain_from_simultaneity() {
        // voice 0 long note [0,4); voice 1 note [2,3); candidate [2,3)
        let s = staff_with(vec![(0, vec![note(1, 0, 4)]), (1, vec![note(2, 2, 1)])]);
        match assign(&s, 2, t(2), d(1)) {
            VoiceAssignment::Rejected(b) => {
                let v0 = b.iter().find(|x| x.voice_index == 0).unwrap();
                assert_eq!(v0.kind, BlockKind::SustainOverlap);
                let v1 = b.iter().find(|x| x.voice_index == 1).unwrap();
                assert_eq!(v1.kind, BlockKind::Simultaneity);
            }
            other => panic!("expected rejection, got {other:?}"),
        }
    }
}
