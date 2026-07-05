//! Commands and infinite undo/redo.
//!
//! Every edit is a [`Command`]: `apply` mutates the [`Composition`] and returns
//! the command that undoes it. The [`History`] threads these inverses into undo
//! and redo stacks. Because applying a command always yields its inverse,
//! undo/redo is just "apply the top of the other stack."
//!
//! IndexMap-backed collections preserve order, and removals record the exact
//! index so undo restores position, not just membership.

use crate::backend::Backend;
use crate::clip::Clip;
use crate::composition::Composition;
use crate::ids::{BackendId, ClipId, InstrumentId, NoteId, PartId, PlacementId, TrackId, VoiceId};
use crate::instrument::Instrument;
use crate::note::{Element, Note};
use crate::staff::Voice;
use crate::track::Track;

/// A reversible edit on a [`Composition`].
pub trait Command: std::fmt::Debug {
    /// Apply to `comp`, returning the command that reverses this one.
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command>;
    /// Human-readable description of the *forward* action (for menus / palette).
    fn label(&self) -> String;
}

/// Several commands applied/undone as one unit (chords, paste, drag-move).
#[derive(Debug)]
pub struct Composite {
    pub label: String,
    pub cmds: Vec<Box<dyn Command>>,
}

impl Command for Composite {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let mut inverses: Vec<Box<dyn Command>> = self.cmds.iter().map(|c| c.apply(comp)).collect();
        inverses.reverse(); // undo applies in reverse order
        Box::new(Composite { label: self.label.clone(), cmds: inverses })
    }
    fn label(&self) -> String {
        self.label.clone()
    }
}

struct Entry {
    /// Label of the original forward action (stable across undo/redo).
    label: String,
    /// The command that, when applied, moves to the other side of this entry.
    inverse: Box<dyn Command>,
}

struct Txn {
    label: String,
    inverses: Vec<Box<dyn Command>>,
}

/// Undo/redo history. Drive all edits through [`History::execute`]. A transaction
/// (`begin`/`commit`) groups several executed commands into one undo entry while
/// applying each immediately (so edits are visible as they happen).
#[derive(Default)]
pub struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    txn: Option<Txn>,
}

impl History {
    /// Apply `cmd`. If a transaction is open the inverse is collected into it;
    /// otherwise it becomes its own undo entry (and clears the redo stack).
    pub fn execute(&mut self, comp: &mut Composition, cmd: Box<dyn Command>) {
        let label = cmd.label();
        let inverse = cmd.apply(comp);
        match &mut self.txn {
            Some(t) => t.inverses.push(inverse),
            None => {
                self.undo.push(Entry { label, inverse });
                self.redo.clear();
            }
        }
    }

    /// Open a transaction; subsequent `execute`s are grouped under `label`.
    pub fn begin(&mut self, label: &str) {
        self.redo.clear();
        self.txn = Some(Txn { label: label.to_string(), inverses: Vec::new() });
    }

    /// Close the open transaction, pushing one undo entry (no-op if empty).
    pub fn commit(&mut self) {
        if let Some(t) = self.txn.take() {
            if !t.inverses.is_empty() {
                let mut inv = t.inverses;
                inv.reverse();
                let composite = Composite { label: t.label.clone(), cmds: inv };
                self.undo.push(Entry { label: t.label, inverse: Box::new(composite) });
            }
        }
    }

    pub fn in_transaction(&self) -> bool {
        self.txn.is_some()
    }

    /// Undo the most recent action. Returns `false` if nothing to undo.
    pub fn undo(&mut self, comp: &mut Composition) -> bool {
        match self.undo.pop() {
            Some(e) => {
                let inverse = e.inverse.apply(comp);
                self.redo.push(Entry { label: e.label, inverse });
                true
            }
            None => false,
        }
    }

    /// Redo the most recently undone action. Returns `false` if nothing to redo.
    pub fn redo(&mut self, comp: &mut Composition) -> bool {
        match self.redo.pop() {
            Some(e) => {
                let inverse = e.inverse.apply(comp);
                self.undo.push(Entry { label: e.label, inverse });
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|e| e.label.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|e| e.label.as_str())
    }
}

/// Generates a symmetric Add/Remove command pair over an `IndexMap` field of the
/// `Composition`. Removal records the index so undo restores order.
macro_rules! map_commands {
    ($add:ident, $remove:ident, $field:ident, $id:ty, $val:ty, $what:literal) => {
        #[derive(Debug)]
        pub struct $add {
            pub id: $id,
            pub at: usize,
            pub value: $val,
        }
        impl Command for $add {
            fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
                comp.$field.shift_insert(self.at, self.id, self.value.clone());
                Box::new($remove { id: self.id })
            }
            fn label(&self) -> String {
                concat!("Add ", $what).to_string()
            }
        }

        #[derive(Debug)]
        pub struct $remove {
            pub id: $id,
        }
        impl Command for $remove {
            fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
                let at = comp
                    .$field
                    .get_index_of(&self.id)
                    .expect(concat!($what, " must exist"));
                let value = comp
                    .$field
                    .shift_remove(&self.id)
                    .expect(concat!($what, " must exist"));
                Box::new($add { id: self.id, at, value })
            }
            fn label(&self) -> String {
                concat!("Remove ", $what).to_string()
            }
        }
    };
}

