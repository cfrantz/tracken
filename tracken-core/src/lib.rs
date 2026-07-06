//! `tracken-core` — pure data model, commands, compilation, and notation layout.
//!
//! This crate is intentionally free of any GUI or audio dependencies so that the
//! model, command/undo system, compilation, VPG occupancy logic, and notation
//! layout engine can all be unit-tested headlessly. See `docs/DESIGN.md`.

pub mod arrangement;
pub mod backend;
pub mod clip;
pub mod command;
pub mod compile;
pub mod composition;
pub mod drums;
pub mod ids;
pub mod instrument;
pub mod layout;
pub mod note;
pub mod occupancy;
pub mod perf;
pub mod pitch;
pub mod smufl;
pub mod staff;
pub mod tempo;
pub mod timing;
pub mod track;

pub use arrangement::{Arrangement, PartBinding, Placement};
pub use backend::{Backend, BackendKind};
pub use clip::{Clip, DefaultBind, MeterMap, MeterPoint, Part, PartKind};
pub use command::{Command, Composite, History};
pub use compile::{compile, compile_clip, lower_note, seconds_at};
pub use composition::{Composition, ProjectMeta};
pub use perf::{PerfEvent, PerfMsg, Performance};
pub use ids::{
    ArticulationId, BackendId, ClipId, IdGen, InstrumentId, NoteId, PartId, PlacementId, TrackId,
    VoiceId, TextEventId,
};
pub use instrument::{Articulation, ArticulationTrigger, Instrument, MidiArticulation};
pub use layout::{
    layout_clip, layout_staff, BeamLine, FontMetrics, GlissLine, GlyphInstance, HitRect, Layout, LedgerLine,
    PlacedStaff, Spacing, StaffLayout, StemLine, TextLabel, TieArc,
};
pub use note::{Dynamic, Element, Marking, Note, Rest};
pub use smufl::Glyph;
pub use occupancy::{assign, Block, BlockKind, VoiceAssignment};
pub use pitch::{respell, spell_midi, Pitch, Step};
pub use staff::{Clef, KeySignature, LeaderTip, MidiMessage, Staff, StaffEvent, StaffEventKind, Voice, TextEvent};
pub use tempo::{TempoCurve, TempoMap, TempoPoint};
pub use timing::{MusicalDuration, MusicalTime, Ppq};
pub use track::{
    ChannelCaps, ChannelSpec, Color, Track, TrackBacking, TrackState, VirtualPolyphonyGroup,
    VpgMember,
};
