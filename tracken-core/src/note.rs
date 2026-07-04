//! Notes, rests, and per-note expressive markings.

use serde::{Deserialize, Serialize};
use smallvec::{smallvec, SmallVec};

use crate::ids::{ArticulationId, NoteId};
use crate::pitch::Pitch;
use crate::staff::TextEvent;
use crate::timing::{MusicalDuration, MusicalTime};

/// The string a note's cents annotation box displays, derived from its
/// microtonal offset (e.g. `+37¢`, `-12¢`).
pub fn cents_label_text(cents: i16) -> String {
    format!("{cents:+}¢")
}

/// An element occupying a position in a [`Voice`](crate::staff::Voice): a sounding
/// note (one or more pitches) or a rest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Element {
    Note(Note),
    Rest(Rest),
}

impl Element {
    pub fn onset(&self) -> MusicalTime {
        match self {
            Element::Note(n) => n.onset,
            Element::Rest(r) => r.onset,
        }
    }
    pub fn duration(&self) -> MusicalDuration {
        match self {
            Element::Note(n) => n.duration,
            Element::Rest(r) => r.duration,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: NoteId,
    pub onset: MusicalTime,
    pub duration: MusicalDuration,
    /// 1 pitch = a single note; >1 = a chord (allowed only on `Single`-backed
    /// staves — VPG voices are strictly monophonic, so chords there are
    /// simultaneity across voices).
    pub pitches: SmallVec<[Pitch; 1]>,
    #[serde(default)]
    pub tie_to_next: bool,
    #[serde(default)]
    pub gliss_to_next: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub articulation: Option<ArticulationId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markings: Vec<Marking>,
    /// Explicit strict-block override: cut a still-sounding note in this voice
    /// (deliberate retrigger/steal). Never applied silently.
    #[serde(default)]
    pub cut_prev: bool,
    /// Positionable/styleable annotation box for this note's microtonal cents
    /// offset. Present iff some pitch has a non-zero `cents`. The box's text is
    /// derived from the cents value (see [`cents_label_text`]); the
    /// [`TextEvent::text`] field is unused for these boxes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cents_label: Option<TextEvent>,
}

impl Note {
    pub fn single(id: NoteId, onset: MusicalTime, duration: MusicalDuration, pitch: Pitch) -> Self {
        Note {
            id,
            onset,
            duration,
            pitches: smallvec![pitch],
            tie_to_next: false,
            gliss_to_next: false,
            articulation: None,
            markings: Vec::new(),
            cut_prev: false,
            cents_label: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rest {
    pub onset: MusicalTime,
    pub duration: MusicalDuration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Marking {
    Staccato,
    Accent,
    Tenuto,
    Marcato,
    Fermata,
    SlurStart,
    SlurEnd,
    Dynamic(Dynamic),
    Trill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dynamic {
    Pppp,
    Ppp,
    Pp,
    P,
    Mp,
    Mf,
    F,
    Ff,
    Fff,
    Ffff,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cents_label_text_formats_sign() {
        assert_eq!(cents_label_text(37), "+37¢");
        assert_eq!(cents_label_text(-12), "-12¢");
        assert_eq!(cents_label_text(0), "+0¢");
    }
}
