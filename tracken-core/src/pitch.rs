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

/// The enharmonic spellings of `midi` to cycle through, octave-adjusted so each
/// has `midi() == midi`, ordered `(|alter|, step index)` — simplest first. Uses
/// only single-accidental/natural spellings (`|alter| <= 1`) when at least two
/// exist, so respell is a clean toggle for accidentals; the D/G/A naturals have
/// no such neighbor, so they fall back to `|alter| <= 2` (e.g. `D <-> C## <-> Ebb`).
fn enharmonic_spellings(midi: i32) -> Vec<Pitch> {
    let collect = |max_alter: i32| {
        let mut out = Vec::new();
        for step in [Step::C, Step::D, Step::E, Step::F, Step::G, Step::A, Step::B] {
            // octave whose natural for `step` sits nearest `midi`
            let octave = ((midi - step.semitone()) as f32 / 12.0).round() as i32 - 1;
            let natural = (octave + 1) * 12 + step.semitone();
            let alter = midi - natural;
            if alter.abs() <= max_alter {
                out.push(Pitch::new(step, alter as i8, octave as i8));
            }
        }
        out.sort_by_key(|p| (p.alter.unsigned_abs(), p.step.index()));
        out
    };
    let simple = collect(1);
    if simple.len() >= 2 {
        simple
    } else {
        collect(2)
    }
}

/// The next enharmonic spelling of `p` (same `midi()`, `cents` preserved),
/// cycling through the `|alter| <= 2` equivalents. A pitch outside that set
/// (e.g. a triple accidental) normalizes to the simplest spelling.
pub fn respell(p: Pitch) -> Pitch {
    let opts = enharmonic_spellings(p.midi());
    let next = match opts
        .iter()
        .position(|q| q.step == p.step && q.alter == p.alter && q.octave == p.octave)
    {
        Some(i) => opts[(i + 1) % opts.len()],
        None => opts[0],
    };
    Pitch { cents: p.cents, ..next }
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

    #[test]
    fn respell_black_key_toggles_common_pair() {
        let cs4 = Pitch::new(Step::C, 1, 4); // midi 61
        assert_eq!(cs4.midi(), 61);

        // C# and Db are both single-accidental, so respell is a clean toggle —
        // no double-sharp B## in the cycle.
        let db4 = respell(cs4);
        assert_eq!((db4.step, db4.alter, db4.octave), (Step::D, -1, 4));
        assert_eq!(db4.midi(), 61);
        assert_eq!(respell(db4), cs4);
    }

    #[test]
    fn respell_c_natural_toggles_with_b_sharp() {
        // C natural's only single-accidental neighbor is B#; no Dbb in the cycle.
        let c4 = Pitch::new(Step::C, 0, 4); // midi 60
        let bs3 = respell(c4);
        assert_eq!((bs3.step, bs3.alter, bs3.octave), (Step::B, 1, 3));
        assert_eq!(respell(bs3), c4);
        for p in [c4, bs3] {
            assert_eq!(p.midi(), 60);
        }
    }

    #[test]
    fn respell_d_natural_uses_double_accidentals() {
        // D/G/A naturals have no single-accidental neighbor, so the cycle falls
        // back to double accidentals: D -> C## -> Ebb -> D.
        let d4 = Pitch::new(Step::D, 0, 4); // midi 62
        let css4 = respell(d4);
        assert_eq!((css4.step, css4.alter, css4.octave), (Step::C, 2, 4));
        let ebb4 = respell(css4);
        assert_eq!((ebb4.step, ebb4.alter, ebb4.octave), (Step::E, -2, 4));
        assert_eq!(respell(ebb4), d4);
        for p in [d4, css4, ebb4] {
            assert_eq!(p.midi(), 62);
        }
    }

    #[test]
    fn respell_across_octave_boundary() {
        let b4 = Pitch::new(Step::B, 0, 4); // midi 71
        let cb5 = respell(b4);
        assert_eq!((cb5.step, cb5.alter, cb5.octave), (Step::C, -1, 5));
        assert_eq!(cb5.midi(), 71);

        let e4 = Pitch::new(Step::E, 0, 4); // midi 64
        let fb4 = respell(e4);
        assert_eq!((fb4.step, fb4.alter, fb4.octave), (Step::F, -1, 4));
        assert_eq!(fb4.midi(), 64);
    }

    #[test]
    fn respell_preserves_cents() {
        let mut cs4 = Pitch::new(Step::C, 1, 4);
        cs4.cents = Some(-14);
        let db4 = respell(cs4);
        assert_eq!(db4.step, Step::D);
        assert_eq!(db4.cents, Some(-14));
    }
}
