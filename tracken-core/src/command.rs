//! Commands and infinite undo/redo.
//!
//! Every edit is a [`Command`]: `apply` mutates the [`Composition`] and returns
//! the command that undoes it. The [`History`] threads these inverses into undo
//! and redo stacks. Because applying a command always yields its inverse,
//! undo/redo is just "apply the top of the other stack."
//!
//! IndexMap-backed collections preserve order, and removals record the exact
//! index so undo restores position, not just membership.

use crate::clip::Clip;
use crate::composition::Composition;
use crate::ids::{ClipId, PartId, PlacementId, TrackId, VoiceId};
use crate::note::{Element, Note};
use crate::track::Track;

/// A reversible edit on a [`Composition`].
pub trait Command: std::fmt::Debug {
    /// Apply to `comp`, returning the command that reverses this one.
    fn apply(&self, comp: &mut Composition) -> Box<dyn Command>;
    /// Human-readable description of the *forward* action (for menus / palette).
    fn label(&self) -> String;
}

struct Entry {
    /// Label of the original forward action (stable across undo/redo).
    label: String,
    /// The command that, when applied, moves to the other side of this entry.
    inverse: Box<dyn Command>,
}

/// Undo/redo history. Drive all edits through [`History::execute`].
#[derive(Default)]
pub struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

impl History {
    /// Apply `cmd` and record it for undo, clearing the redo stack.
    pub fn execute(&mut self, comp: &mut Composition, cmd: Box<dyn Command>) {
        let label = cmd.label();
        let inverse = cmd.apply(comp);
        self.undo.push(Entry { label, inverse });
        self.redo.clear();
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
}
