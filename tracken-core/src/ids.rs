//! Stable, typed identifiers.
//!
//! Plain `u64` newtypes (not generational keys), so a deleted entity can be
//! re-inserted under its original id on undo, and the model serializes to stable
//! JSON. Fresh ids come from the [`IdGen`] stored on the `Composition`.

use serde::{Deserialize, Serialize};

macro_rules! id_type {
    ($($(#[$m:meta])* $name:ident),* $(,)?) => {$(
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub struct $name(pub u64);

        impl From<u64> for $name {
            fn from(v: u64) -> Self { $name(v) }
        }
    )*};
}

id_type!(
    ClipId,
    PartId,
    VoiceId,
    NoteId,
    TrackId,
    InstrumentId,
    ArticulationId,
    PlacementId,
    BackendId,
    TextEventId,
);

/// Monotonic id source. Hands out fresh `u64`s; re-inserting an older id on undo
/// never collides because the counter only moves forward.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdGen {
    next: u64,
}

impl IdGen {
    pub fn fresh<T: From<u64>>(&mut self) -> T {
        let v = self.next;
        self.next += 1;
        T::from(v)
    }
}
