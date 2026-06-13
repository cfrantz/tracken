//! A staff: clef, key, ordered voices, and positioned staff events.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::ids::VoiceId;
use crate::note::Element;
use crate::timing::MusicalTime;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Staff {
    pub clef: Clef,
    pub default_key: KeySignature,
    /// A voice's `index` drives its color and (on VPG tracks) its member-channel
    /// binding.
    pub voices: IndexMap<VoiceId, Voice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<StaffEvent>,
}

impl Default for Staff {
    fn default() -> Self {
        Staff {
            clef: Clef::Treble,
            default_key: KeySignature::default(),
            voices: IndexMap::new(),
            events: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Voice {
    pub index: u8,
    /// Time-ordered; monophonic when this staff is backed by a VPG.
    pub elements: Vec<Element>,
}

impl Voice {
    pub fn new(index: u8) -> Self {
        Voice { index, elements: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Clef {
    Treble,
    Bass,
    Alto,
    Tenor,
    Percussion,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySignature {
    /// Circle-of-fifths position: + = sharps, - = flats (-7..=7).
    pub fifths: i8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StaffEvent {
    pub onset: MusicalTime,
    pub kind: StaffEventKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StaffEventKind {
    ClefChange(Clef),
    KeyChange(KeySignature),
    /// Technique text that selects an articulation (e.g. "pizz.").
    TechniqueText(String),
    /// Arbitrary MIDI for automation / special effects, optionally aimed at a
    /// single voice (else the whole part).
    RawMidi {
        target_voice: Option<u8>,
        msg: MidiMessage,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MidiMessage {
    ControlChange { controller: u8, value: u8 },
    ProgramChange(u8),
    PitchBend(i16),
    Raw(Vec<u8>),
}
