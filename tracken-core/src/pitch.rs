//! Spelled pitch (F#=/=Gb preserved) with an optional microtonal offset.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Step {
    C,
    D,
    E,
    F,
    G,
    A,
    B,
}

impl Step {
    /// Diatonic index within an octave (C=0, D=1, ... B=6).
    pub fn index(self) -> i32 {
        match self {
            Step::C => 0,
            Step::D => 1,
            Step::E => 2,
            Step::F => 3,
            Step::G => 4,
            Step::A => 5,
            Step::B => 6,
        }
    }

    /// Semitones above C for the natural step within an octave.
    pub fn semitone(self) -> i32 {
        match self {
            Step::C => 0,
            Step::D => 2,
            Step::E => 4,
            Step::F => 5,
            Step::G => 7,
            Step::A => 9,
            Step::B => 11,
        }
    }
}

/// A spelled pitch. `alter` is the accidental in semitones (-2..=2 typical);
/// `cents` is an optional fine microtonal deviation, realized as a per-channel
/// pitch bend on VPG / microtonal tracks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pitch {
    pub step: Step,
    pub alter: i8,
    pub octave: i8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cents: Option<i16>,
}

impl Pitch {
    pub fn new(step: Step, alter: i8, octave: i8) -> Self {
        Pitch { step, alter, octave, cents: None }
    }

    /// MIDI note number (middle C / C4 = 60), ignoring `cents`.
    pub fn midi(self) -> i32 {
        (self.octave as i32 + 1) * 12 + self.step.semitone() + self.alter as i32
    }

    /// Absolute diatonic staff position (octave * 7 + step), ignoring accidentals.
    /// Drives vertical placement on a staff.
    pub fn diatonic(self) -> i32 {
        self.octave as i32 * 7 + self.step.index()
    }
}
