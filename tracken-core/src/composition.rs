//! The root document — everything that gets saved to a `.tracken` JSON file.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::arrangement::Arrangement;
use crate::backend::Backend;
use crate::clip::Clip;
use crate::ids::{BackendId, ClipId, IdGen, InstrumentId, TextEventId, TrackId};
use crate::instrument::Instrument;
use crate::note::Element;
use crate::staff::TextEvent;
use crate::tempo::TempoMap;
use crate::timing::Ppq;
use crate::track::Track;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Composition {
    pub meta: ProjectMeta,
    pub ppq: Ppq,
    pub tempo_map: TempoMap,
    pub backends: IndexMap<BackendId, Backend>,
    pub tracks: IndexMap<TrackId, Track>,
    pub instruments: IndexMap<InstrumentId, Instrument>,
    pub clips: IndexMap<ClipId, Clip>,
    pub arrangement: Arrangement,
    /// Source of fresh ids for every entity.
    pub ids: IdGen,
}

impl Default for Composition {
    fn default() -> Self {
        Composition {
            meta: ProjectMeta::default(),
            ppq: Ppq::default(),
            tempo_map: TempoMap::default(),
            backends: IndexMap::new(),
            tracks: IndexMap::new(),
            instruments: IndexMap::new(),
            clips: IndexMap::new(),
            arrangement: Arrangement::default(),
            ids: IdGen::default(),
        }
    }
}

impl Composition {
    pub fn new() -> Self {
        Self::default()
    }

