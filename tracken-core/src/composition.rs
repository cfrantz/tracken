//! The root document — everything that gets saved to a `.tracken` JSON file.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::arrangement::Arrangement;
use crate::backend::Backend;
use crate::clip::Clip;
use crate::ids::{BackendId, ClipId, IdGen, InstrumentId, TrackId};
use crate::instrument::Instrument;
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
        serde_json::from_str(s)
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
    use crate::staff::{Clef, KeySignature, Staff, Voice};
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
            Instrument { name: "Violin".into(), default_articulation: art, articulations: arts },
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
            Track { name: "Chip Lead".into(), instrument: inst, backing: TrackBacking::Vpg(vpg), state: Default::default() },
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
        let staff = Staff { clef: Clef::Treble, default_key: KeySignature::default(), voices, events: vec![] };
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
    fn default_round_trip() {
        let c = Composition::new();
        assert_eq!(c, Composition::from_json(&c.to_json().unwrap()).unwrap());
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
}
