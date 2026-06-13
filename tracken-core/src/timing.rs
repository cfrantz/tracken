//! Musical time as exact rationals, plus the project tick resolution.
//!
//! Onsets and durations are exact rationals measured in **quarter notes**, so
//! tuplets and odd meters never accumulate rounding error. The project [`Ppq`]
//! (pulses per quarter note) converts that rational time to integer ticks for
//! playback and MIDI export; real time then comes from integrating the tempo map.

use num_rational::Rational64;
use serde::{Deserialize, Serialize};

/// A position in musical time, in quarter notes from a reference origin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MusicalTime(pub Rational64);

/// A span of musical time, in quarter notes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MusicalDuration(pub Rational64);

/// Project tick resolution: pulses (ticks) per quarter note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ppq(pub u32);

impl Default for Ppq {
    fn default() -> Self {
        // 960 divides cleanly by common subdivisions incl. triplets (960/3 = 320).
        Ppq(960)
    }
}

impl MusicalTime {
    pub const ZERO: MusicalTime = MusicalTime(Rational64::new_raw(0, 1));

    /// A whole number of quarter notes.
    pub fn quarters(q: i64) -> Self {
        MusicalTime(Rational64::from_integer(q))
    }

    /// A rational number of quarter notes (e.g. `frac(1, 3)` = a triplet eighth).
    pub fn frac(num: i64, den: i64) -> Self {
        MusicalTime(Rational64::new(num, den))
    }

    /// Convert this position to integer ticks at the given resolution (rounded).
    pub fn to_ticks(self, ppq: Ppq) -> i64 {
        ticks_of(self.0, ppq)
    }
}

impl MusicalDuration {
    /// A whole number of quarter notes.
    pub fn quarters(q: i64) -> Self {
        MusicalDuration(Rational64::from_integer(q))
    }

    /// A rational number of quarter notes (e.g. `frac(1, 3)` = a triplet eighth).
    pub fn frac(num: i64, den: i64) -> Self {
        MusicalDuration(Rational64::new(num, den))
    }

    /// Convert this duration to integer ticks at the given resolution (rounded).
    pub fn to_ticks(self, ppq: Ppq) -> i64 {
        ticks_of(self.0, ppq)
    }
}

impl MusicalTime {
    /// This position as a floating-point number of quarter notes.
    pub fn as_quarters_f64(self) -> f64 {
        ratio_f64(self.0)
    }
}

impl MusicalDuration {
    /// This duration as a floating-point number of quarter notes.
    pub fn as_quarters_f64(self) -> f64 {
        ratio_f64(self.0)
    }
}

impl std::ops::Add for MusicalTime {
    type Output = MusicalTime;
    fn add(self, rhs: MusicalTime) -> MusicalTime {
        MusicalTime(self.0 + rhs.0)
    }
}

impl std::ops::Add<MusicalDuration> for MusicalTime {
    type Output = MusicalTime;
    fn add(self, rhs: MusicalDuration) -> MusicalTime {
        MusicalTime(self.0 + rhs.0)
    }
}

fn ratio_f64(r: Rational64) -> f64 {
    *r.numer() as f64 / *r.denom() as f64
}

fn ticks_of(quarters: Rational64, ppq: Ppq) -> i64 {
    let t = quarters * Rational64::from_integer(ppq.0 as i64);
    // round half away from zero
    (*t.numer() as f64 / *t.denom() as f64).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarter_note_is_one_ppq() {
        let q = MusicalDuration(Rational64::new(1, 1));
        assert_eq!(q.to_ticks(Ppq(960)), 960);
    }

    #[test]
    fn triplet_eighth_is_exact() {
        // an eighth-note triplet member = 1/3 of a quarter
        let trip = MusicalDuration(Rational64::new(1, 3));
        assert_eq!(trip.to_ticks(Ppq(960)), 320);
    }
}
