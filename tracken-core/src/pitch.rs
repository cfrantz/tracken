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

/// Spell a MIDI note number as a pitch appropriate for `key`: flat keys spell
/// the black keys as Db/Eb/Gb/Ab/Bb, everything else keeps the sharp spelling.
pub fn spell_midi(midi: i32, key: crate::staff::KeySignature) -> Pitch {
    let octave = (midi.div_euclid(12) - 1) as i8;
    let (step, alter) = if key.fifths < 0 {
        match midi.rem_euclid(12) {
            0 => (Step::C, 0),
            1 => (Step::D, -1),
            2 => (Step::D, 0),
            3 => (Step::E, -1),
            4 => (Step::E, 0),
            5 => (Step::F, 0),
            6 => (Step::G, -1),
            7 => (Step::G, 0),
            8 => (Step::A, -1),
            9 => (Step::A, 0),
            10 => (Step::B, -1),
            _ => (Step::B, 0),
        }
    } else {
        match midi.rem_euclid(12) {
            0 => (Step::C, 0),
            1 => (Step::C, 1),
            2 => (Step::D, 0),
            3 => (Step::D, 1),
            4 => (Step::E, 0),
            5 => (Step::F, 0),
            6 => (Step::F, 1),
            7 => (Step::G, 0),
            8 => (Step::G, 1),
            9 => (Step::A, 0),
            10 => (Step::A, 1),
            _ => (Step::B, 0),
        }
    };
    Pitch::new(step, alter, octave)
}

/// The next scale degree above `p` in `key` (the trill's upper neighbor):
/// one diatonic step up, with the key's base alteration for that step.
pub fn diatonic_upper(p: Pitch, key: crate::staff::KeySignature) -> Pitch {
    let (next_step, wrap) = match p.step {
        Step::C => (Step::D, false),
        Step::D => (Step::E, false),
        Step::E => (Step::F, false),
        Step::F => (Step::G, false),
        Step::G => (Step::A, false),
        Step::A => (Step::B, false),
        Step::B => (Step::C, true),
    };
    let next_octave = if wrap { p.octave + 1 } else { p.octave };
    let alter = key.alter_of(next_step);
    Pitch {
        step: next_step,
        alter,
        octave: next_octave,
        cents: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::staff::KeySignature;

    #[test]
    fn test_spell_midi() {
        let flat_key = KeySignature { fifths: -3 }; // Eb Major
        let sharp_key = KeySignature { fifths: 1 }; // G Major

        // MIDI 68 is G#/Ab
        let p_flat = spell_midi(68, flat_key);
        assert_eq!(p_flat.step, Step::A);
        assert_eq!(p_flat.alter, -1);
        assert_eq!(p_flat.octave, 4);

        let p_sharp = spell_midi(68, sharp_key);
        assert_eq!(p_sharp.step, Step::G);
        assert_eq!(p_sharp.alter, 1);
        assert_eq!(p_sharp.octave, 4);
    }

    #[test]
    fn diatonic_upper_cases() {
        let c_major = KeySignature { fifths: 0 };
        let g_major = KeySignature { fifths: 1 };

        let c4 = Pitch::new(Step::C, 0, 4);
        let d4 = diatonic_upper(c4, c_major);
        assert_eq!(d4.step, Step::D);
        assert_eq!(d4.alter, 0);
        assert_eq!(d4.octave, 4);
        assert_eq!(d4.midi(), 62);

        let e4 = Pitch::new(Step::E, 0, 4);
        let f4 = diatonic_upper(e4, c_major);
        assert_eq!(f4.step, Step::F);
        assert_eq!(f4.alter, 0);
        assert_eq!(f4.octave, 4);
        assert_eq!(f4.midi(), 65);

        let fsharp4 = Pitch::new(Step::F, 1, 4);
        let g4 = diatonic_upper(fsharp4, g_major);
        assert_eq!(g4.step, Step::G);
        assert_eq!(g4.alter, 0);
        assert_eq!(g4.octave, 4);
        assert_eq!(g4.midi(), 67);
    }
}
