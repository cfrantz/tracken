//! The compiled `Performance`: a flat, time-sorted list of backend events that
//! the audio thread reads. Events are timestamped in **seconds** from the start
//! (sample-rate independent); the engine converts to frames at playback.

/// A single backend event on one MIDI channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerfEvent {
    /// Seconds from the start of the composition.
    pub time: f64,
    /// Destination MIDI channel (0..16).
    pub channel: u8,
    pub msg: PerfMsg,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PerfMsg {
    NoteOn { key: u8, velocity: u8 },
    NoteOff { key: u8 },
    /// Bank + program select (articulation).
    Program { bank: u16, program: u8 },
    /// 14-bit pitch bend, centered at 0 (range -8192..=8191).
    PitchBend { value: i16 },
    ControlChange { controller: u8, value: u8 },
}

impl PerfMsg {
    /// Tie-break order for events sharing a timestamp: releases and setup before
    /// new note-ons, so a retrigger on a mono channel offs the old note first.
    pub fn rank(&self) -> u8 {
        match self {
            PerfMsg::NoteOff { .. } => 0,
            PerfMsg::Program { .. } => 1,
            PerfMsg::ControlChange { .. } => 2,
            PerfMsg::PitchBend { .. } => 3,
            PerfMsg::NoteOn { .. } => 4,
        }
    }
}

/// The RPN range the engine programs; compile scales bends to it.
pub const BEND_RANGE_SEMITONES: i32 = 24;

/// The output of [`compile`](crate::compile::compile).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Performance {
    /// Sorted by `(time, msg.rank())`.
    pub events: Vec<PerfEvent>,
    /// Seconds at which the last note-off occurs (content end).
    pub end: f64,
}