map_commands!(AddTrack, RemoveTrack, tracks, TrackId, Track, "track");
map_commands!(AddClip, RemoveClip, clips, ClipId, Clip, "clip");
map_commands!(AddInstrument, RemoveInstrument, instruments, InstrumentId, Instrument, "instrument");

/// Generates a whole-value replace command over an `IndexMap` field of the
/// `Composition`; the inverse carries the previous value.
macro_rules! set_command {
    ($name:ident, $field:ident, $id:ty, $val:ty, $label:literal) => {
        #[derive(Debug)]
        pub struct $name {
            pub id: $id,
            pub value: $val,
        }
        impl Command for $name {
            fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
                let v = comp.$field.get_mut(&self.id).expect(concat!($label, ": target must exist"));
                let old = std::mem::replace(v, self.value.clone());
                Box::new($name { id: self.id, value: old })
            }
            fn label(&self) -> String {
                $label.to_string()
            }
        }
    };
}

set_command!(SetTrack, tracks, TrackId, Track, "Edit track");
set_command!(SetInstrument, instruments, InstrumentId, Instrument, "Edit instrument");
set_command!(SetBackend, backends, BackendId, Backend, "Set SoundFont");

// Placements live under `arrangement`, so they're written out by hand.
#[derive(Debug)]
pub struct AddPlacement {
    pub id: PlacementId,
    pub at: usize,
    pub value: crate::arrangement::Placement,
}
impl Command for AddPlacement {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        comp.arrangement.placements.shift_insert(self.at, self.id, self.value.clone());
        Box::new(RemovePlacement { id: self.id })
    }
    fn label(&self) -> String {
        "Add placement".to_string()
    }
}
#[derive(Debug)]
pub struct RemovePlacement {
    pub id: PlacementId,
}
impl Command for RemovePlacement {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let at = comp.arrangement.placements.get_index_of(&self.id).expect("placement must exist");
        let value = comp.arrangement.placements.shift_remove(&self.id).expect("placement must exist");
        Box::new(AddPlacement { id: self.id, at, value })
    }
    fn label(&self) -> String {
        "Remove placement".to_string()
    }
}

/// Add a part (one staff) to a clip, optionally with a default track binding.
#[derive(Debug)]
pub struct AddPart {
    pub clip: ClipId,
    pub id: PartId,
    pub at: usize,
    pub value: crate::clip::Part,
    pub track: Option<TrackId>,
}
impl Command for AddPart {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let c = comp.clips.get_mut(&self.clip).expect("clip must exist");
        c.parts.shift_insert(self.at, self.id, self.value.clone());
        if let Some(t) = self.track {
            c.default_binding.push(crate::clip::DefaultBind { part: self.id, track: t });
        }
        Box::new(RemovePart { clip: self.clip, id: self.id })
    }
    fn label(&self) -> String {
        "Add part".to_string()
    }
}

/// Remove a part from a clip; the inverse restores its position and default
/// binding. Placement bindings that reference the part are not touched —
/// group with [`RemovePartBinding`]s in a transaction.
#[derive(Debug)]
pub struct RemovePart {
    pub clip: ClipId,
    pub id: PartId,
}
impl Command for RemovePart {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let c = comp.clips.get_mut(&self.clip).expect("clip must exist");
        let at = c.parts.get_index_of(&self.id).expect("part must exist");
        let value = c.parts.shift_remove(&self.id).expect("part must exist");
        let track = c
            .default_binding
            .iter()
            .position(|b| b.part == self.id)
            .map(|i| c.default_binding.remove(i).track);
        Box::new(AddPart { clip: self.clip, id: self.id, at, value, track })
    }
    fn label(&self) -> String {
        "Remove part".to_string()
    }
}

/// Insert a part binding into a placement at an exact index.
#[derive(Debug)]
pub struct AddPartBinding {
    pub placement: PlacementId,
    pub at: usize,
    pub value: crate::arrangement::PartBinding,
}
impl Command for AddPartBinding {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let pl = comp.arrangement.placements.get_mut(&self.placement).expect("placement must exist");
        pl.bindings.insert(self.at, self.value);
        Box::new(RemovePartBinding { placement: self.placement, part: self.value.part })
    }
    fn label(&self) -> String {
        "Bind placement part".to_string()
    }
}

