//! Application state: a demo composition, its layout, and the transport, drawn
//! each frame. (Phase 3b is render-only; interaction/editing arrives in 3c.)

use std::path::Path;

use indexmap::IndexMap;
use tracken_core::layout::{layout_clip, Layout};
use tracken_core::*;
use tracken_engine::Engine;

use crate::notation::{draw_layout, VoicePalette};

pub struct App {
    comp: Composition,
    clip: ClipId,
    layout: Layout,
    metrics: FontMetrics,
    leland: imgui::FontId,
    space: f32,
    palette: VoicePalette,
    engine: Option<Engine>,
    status: String,
}

impl App {
    pub fn new(leland: imgui::FontId, space: f32, metrics: FontMetrics, soundfont: &Path) -> Self {
        let comp = build_demo();
        let clip = *comp.clips.keys().next().unwrap();
        let layout = layout_clip(&comp.clips[&clip], &metrics);

        let (engine, status) = match Engine::new(compile(&comp), soundfont) {
            Ok(e) => (Some(e), format!("audio ready ({})", soundfont.display())),
            Err(e) => (None, format!("audio unavailable: {e}")),
        };

        App {
            comp,
            clip,
            layout,
            metrics,
            leland,
            space,
            palette: VoicePalette::default_palette(),
            engine,
            status,
        }
    }

    pub fn frame(&mut self, ui: &imgui::Ui) {
        ui.window("Tracken")
            .position([20.0, 20.0], imgui::Condition::FirstUseEver)
            .size([1100.0, 600.0], imgui::Condition::FirstUseEver)
            .build(|| {
                let clip_name = self.comp.clips.get(&self.clip).map(|c| c.name.as_str()).unwrap_or("");
                ui.text(format!("Clip: {clip_name}"));
                ui.separator();

                if ui.button("Play") {
                    if let Some(e) = &self.engine {
                        e.play_from_start();
                    }
                }
                ui.same_line();
                if ui.button("Stop") {
                    if let Some(e) = &self.engine {
                        e.stop();
                    }
                }
                if let Some(e) = &self.engine {
                    ui.same_line();
                    ui.text(format!("{:.2}s {}", e.playhead_seconds(), if e.is_playing() { "▶" } else { "■" }));
                }
                ui.same_line();
                ui.text_disabled(&self.status);
                ui.separator();

                // Notation canvas.
                let cursor = ui.cursor_screen_pos();
                let origin = [cursor[0] + 12.0, cursor[1] + 24.0];
                draw_layout(ui, self.leland, self.space, &self.layout, origin, &self.palette, &self.metrics);
                ui.dummy([self.layout.width * self.space + 24.0, 160.0]);
            });
    }
}

fn mk_note(ids: &mut IdGen, onset: MusicalTime, dur: MusicalDuration, step: Step, alter: i8, oct: i8) -> Element {
    Element::Note(Note::single(ids.fresh(), onset, dur, Pitch::new(step, alter, oct)))
}

/// A small demo clip: two color-coded voices on a treble staff, exercising
/// accidentals, a ledger note, and assorted durations.
fn build_demo() -> Composition {
    let mut c = Composition::new();
    c.meta.title = "demo".into();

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
    c.instruments.insert(inst, Instrument { name: "Piano".into(), default_articulation: art, articulations: arts });

    let track: TrackId = c.ids.fresh();
    c.tracks.insert(
        track,
        Track {
            name: "Piano".into(),
            instrument: inst,
            backing: TrackBacking::Single(ChannelSpec { backend: BackendId(0), midi_channel: 0 }),
            state: Default::default(),
        },
    );

    let q = MusicalDuration::quarters(1);
    let e = MusicalDuration::frac(1, 2);
    let h = MusicalDuration::quarters(2);

    // Voice 0 (upper): a melody with an accidental and an eighth pair.
    let mut v0 = Voice::new(0);
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(0), q, Step::C, 0, 5));
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(1), e, Step::D, 0, 5));
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::frac(3, 2), e, Step::E, 0, 5));
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(2), q, Step::F, 1, 5)); // F#5
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(3), q, Step::G, 0, 5));

    // Voice 1 (lower): half notes incl. a ledger-line middle C.
    let mut v1 = Voice::new(1);
    v1.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(0), h, Step::C, 0, 4));
    v1.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(2), h, Step::E, 0, 4));

    let mut voices = IndexMap::new();
    let vid0: VoiceId = c.ids.fresh();
    let vid1: VoiceId = c.ids.fresh();
    voices.insert(vid0, v0);
    voices.insert(vid1, v1);
    let staff = Staff { clef: Clef::Treble, voices, ..Default::default() };

    let part: PartId = c.ids.fresh();
    let mut parts = IndexMap::new();
    parts.insert(part, Part { name: "Piano".into(), kind: PartKind::Pitched, voice_count: 2, staff });
    let clip: ClipId = c.ids.fresh();
    c.clips.insert(
        clip,
        Clip {
            name: "demo".into(),
            meter_map: MeterMap::default(),
            length: MusicalDuration::quarters(4),
            parts,
            default_binding: vec![DefaultBind { part, track }],
        },
    );

    let pl: PlacementId = c.ids.fresh();
    c.arrangement.placements.insert(
        pl,
        Placement { clip, start: MusicalTime::quarters(0), bindings: vec![PartBinding { part, track, transpose: 0 }] },
    );

    c
}
