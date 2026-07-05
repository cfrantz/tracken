//! A staff: clef, key, ordered voices, and positioned staff events.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::ids::{VoiceId, TextEventId};
use crate::note::Element;
use crate::pitch::Step;
use crate::timing::MusicalTime;
use crate::track::Color;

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

impl KeySignature {
    /// The key's base alteration for a step: +1 for sharped steps in sharp
    /// keys, -1 for flatted steps in flat keys, else 0 (circle-of-fifths
    /// accidental order).
    pub fn alter_of(self, step: Step) -> i8 {
        use crate::pitch::Step::*;
        const SHARP_ORDER: [Step; 7] = [F, C, G, D, A, E, B];
        const FLAT_ORDER: [Step; 7] = [B, E, A, D, G, C, F];
        let n = (self.fifths.unsigned_abs() as usize).min(7);
        if self.fifths > 0 && SHARP_ORDER[..n].contains(&step) {
            1
        } else if self.fifths < 0 && FLAT_ORDER[..n].contains(&step) {
            -1
        } else {
            0
        }
    }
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
        /// The visible score box (only meaningful for `ControlChange`, the one msg
        /// we give UI/compile). Its `text` is unused — display derives from the
        /// controller name + value in the app layer.
        label: TextEvent,
    },
    Text(TextEvent),
    /// Change the MIDI instrument for this part (or one voice) from this onset
    /// until the next change. Playback-affecting (see compile.rs); the embedded
    /// `label` is the visible score box (its `text` is unused — display derives
    /// from the preset name in the app layer).
    ProgramChange {
        /// None = every voice of the part (e.g. all VPG members); Some(v) = only
        /// voice index v.
        target_voice: Option<u8>,
        bank: u16,
        program: u8,
        label: TextEvent,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextEvent {
    pub id: TextEventId,
    pub text: String,
    /// Box top-left as an offset (staff spaces) from the anchor point
    /// (anchor = x at the owning StaffEvent's onset, top line of its staff).
    pub box_dx: f32,
    pub box_dy: f32,
    pub font_size: f32,
    pub bg: Color,
    pub outline: Color,
    /// Text fill color; defaults to white (kept separate from the outline).
    #[serde(default = "default_text_color")]
    pub text_color: Color,
    pub outline_thickness: f32,
    pub leader: bool,
    /// Leader vertices after the box, as offsets (staff spaces) from the anchor;
    /// the last is the tip, earlier ones are joints. Empty ⇒ tip at the onset.
    #[serde(default)]
    pub leader_points: Vec<[f32; 2]>,
    /// Leader color; `None` uses the box outline color.
    #[serde(default)]
    pub leader_color: Option<Color>,
    /// Leader thickness; `None` uses `outline_thickness`.
    #[serde(default)]
    pub leader_thickness: Option<f32>,
    /// Decoration drawn at the leader endpoint (tip).
    #[serde(default)]
    pub leader_tip: LeaderTip,
}

/// The marker drawn at a leader's endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LeaderTip {
    #[default]
    None,
    Square,
    Circle,
    Arrow,
}

fn default_text_color() -> Color {
    Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }
}

impl TextEvent {
    /// The default annotation box for a note's cents offset: matches the old
    /// bare `¢` label (no fill, no outline, no leader, sitting just above the
    /// onset) so existing scores look unchanged until the box is styled. Its
    /// `text` is unused — display is derived from the note's cents.
    pub fn default_cents_label(id: TextEventId) -> Self {
        TextEvent {
            id,
            text: String::new(),
            box_dx: 0.0,
            box_dy: -4.0,
            font_size: 13.0,
            bg: Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
            outline: Color { r: 0.7, g: 0.7, b: 0.78, a: 1.0 },
            text_color: default_text_color(),
            outline_thickness: 0.0,
            leader: false,
            leader_points: Vec::new(),
            leader_color: None,
            leader_thickness: None,
            leader_tip: LeaderTip::None,
        }
    }

    /// The default box for a program-change annotation: a visible labeled callout
    /// (semi-transparent fill, light outline, leader on), matching the free
    /// text-event default. Its `text` is unused — display derives from the preset.
    pub fn default_program_label(id: TextEventId) -> Self {
        TextEvent {
            id,
            text: String::new(),
            box_dx: 1.5,
            box_dy: -5.0,
            font_size: 13.0,
            bg: Color { r: 0.12, g: 0.12, b: 0.16, a: 0.85 },
            outline: Color { r: 0.7, g: 0.7, b: 0.78, a: 1.0 },
            text_color: Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            outline_thickness: 1.0,
            leader: true,
            leader_points: Vec::new(),
            leader_color: None,
            leader_thickness: None,
            leader_tip: LeaderTip::None,
        }
    }

    /// The default box for a control-change annotation: a visible labeled callout
    /// (semi-transparent fill, light outline, leader on), matching the free
    /// text-event default. Its `text` is unused — display derives from the controller.
    pub fn default_cc_label(id: TextEventId) -> Self {
        TextEvent {
            id,
            text: String::new(),
            box_dx: 1.5,
            box_dy: -5.0,
            font_size: 13.0,
            bg: Color { r: 0.12, g: 0.12, b: 0.16, a: 0.85 },
            outline: Color { r: 0.7, g: 0.7, b: 0.78, a: 1.0 },
            text_color: Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            outline_thickness: 1.0,
            leader: true,
            leader_points: Vec::new(),
            leader_color: None,
            leader_thickness: None,
            leader_tip: LeaderTip::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MidiMessage {
    ControlChange { controller: u8, value: u8 },
    ProgramChange(u8),
    PitchBend(i16),
    Raw(Vec<u8>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitch::Step;

    #[test]
    fn alter_of_cases() {
        let c_maj = KeySignature { fifths: 0 };
        assert_eq!(c_maj.alter_of(Step::C), 0);
        assert_eq!(c_maj.alter_of(Step::F), 0);

        let g_maj = KeySignature { fifths: 1 };
        assert_eq!(g_maj.alter_of(Step::F), 1);
        assert_eq!(g_maj.alter_of(Step::C), 0);

        let d_maj = KeySignature { fifths: 2 };
        assert_eq!(d_maj.alter_of(Step::F), 1);
        assert_eq!(d_maj.alter_of(Step::C), 1);
        assert_eq!(d_maj.alter_of(Step::G), 0);

        let f_maj = KeySignature { fifths: -1 };
        assert_eq!(f_maj.alter_of(Step::B), -1);
        assert_eq!(f_maj.alter_of(Step::E), 0);

        let bb_maj = KeySignature { fifths: -2 };
        assert_eq!(bb_maj.alter_of(Step::B), -1);
        assert_eq!(bb_maj.alter_of(Step::E), -1);
        assert_eq!(bb_maj.alter_of(Step::A), 0);
    }
}