/// Remove one part's binding from a placement (the part goes silent there).
#[derive(Debug)]
pub struct RemovePartBinding {
    pub placement: PlacementId,
    pub part: PartId,
}
impl Command for RemovePartBinding {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let pl = comp.arrangement.placements.get_mut(&self.placement).expect("placement must exist");
        let at = pl.bindings.iter().position(|b| b.part == self.part).expect("binding must exist");
        let value = pl.bindings.remove(at);
        Box::new(AddPartBinding { placement: self.placement, at, value })
    }
    fn label(&self) -> String {
        "Unbind placement part".to_string()
    }
}

/// Set a clip's explicit length (auto-grow on entry, manual resize).
#[derive(Debug)]
pub struct SetClipLength {
    pub id: ClipId,
    pub length: crate::timing::MusicalDuration,
}
impl Command for SetClipLength {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let c = comp.clips.get_mut(&self.id).expect("clip must exist");
        let old = std::mem::replace(&mut c.length, self.length);
        Box::new(SetClipLength { id: self.id, length: old })
    }
    fn label(&self) -> String {
        "Resize clip".to_string()
    }
}

/// Set (or clear, with `track: None`) the default track binding of one part of
/// a clip — what note entry, audition, and the fragment transport play through.
#[derive(Debug)]
pub struct SetDefaultBind {
    pub clip: ClipId,
    pub part: PartId,
    pub track: Option<TrackId>,
}
impl Command for SetDefaultBind {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let c = comp.clips.get_mut(&self.clip).expect("clip must exist");
        let idx = c.default_binding.iter().position(|b| b.part == self.part);
        let old = idx.map(|i| c.default_binding[i].track);
        match (idx, self.track) {
            (Some(i), Some(t)) => c.default_binding[i].track = t,
            (Some(i), None) => {
                c.default_binding.remove(i);
            }
            (None, Some(t)) => c.default_binding.push(crate::clip::DefaultBind { part: self.part, track: t }),
            (None, None) => {}
        }
        Box::new(SetDefaultBind { clip: self.clip, part: self.part, track: old })
    }
    fn label(&self) -> String {
        "Bind part".to_string()
    }
}

/// Rename a clip.
#[derive(Debug)]
pub struct RenameClip {
    pub id: ClipId,
    pub name: String,
}
impl Command for RenameClip {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let c = comp.clips.get_mut(&self.id).expect("clip must exist");
        let old = std::mem::replace(&mut c.name, self.name.clone());
        Box::new(RenameClip { id: self.id, name: old })
    }
    fn label(&self) -> String {
        "Rename clip".to_string()
    }
}

/// Move a placement to a new start time.
#[derive(Debug)]
pub struct SetPlacementStart {
    pub id: PlacementId,
    pub start: crate::timing::MusicalTime,
}
impl Command for SetPlacementStart {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let pl = comp.arrangement.placements.get_mut(&self.id).expect("placement must exist");
        let old = pl.start;
        pl.start = self.start;
        Box::new(SetPlacementStart { id: self.id, start: old })
    }
    fn label(&self) -> String {
        "Move placement".to_string()
    }
}

/// Remap one part's binding to a different track (per-placement track remap).
#[derive(Debug)]
pub struct SetBindingTrack {
    pub placement: PlacementId,
    pub part: PartId,
    pub track: TrackId,
}
impl Command for SetBindingTrack {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let b = comp
            .arrangement
            .placements
            .get_mut(&self.placement)
            .expect("placement must exist")
            .bindings
            .iter_mut()
            .find(|b| b.part == self.part)
            .expect("binding must exist");
        let old = b.track;
        b.track = self.track;
        Box::new(SetBindingTrack { placement: self.placement, part: self.part, track: old })
    }
    fn label(&self) -> String {
        "Remap part".to_string()
    }
}

/// Set the per-placement chromatic transpose of one part's binding.
#[derive(Debug)]
pub struct SetBindingTranspose {
    pub placement: PlacementId,
    pub part: PartId,
    pub transpose: i8,
}
impl Command for SetBindingTranspose {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let b = comp
            .arrangement
            .placements
            .get_mut(&self.placement)
            .expect("placement must exist")
            .bindings
            .iter_mut()
            .find(|b| b.part == self.part)
            .expect("binding must exist");
        let old = b.transpose;
        b.transpose = self.transpose;
        Box::new(SetBindingTranspose { placement: self.placement, part: self.part, transpose: old })
    }
    fn label(&self) -> String {
        "Transpose placement".to_string()
    }
}

fn voice_elements(
    comp: &mut Composition,
    clip: ClipId,
    part: PartId,
    voice: VoiceId,
) -> &mut Vec<Element> {
    &mut comp
        .clips
        .get_mut(&clip)
        .expect("clip must exist")
        .parts
        .get_mut(&part)
        .expect("part must exist")
        .staff
        .voices
        .get_mut(&voice)
        .expect("voice must exist")
        .elements
}