    /// Serialize to pretty JSON (the save format).
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Parse from JSON.
    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
        let mut comp: Composition = serde_json::from_str(s)?;
        comp.migrate_cents_labels();
        Ok(comp)
    }

    /// Back-compat: give every non-zero-cents note a default annotation box if
    /// it lacks one. Old files stored the microtonal offset on the pitch and
    /// rendered a bare `¢` label in core layout; the box is now the display
    /// surface, so a loaded note with cents must own a `cents_label`.
    fn migrate_cents_labels(&mut self) {
        // Direct field borrows (`self.clips` / `self.ids`) are disjoint, so
        // minting fresh ids inside the walk is fine.
        for clip in self.clips.values_mut() {
            for part in clip.parts.values_mut() {
                for voice in part.staff.voices.values_mut() {
                    for el in &mut voice.elements {
                        if let Element::Note(n) = el {
                            let has_cents = n.pitches.iter().any(|p| p.cents.is_some_and(|c| c != 0));
                            if has_cents && n.cents_label.is_none() {
                                let id: TextEventId = self.ids.fresh();
                                n.cents_label = Some(TextEvent::default_cents_label(id));
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectMeta {
    pub title: String,
    pub author: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrangement::{PartBinding, Placement};
    use crate::backend::BackendKind;
    use crate::clip::{Clip, DefaultBind, MeterMap, Part, PartKind};
    use crate::ids::*;
    use crate::instrument::{Articulation, ArticulationTrigger, MidiArticulation};
    use crate::note::{Element, Note};
    use crate::pitch::{Pitch, Step};
    use crate::staff::{Clef, KeySignature, Staff, Voice, StaffEvent, StaffEventKind, TextEvent, MidiMessage};
    use crate::timing::{MusicalDuration, MusicalTime};
    use crate::track::{ChannelSpec, Color, Track, TrackBacking, VirtualPolyphonyGroup, VpgMember};

    /// A small but representative composition exercising the whole type graph:
    /// a backend, an instrument with an articulation, a 2-member VPG track, a
    /// clip (part -> staff -> voice -> note), and a placement.
    fn demo() -> Composition {
        let mut c = Composition::new();
        c.meta.title = "demo".into();

        let backend: BackendId = c.ids.fresh();
        c.backends.insert(
            backend,
            Backend { name: "GM".into(), kind: BackendKind::SoundFont { path: "assets/gm.sf2".into() } },
        );

        let art: ArticulationId = c.ids.fresh();
        let mut arts = IndexMap::new();
        arts.insert(
            art,
            Articulation {
                name: "arco".into(),
                trigger: ArticulationTrigger::Default,
                midi: MidiArticulation { bank: 0, program: 40 },
            },
        );
        let inst: InstrumentId = c.ids.fresh();
        c.instruments.insert(
            inst,
            Instrument { name: "Violin".into(), transpose: 0, default_articulation: art, articulations: arts },
        );

        let track: TrackId = c.ids.fresh();
        let vpg = VirtualPolyphonyGroup {
            members: vec![
                VpgMember {
                    channel: ChannelSpec { backend, midi_channel: 0 },
                    label: "Pulse 1".into(),
                    color: Color::rgb(0.35, 0.55, 1.0),
                    caps: Default::default(),
                },
                VpgMember {
                    channel: ChannelSpec { backend, midi_channel: 1 },
                    label: "Pulse 2".into(),
                    color: Color::rgb(1.0, 0.6, 0.2),
                    caps: Default::default(),
                },
            ],
        };
        c.tracks.insert(
            track,
            Track { name: "Chip Lead".into(), instrument: inst, backing: TrackBacking::Vpg(vpg), state: Default::default(), color: None },
        );

        let part: PartId = c.ids.fresh();
        let voice_id: VoiceId = c.ids.fresh();
        let note_id: NoteId = c.ids.fresh();
        let mut voices = IndexMap::new();
        voices.insert(
            voice_id,
            Voice {
                index: 0,
                elements: vec![Element::Note(Note::single(
                    note_id,
                    MusicalTime::ZERO,
                    MusicalDuration::frac(1, 2),
                    Pitch::new(Step::G, 0, 4),
                ))],
            },
        );
        let text_id = c.ids.fresh();
        let te = TextEvent {
            id: text_id,
            text: "Hello test".into(),
            box_dx: 1.5,
            box_dy: -5.0,
            font_size: 13.0,
            bg: Color::rgb(0.12, 0.12, 0.16),
            outline: Color::rgb(0.7, 0.7, 0.78),
            text_color: Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            outline_thickness: 1.0,
            leader: true,
            leader_points: vec![[0.0, 0.0]],
            leader_color: None,
            leader_thickness: None,
            leader_tip: crate::staff::LeaderTip::None,
        };
        let staff = Staff {
            clef: Clef::Treble,
            default_key: KeySignature::default(),
            voices,
            events: vec![StaffEvent {
                onset: MusicalTime::ZERO,
                kind: StaffEventKind::Text(te),
            }],
        };
        let mut parts = IndexMap::new();
        parts.insert(part, Part { name: "lead".into(), kind: PartKind::Pitched, voice_count: 1, staff });
        let clip: ClipId = c.ids.fresh();
        c.clips.insert(
            clip,
            Clip {
                name: "riff".into(),
                meter_map: MeterMap::default(),
                length: MusicalDuration::quarters(4),
                parts,
                default_binding: vec![DefaultBind { part, track }],
            },
        );

        let pl: PlacementId = c.ids.fresh();
        c.arrangement.placements.insert(
            pl,
            Placement {
                clip,
                start: MusicalTime::ZERO,
                bindings: vec![PartBinding { part, track, transpose: 0 }],
            },
        );

        c
    }

    #[test]
    fn json_round_trip() {
        let c = demo();
        let json = c.to_json().unwrap();
        let back = Composition::from_json(&json).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn percussion_part_round_trips() {
        let mut c = Composition::new();
        let part_id: PartId = c.ids.fresh();
        let clip_id: ClipId = c.ids.fresh();
        let mut parts = IndexMap::new();
        parts.insert(
            part_id,
            Part {
                name: "Drums".into(),
                kind: PartKind::Percussion,
                voice_count: 2,
                staff: Staff::default(),
            },
        );
        c.clips.insert(
            clip_id,
            Clip {
                name: "c".into(),
                meter_map: MeterMap::default(),
                length: MusicalDuration::quarters(4),
                parts,
                default_binding: vec![],
            },
        );
        let back = Composition::from_json(&c.to_json().unwrap()).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn default_round_trip() {
        let c = Composition::new();
        assert_eq!(c, Composition::from_json(&c.to_json().unwrap()).unwrap());
    }

    /// The first note in `demo`, mutated in place.
    fn first_note_mut(c: &mut Composition) -> &mut Note {
        let clip = *c.clips.keys().next().unwrap();
        let part = *c.clips.get(&clip).unwrap().parts.keys().next().unwrap();
        let clip = c.clips.get_mut(&clip).unwrap();
        let voice = clip.parts.get_mut(&part).unwrap().staff.voices.values_mut().next().unwrap();
        match &mut voice.elements[0] {
            Element::Note(n) => n,
            _ => panic!("expected a note"),
        }
    }

    #[test]
    fn cents_label_round_trips() {
        let mut c = demo();
        let id: TextEventId = c.ids.fresh();
        {
            let n = first_note_mut(&mut c);
            n.pitches[0].cents = Some(37);
            let mut label = TextEvent::default_cents_label(id);
            label.box_dx = 2.0;
            label.leader = true;
            n.cents_label = Some(label);
        }
        let back = Composition::from_json(&c.to_json().unwrap()).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn program_change_round_trips() {
        let mut c = demo();
        let clip_id = *c.clips.keys().next().unwrap();
        let part_id = *c.clips.get(&clip_id).unwrap().parts.keys().next().unwrap();
        let clip = c.clips.get_mut(&clip_id).unwrap();
        let part = clip.parts.get_mut(&part_id).unwrap();
        
        let text_id = c.ids.fresh();
        part.staff.events.push(StaffEvent {
            onset: MusicalTime::ZERO,
            kind: StaffEventKind::ProgramChange {
                target_voice: Some(0),
                bank: 1,
                program: 24,
                label: TextEvent::default_program_label(text_id),
            },
        });

        let back = Composition::from_json(&c.to_json().unwrap()).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn raw_midi_cc_round_trips() {
        let mut c = demo();
        let clip_id = *c.clips.keys().next().unwrap();
        let part_id = *c.clips.get(&clip_id).unwrap().parts.keys().next().unwrap();
        let clip = c.clips.get_mut(&clip_id).unwrap();
        let part = clip.parts.get_mut(&part_id).unwrap();
        
        let text_id = c.ids.fresh();
        part.staff.events.push(StaffEvent {
            onset: MusicalTime::ZERO,
            kind: StaffEventKind::RawMidi {
                target_voice: Some(0),
                msg: MidiMessage::ControlChange { controller: 93, value: 40 },
                label: TextEvent::default_cc_label(text_id),
            },
        });

        let back = Composition::from_json(&c.to_json().unwrap()).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn migration_fills_missing_cents_label() {
        // An old file: cents on the pitch, but no `cents_label` (skipped when
        // None). Round-tripping through `from_json` must synthesize one.
        let mut c = demo();
        first_note_mut(&mut c).pitches[0].cents = Some(37);
        let json = c.to_json().unwrap();
        assert!(!json.contains("cents_label"));

        let mut back = Composition::from_json(&json).unwrap();
        assert!(first_note_mut(&mut back).cents_label.is_some());
    }

    #[test]
    fn idgen_is_monotonic() {
        let mut g = IdGen::default();
        let a: ClipId = g.fresh();
        let b: ClipId = g.fresh();
        assert_ne!(a, b);
        assert_eq!(a, ClipId(0));
        assert_eq!(b, ClipId(1));
    }

    #[test]
    fn set_staff_event_undo_redo() {
        use crate::command::{Command, SetStaffEvent};
        let mut c = demo();
        let clip = *c.clips.keys().next().unwrap();
        let part = *c.clips.get(&clip).unwrap().parts.keys().next().unwrap();

        let initial_event = c.clips.get(&clip).unwrap().parts.get(&part).unwrap().staff.events[0].clone();

        // Mutate the event inside SetStaffEvent
        let mut new_event = initial_event.clone();
        if let StaffEventKind::Text(ref mut te) = new_event.kind {
            te.text = "Mutated text".to_string();
        } else {
            panic!("Expected a Text event");
        }

        let cmd = SetStaffEvent {
            clip,
            part,
            at: 0,
            value: new_event.clone(),
        };

        let inverse = cmd.apply(&mut c);
        // Verify the change was applied
        assert_eq!(
            c.clips.get(&clip).unwrap().parts.get(&part).unwrap().staff.events[0],
            new_event
        );

        // Apply inverse and verify it restores the original
        let _re_inverse = inverse.apply(&mut c);
        assert_eq!(
            c.clips.get(&clip).unwrap().parts.get(&part).unwrap().staff.events[0],
            initial_event
        );
    }
}
