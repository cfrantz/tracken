//! Phase 2 demo: build a Composition in code, `compile()` it, and play it through
//! the engine — proving the whole non-GUI spine (model -> compile -> sequencer ->
//! rustysynth -> cpal) with no editor involved.
//!
//! Run: `cargo run -p tracken-engine --example play_demo`
//! (uses assets/GeneralUser_LV2.sf2).

use indexmap::IndexMap;
use tracken_core::*;
use tracken_engine::Engine;

fn build() -> Composition {
    let mut c = Composition::new();
    c.meta.title = "scale demo".into();

    // Instrument: acoustic grand (program 0), one default articulation.
    let art: ArticulationId = c.ids.fresh();
    let mut arts = IndexMap::new();
    arts.insert(
        art,
        Articulation {
            name: "normal".into(),
            trigger: ArticulationTrigger::Default,
            midi: MidiArticulation { bank: 0, program: 0 },
        },
    );
    let inst: InstrumentId = c.ids.fresh();
    c.instruments.insert(inst, Instrument { name: "Piano".into(), transpose: 0, default_articulation: art, articulations: arts });

    // One single-channel track on MIDI channel 0.
    let track: TrackId = c.ids.fresh();
    c.tracks.insert(
        track,
        Track {
            name: "Piano".into(),
            instrument: inst,
            backing: TrackBacking::Single(ChannelSpec { backend: BackendId(0), midi_channel: 0 }),
            state: Default::default(),
            color: None,
        },
    );

    // A C-major run: C D E F G, one quarter each.
    let part: PartId = c.ids.fresh();
    let voice_id: VoiceId = c.ids.fresh();
    let mut voice = Voice::new(0);
    for (i, step) in [Step::C, Step::D, Step::E, Step::F, Step::G].into_iter().enumerate() {
        let note: NoteId = c.ids.fresh();
        voice.elements.push(Element::Note(Note::single(
            note,
            MusicalTime::quarters(i as i64),
            MusicalDuration::quarters(1),
            Pitch::new(step, 0, 4),
        )));
    }
    let mut voices = IndexMap::new();
    voices.insert(voice_id, voice);
    let staff = Staff { voices, ..Default::default() };
    let mut parts = IndexMap::new();
    parts.insert(part, Part { name: "rh".into(), kind: PartKind::Pitched, voice_count: 1, staff });
    let clip: ClipId = c.ids.fresh();
    c.clips.insert(
        clip,
        Clip {
            name: "run".into(),
            meter_map: MeterMap::default(),
            length: MusicalDuration::quarters(5),
            parts,
            default_binding: vec![DefaultBind { part, track }],
        },
    );

    // Place it at the start.
    let pl: PlacementId = c.ids.fresh();
    c.arrangement.placements.insert(
        pl,
        Placement { clip, start: MusicalTime::quarters(0), bindings: vec![PartBinding { part, track, transpose: 0 }] },
    );

    c
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let comp = build();
    let perf = compile(&comp);
    println!("compiled {} events, end = {:.2}s", perf.events.len(), perf.end);

    let engine = Engine::new(perf, std::path::Path::new("assets/GeneralUser_LV2.sf2"))?;
    engine.play_from_start();
    println!("playing C major run...");
    while engine.is_playing() {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    println!("done at playhead {:.2}s", engine.playhead_seconds());
    Ok(())
}