/// The index at which a note of `onset` keeps a voice's elements onset-sorted
/// (stable: after any existing element with the same onset).
pub fn sorted_index(elements: &[Element], onset: crate::timing::MusicalTime) -> usize {
    elements.iter().take_while(|e| e.onset() <= onset).count()
}

#[derive(Debug)]
pub struct InsertNote {
    pub clip: ClipId,
    pub part: PartId,
    pub voice: VoiceId,
    pub at: usize,
    pub note: Note,
}
impl Command for InsertNote {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let id = self.note.id;
        voice_elements(comp, self.clip, self.part, self.voice)
            .insert(self.at, Element::Note(self.note.clone()));
        Box::new(RemoveNote { clip: self.clip, part: self.part, voice: self.voice, note: id })
    }
    fn label(&self) -> String {
        "Insert note".to_string()
    }
}

#[derive(Debug)]
pub struct RemoveNote {
    pub clip: ClipId,
    pub part: PartId,
    pub voice: VoiceId,
    pub note: crate::ids::NoteId,
}
impl Command for RemoveNote {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let els = voice_elements(comp, self.clip, self.part, self.voice);
        let at = els
            .iter()
            .position(|e| matches!(e, Element::Note(n) if n.id == self.note))
            .expect("note must exist");
        let note = match els.remove(at) {
            Element::Note(n) => n,
            Element::Rest(_) => unreachable!("matched a Note"),
        };
        Box::new(InsertNote { clip: self.clip, part: self.part, voice: self.voice, at, note })
    }
    fn label(&self) -> String {
        "Remove note".to_string()
    }
}

/// Replace a note (same id) with new contents — the basis for transpose, change
/// duration, accidental toggle, tie, etc.
#[derive(Debug)]
pub struct SetNote {
    pub clip: ClipId,
    pub part: PartId,
    pub voice: VoiceId,
    pub note: NoteId,
    pub value: Note,
}
impl Command for SetNote {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let els = voice_elements(comp, self.clip, self.part, self.voice);
        let pos = els
            .iter()
            .position(|e| matches!(e, Element::Note(n) if n.id == self.note))
            .expect("note must exist");
        let old = match &els[pos] {
            Element::Note(n) => n.clone(),
            Element::Rest(_) => unreachable!("matched a Note"),
        };
        els[pos] = Element::Note(self.value.clone());
        Box::new(SetNote { clip: self.clip, part: self.part, voice: self.voice, note: self.note, value: old })
    }
    fn label(&self) -> String {
        "Edit note".to_string()
    }
}

fn part_staff(comp: &mut Composition, clip: ClipId, part: PartId) -> &mut crate::staff::Staff {
    &mut comp
        .clips
        .get_mut(&clip)
        .expect("clip must exist")
        .parts
        .get_mut(&part)
        .expect("part must exist")
        .staff
}

/// Set a staff's initial clef.
#[derive(Debug)]
pub struct SetClef {
    pub clip: ClipId,
    pub part: PartId,
    pub value: crate::staff::Clef,
}
impl Command for SetClef {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let staff = part_staff(comp, self.clip, self.part);
        let old = std::mem::replace(&mut staff.clef, self.value);
        Box::new(SetClef { clip: self.clip, part: self.part, value: old })
    }
    fn label(&self) -> String {
        "Set clef".to_string()
    }
}

/// Set a staff's initial key signature.
#[derive(Debug)]
pub struct SetKey {
    pub clip: ClipId,
    pub part: PartId,
    pub value: crate::staff::KeySignature,
}
impl Command for SetKey {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let staff = part_staff(comp, self.clip, self.part);
        let old = std::mem::replace(&mut staff.default_key, self.value);
        Box::new(SetKey { clip: self.clip, part: self.part, value: old })
    }
    fn label(&self) -> String {
        "Set key".to_string()
    }
}

/// Replace a clip's whole meter map (one undo step). The app builds the new
/// map sorted by pos, deduped, always keeping a point at ZERO — preserving
/// `meter_at`'s sorted-points assumption, which nothing else enforces.
#[derive(Debug)]
pub struct SetMeterMap {
    pub clip: ClipId,
    pub value: crate::clip::MeterMap,
}
impl Command for SetMeterMap {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let c = comp.clips.get_mut(&self.clip).expect("clip must exist");
        let old = std::mem::replace(&mut c.meter_map, self.value.clone());
        Box::new(SetMeterMap { clip: self.clip, value: old })
    }
    fn label(&self) -> String {
        "Set meter".to_string()
    }
}

/// Replace a staff event with new contents — the basis for text event edits.
#[derive(Debug)]
pub struct SetStaffEvent {
    pub clip: ClipId,
    pub part: PartId,
    pub at: usize,
    pub value: crate::staff::StaffEvent,
}
impl Command for SetStaffEvent {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let staff = part_staff(comp, self.clip, self.part);
        let old = std::mem::replace(&mut staff.events[self.at], self.value.clone());
        Box::new(SetStaffEvent { clip: self.clip, part: self.part, at: self.at, value: old })
    }
    fn label(&self) -> String {
        "Edit staff event".to_string()
    }
}

/// Insert a staff event (clef/key change, technique text, raw MIDI) at an exact
/// index; the caller keeps `staff.events` onset-sorted by computing `at` the
/// way [`sorted_index`] does for notes.
#[derive(Debug)]
pub struct AddStaffEvent {
    pub clip: ClipId,
    pub part: PartId,
    pub at: usize,
    pub value: crate::staff::StaffEvent,
}
impl Command for AddStaffEvent {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let staff = part_staff(comp, self.clip, self.part);
        staff.events.insert(self.at, self.value.clone());
        Box::new(RemoveStaffEvent { clip: self.clip, part: self.part, at: self.at })
    }
    fn label(&self) -> String {
        "Add staff event".to_string()
    }
}

/// Remove the staff event at an index; the inverse restores the exact position.
#[derive(Debug)]
pub struct RemoveStaffEvent {
    pub clip: ClipId,
    pub part: PartId,
    pub at: usize,
}
impl Command for RemoveStaffEvent {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let staff = part_staff(comp, self.clip, self.part);
        let value = staff.events.remove(self.at);
        Box::new(AddStaffEvent { clip: self.clip, part: self.part, at: self.at, value })
    }
    fn label(&self) -> String {
        "Remove staff event".to_string()
    }
}

/// Add a voice to a staff.
#[derive(Debug)]
pub struct AddVoice {
    pub clip: ClipId,
    pub part: PartId,
    pub id: VoiceId,
    pub value: Voice,
}
impl Command for AddVoice {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let staff = part_staff(comp, self.clip, self.part);
        staff.voices.insert(self.id, self.value.clone());
        Box::new(RemoveVoice { clip: self.clip, part: self.part, id: self.id })
    }
    fn label(&self) -> String {
        "Add voice".to_string()
    }
}

/// Remove a voice from a staff.
#[derive(Debug)]
pub struct RemoveVoice {
    pub clip: ClipId,
    pub part: PartId,
    pub id: VoiceId,
}
impl Command for RemoveVoice {
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command> {
        let staff = part_staff(comp, self.clip, self.part);
        let value = staff.voices.shift_remove(&self.id).expect("voice must exist");
        Box::new(AddVoice { clip: self.clip, part: self.part, id: self.id, value })
    }
    fn label(&self) -> String {
        "Remove voice".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::{Clip, MeterMap, Part, PartKind};
    use crate::ids::*;
    use crate::pitch::{Pitch, Step};
    use crate::staff::{Staff, Voice};
    use crate::timing::{MusicalDuration, MusicalTime};
    use crate::track::{ChannelSpec, Track, TrackBacking};
    use indexmap::IndexMap;

    fn dummy_track() -> Track {
        Track {
            name: "t".into(),
            instrument: InstrumentId(0),
            backing: TrackBacking::Single(ChannelSpec { backend: BackendId(0), midi_channel: 0 }),
            state: Default::default(),
            color: None,
        }
    }

    #[test]
    fn add_track_undo_redo_restores_state() {
        let mut c = Composition::new();
        let id: TrackId = c.ids.fresh();
        let before = c.clone();
        let mut h = History::default();

        h.execute(&mut c, Box::new(AddTrack { id, at: 0, value: dummy_track() }));
        assert!(c.tracks.contains_key(&id));
        assert_eq!(h.undo_label(), Some("Add track"));

        assert!(h.undo(&mut c));
        assert_eq!(c, before);
        assert_eq!(h.redo_label(), Some("Add track"));

        assert!(h.redo(&mut c));
        assert!(c.tracks.contains_key(&id));
    }

    #[test]
    fn remove_preserves_order_on_undo() {
        let mut c = Composition::new();
        let a: TrackId = c.ids.fresh();
        let b: TrackId = c.ids.fresh();
        let d: TrackId = c.ids.fresh();
        c.tracks.insert(a, dummy_track());
        c.tracks.insert(b, dummy_track());
        c.tracks.insert(d, dummy_track());
        let before = c.clone();
        let mut h = History::default();

        // remove the middle track, then undo -> order a,b,d restored exactly
        h.execute(&mut c, Box::new(RemoveTrack { id: b }));
        assert_eq!(c.tracks.keys().copied().collect::<Vec<_>>(), vec![a, d]);
        h.undo(&mut c);
        assert_eq!(c, before);
        assert_eq!(c.tracks.keys().copied().collect::<Vec<_>>(), vec![a, b, d]);
    }

    fn comp_with_voice() -> (Composition, ClipId, PartId, VoiceId) {
        let mut c = Composition::new();
        let clip: ClipId = c.ids.fresh();
        let part: PartId = c.ids.fresh();
        let voice: VoiceId = c.ids.fresh();
        let mut voices = IndexMap::new();
        voices.insert(voice, Voice::new(0));
        let staff = Staff { voices, ..Default::default() };
        let mut parts = IndexMap::new();
        parts.insert(part, Part { name: "p".into(), kind: PartKind::Pitched, voice_count: 1, staff });
        c.clips.insert(
            clip,
            Clip {
                name: "c".into(),
                meter_map: MeterMap::default(),
                length: MusicalDuration::quarters(4),
                parts,
                default_binding: vec![],
            },
        );
        (c, clip, part, voice)
    }

    #[test]
    fn insert_note_keeps_sorted_and_round_trips() {
        let (mut c, clip, part, voice) = comp_with_voice();
        let n0 = Note::single(c.ids.fresh(), MusicalTime::quarters(0), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
        let n2 = Note::single(c.ids.fresh(), MusicalTime::quarters(2), MusicalDuration::quarters(1), Pitch::new(Step::E, 0, 4));
        let n1 = Note::single(c.ids.fresh(), MusicalTime::quarters(1), MusicalDuration::quarters(1), Pitch::new(Step::D, 0, 4));
        let mut h = History::default();

        for n in [n0.clone(), n2.clone(), n1.clone()] {
            let els = voice_elements(&mut c, clip, part, voice);
            let at = sorted_index(els, n.onset);
            h.execute(&mut c, Box::new(InsertNote { clip, part, voice, at, note: n }));
        }
        let onsets: Vec<_> = voice_elements(&mut c, clip, part, voice)
            .iter()
            .map(|e| e.onset())
            .collect();
        assert_eq!(onsets, vec![MusicalTime::quarters(0), MusicalTime::quarters(1), MusicalTime::quarters(2)]);

        // undo all three -> empty voice again
        while h.undo(&mut c) {}
        assert!(voice_elements(&mut c, clip, part, voice).is_empty());
        // redo all three -> sorted order again
        while h.redo(&mut c) {}
        let onsets: Vec<_> = voice_elements(&mut c, clip, part, voice)
            .iter()
            .map(|e| e.onset())
            .collect();
        assert_eq!(onsets, vec![MusicalTime::quarters(0), MusicalTime::quarters(1), MusicalTime::quarters(2)]);
    }

    #[test]
    fn transaction_groups_into_one_undo() {
        let (mut c, clip, part, voice) = comp_with_voice();
        let mut h = History::default();
        let onset = MusicalTime::quarters(0);
        let dur = MusicalDuration::quarters(1);

        h.begin("chord");
        for step in [Step::C, Step::E, Step::G] {
            let n = Note::single(c.ids.fresh(), onset, dur, Pitch::new(step, 0, 4));
            h.execute(&mut c, Box::new(InsertNote { clip, part, voice, at: 0, note: n }));
        }
        h.commit();
        assert_eq!(voice_elements(&mut c, clip, part, voice).len(), 3);

        // one undo removes the whole chord; one redo restores it
        assert!(h.undo(&mut c));
        assert!(voice_elements(&mut c, clip, part, voice).is_empty());
        assert!(h.redo(&mut c));
        assert_eq!(voice_elements(&mut c, clip, part, voice).len(), 3);
    }

    fn dummy_part(c: &mut Composition, name: &str) -> Part {
        let voice: VoiceId = c.ids.fresh();
        let mut voices = IndexMap::new();
        voices.insert(voice, Voice::new(0));
        Part {
            name: name.into(),
            kind: PartKind::Pitched,
            voice_count: 1,
            staff: Staff { voices, ..Default::default() },
        }
    }

    #[test]
    fn add_part_round_trips_with_default_binding() {
        let (mut c, clip, _part, _voice) = comp_with_voice();
        let track: TrackId = c.ids.fresh();
        c.tracks.insert(track, dummy_track());
        let p2: PartId = c.ids.fresh();
        let value = dummy_part(&mut c, "p2");
        let before = c.clone();
        let mut h = History::default();

        h.execute(&mut c, Box::new(AddPart { clip, id: p2, at: 1, value, track: Some(track) }));
        assert!(c.clips[&clip].parts.contains_key(&p2));
        let bind = c.clips[&clip].default_binding.iter().find(|b| b.part == p2);
        assert_eq!(bind.map(|b| b.track), Some(track));

        assert!(h.undo(&mut c));
        assert_eq!(c, before);
        assert!(h.redo(&mut c));
        assert!(c.clips[&clip].parts.contains_key(&p2));
    }

    #[test]
    fn remove_part_restores_order_and_binding_on_undo() {
        let (mut c, clip, _part, _voice) = comp_with_voice();
        let track: TrackId = c.ids.fresh();
        c.tracks.insert(track, dummy_track());
        // three parts, the middle one bound to a track
        let pa: PartId = c.ids.fresh();
        let pb: PartId = c.ids.fresh();
        let (va, vb) = (dummy_part(&mut c, "a"), dummy_part(&mut c, "b"));
        {
            let cl = c.clips.get_mut(&clip).unwrap();
            cl.parts.insert(pa, va);
            cl.parts.insert(pb, vb);
            cl.default_binding.push(crate::clip::DefaultBind { part: pa, track });
        }
        let before = c.clone();
        let order_before: Vec<_> = c.clips[&clip].parts.keys().copied().collect();
        let mut h = History::default();

        h.execute(&mut c, Box::new(RemovePart { clip, id: pa }));
        assert!(!c.clips[&clip].parts.contains_key(&pa));
        assert!(c.clips[&clip].default_binding.iter().all(|b| b.part != pa));

        h.undo(&mut c);
        assert_eq!(c, before);
        assert_eq!(c.clips[&clip].parts.keys().copied().collect::<Vec<_>>(), order_before);
    }

    #[test]
    fn part_binding_round_trips_in_placement() {
        let (mut c, clip, part, _voice) = comp_with_voice();
        let track: TrackId = c.ids.fresh();
        c.tracks.insert(track, dummy_track());
        let pl: PlacementId = c.ids.fresh();
        c.arrangement.placements.insert(
            pl,
            crate::arrangement::Placement {
                clip,
                start: MusicalTime::ZERO,
                bindings: vec![
                    crate::arrangement::PartBinding { part, track, transpose: 0 },
                    crate::arrangement::PartBinding { part: c.ids.fresh(), track, transpose: 0 },
                ],
            },
        );
        let before = c.clone();
        let mut h = History::default();

        // remove the first binding; undo restores it at index 0
        h.execute(&mut c, Box::new(RemovePartBinding { placement: pl, part }));
        assert_eq!(c.arrangement.placements[&pl].bindings.len(), 1);
        assert!(c.arrangement.placements[&pl].bindings.iter().all(|b| b.part != part));

        h.undo(&mut c);
        assert_eq!(c, before);
        assert_eq!(c.arrangement.placements[&pl].bindings[0].part, part);
    }

    #[test]
    fn set_clef_and_key_round_trip() {
        use crate::staff::{Clef, KeySignature};
        let (mut c, clip, part, _voice) = comp_with_voice();
        let before = c.clone();
        let mut h = History::default();

        h.execute(&mut c, Box::new(SetClef { clip, part, value: Clef::Bass }));
        h.execute(&mut c, Box::new(SetKey { clip, part, value: KeySignature { fifths: -3 } }));
        let staff = &c.clips[&clip].parts[&part].staff;
        assert_eq!(staff.clef, Clef::Bass);
        assert_eq!(staff.default_key.fifths, -3);

        assert!(h.undo(&mut c));
        assert!(h.undo(&mut c));
        assert_eq!(c, before);

        assert!(h.redo(&mut c));
        assert!(h.redo(&mut c));
        let staff = &c.clips[&clip].parts[&part].staff;
        assert_eq!(staff.clef, Clef::Bass);
        assert_eq!(staff.default_key.fifths, -3);
    }

    #[test]
    fn set_meter_map_round_trips() {
        use crate::clip::MeterPoint;
        let (mut c, clip, _part, _voice) = comp_with_voice();
        let before = c.clone();
        let mut h = History::default();

        let new_map = MeterMap {
            points: vec![
                MeterPoint { pos: MusicalTime::ZERO, numerator: 4, denominator: 4 },
                MeterPoint { pos: MusicalTime::quarters(4), numerator: 3, denominator: 4 },
            ],
        };
        h.execute(&mut c, Box::new(SetMeterMap { clip, value: new_map.clone() }));
        assert_eq!(c.clips[&clip].meter_map, new_map);

        assert!(h.undo(&mut c));
        assert_eq!(c, before);
        assert!(h.redo(&mut c));
        assert_eq!(c.clips[&clip].meter_map, new_map);
    }

    #[test]
    fn staff_event_add_remove_preserves_order_on_undo() {
        use crate::staff::{Clef, KeySignature, StaffEvent, StaffEventKind};
        let (mut c, clip, part, _voice) = comp_with_voice();
        let mut h = History::default();

        let ev = |q: i64, kind: StaffEventKind| StaffEvent { onset: MusicalTime::quarters(q), kind };
        // insert out of order, computing `at` to keep events onset-sorted
        for e in [
            ev(0, StaffEventKind::ClefChange(Clef::Bass)),
            ev(8, StaffEventKind::KeyChange(KeySignature { fifths: 2 })),
            ev(4, StaffEventKind::TechniqueText("pizz.".into())),
        ] {
            let events = &c.clips[&clip].parts[&part].staff.events;
            let at = events.iter().take_while(|x| x.onset <= e.onset).count();
            h.execute(&mut c, Box::new(AddStaffEvent { clip, part, at, value: e }));
        }
        let onsets: Vec<_> = c.clips[&clip].parts[&part].staff.events.iter().map(|e| e.onset).collect();
        assert_eq!(onsets, vec![MusicalTime::quarters(0), MusicalTime::quarters(4), MusicalTime::quarters(8)]);
        let before = c.clone();

        // remove the middle event; undo restores the exact position
        h.execute(&mut c, Box::new(RemoveStaffEvent { clip, part, at: 1 }));
        assert_eq!(c.clips[&clip].parts[&part].staff.events.len(), 2);
        assert!(h.undo(&mut c));
        assert_eq!(c, before);

        // undo everything -> empty; redo everything (3 adds + the removal) -> [0, 8]
        while h.undo(&mut c) {}
        assert!(c.clips[&clip].parts[&part].staff.events.is_empty());
        while h.redo(&mut c) {}
        let onsets: Vec<_> = c.clips[&clip].parts[&part].staff.events.iter().map(|e| e.onset).collect();
        assert_eq!(onsets, vec![MusicalTime::quarters(0), MusicalTime::quarters(8)]);
    }

    #[test]
    fn set_note_edits_and_round_trips() {
        let (mut c, clip, part, voice) = comp_with_voice();
        let id: NoteId = c.ids.fresh();
        let n = Note::single(id, MusicalTime::quarters(0), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
        let mut h = History::default();
        h.execute(&mut c, Box::new(InsertNote { clip, part, voice, at: 0, note: n }));

        let mut edited = match &voice_elements(&mut c, clip, part, voice)[0] {
            Element::Note(n) => n.clone(),
            _ => panic!(),
        };
        edited.pitches[0] = Pitch::new(Step::D, 0, 4);
        h.execute(&mut c, Box::new(SetNote { clip, part, voice, note: id, value: edited }));
        match &voice_elements(&mut c, clip, part, voice)[0] {
            Element::Note(n) => assert_eq!(n.pitches[0].step, Step::D),
            _ => panic!(),
        }

        h.undo(&mut c);
        match &voice_elements(&mut c, clip, part, voice)[0] {
            Element::Note(n) => assert_eq!(n.pitches[0].step, Step::C),
            _ => panic!(),
        }
    }

    #[test]
    fn add_voice_round_trips() {
        let (mut c, clip, part, voice) = comp_with_voice();
        let mut h = History::default();
        let new_voice_id = c.ids.fresh();
        let before = c.clone();
        let new_voice = Voice::new(1);
        h.execute(&mut c, Box::new(AddVoice { clip, part, id: new_voice_id, value: new_voice }));

        let staff = &c.clips[&clip].parts[&part].staff;
        assert_eq!(staff.voices.len(), 2);
        assert_eq!(staff.voices.keys().copied().collect::<Vec<_>>(), vec![voice, new_voice_id]);
        assert_eq!(staff.voices[&new_voice_id].index, 1);

        assert!(h.undo(&mut c));
        assert_eq!(c, before);
        assert_eq!(c.clips[&clip].parts[&part].staff.voices.keys().copied().collect::<Vec<_>>(), vec![voice]);

        assert!(h.redo(&mut c));
        let staff = &c.clips[&clip].parts[&part].staff;
        assert_eq!(staff.voices.len(), 2);
        assert_eq!(staff.voices.keys().copied().collect::<Vec<_>>(), vec![voice, new_voice_id]);
        assert_eq!(staff.voices[&new_voice_id].index, 1);
    }

    #[test]
    fn remove_voice_with_notes_round_trips() {
        let (mut c, clip, part, voice) = comp_with_voice();
        let mut h = History::default();

        // Add some elements to the existing voice
        let note_id = c.ids.fresh();
        let n = Note::single(note_id, MusicalTime::quarters(0), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
        h.execute(&mut c, Box::new(InsertNote { clip, part, voice, at: 0, note: n }));

        let before = c.clone();

        // Remove the voice directly (via the inverse RemoveVoice)
        h.execute(&mut c, Box::new(RemoveVoice { clip, part, id: voice }));
        assert!(c.clips[&clip].parts[&part].staff.voices.is_empty());

        // Undo restores the voice and its elements intact
        assert!(h.undo(&mut c));
        assert_eq!(c, before);
        let staff = &c.clips[&clip].parts[&part].staff;
        assert!(staff.voices.contains_key(&voice));
        assert_eq!(staff.voices[&voice].elements.len(), 1);
        match &staff.voices[&voice].elements[0] {
            Element::Note(note) => assert_eq!(note.id, note_id),
            _ => panic!("Expected a note"),
        }
    }
}
