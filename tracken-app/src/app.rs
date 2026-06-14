//! Application state and the notation editor: render a clip, select notes,
//! step-enter notes from a QWERTY piano with audition, and undo/redo. (Phase 3c.)

use std::collections::HashMap;
use std::path::Path;

use imgui::Key;
use indexmap::IndexMap;
use tracken_core::command::{sorted_index, InsertNote, RemoveNote};
use tracken_core::layout::{layout_clip, proportional_x, Layout};
use tracken_core::occupancy::{assign, VoiceAssignment};
use tracken_core::*;
use tracken_engine::Engine;

use crate::notation::{draw_layout, VoicePalette};

/// QWERTY piano: (key, semitone offset from the base octave's C). Two rows give
/// roughly two octaves; black keys are the home-row's upper letters.
const PIANO: [(Key, i32); 21] = [
    (Key::Z, 0),
    (Key::S, 1),
    (Key::X, 2),
    (Key::D, 3),
    (Key::C, 4),
    (Key::V, 5),
    (Key::G, 6),
    (Key::B, 7),
    (Key::H, 8),
    (Key::N, 9),
    (Key::J, 10),
    (Key::M, 11),
    (Key::Q, 12),
    (Key::W, 14),
    (Key::E, 16),
    (Key::R, 17),
    (Key::T, 19),
    (Key::Y, 21),
    (Key::U, 23),
    (Key::I, 24),
    (Key::O, 26),
];

struct AuditionNote {
    channel: u8,
    key: u8,
    bank: u16,
    program: u8,
}

pub struct App {
    comp: Composition,
    history: History,
    clip: ClipId,
    layout: Layout,
    metrics: FontMetrics,
    leland: imgui::FontId,
    space: f32,
    palette: VoicePalette,
    engine: Option<Engine>,

    // editor state
    cursor: MusicalTime,
    duration: MusicalDuration,
    base_octave: i8,
    active_voice: u8,
    selection: Option<NoteId>,
    held: HashMap<i32, (u8, u8)>, // piano offset -> (channel, key) currently sounding
    status: String,
}

impl App {
    pub fn new(leland: imgui::FontId, space: f32, metrics: FontMetrics, soundfont: &Path) -> Self {
        let comp = build_demo();
        let clip = *comp.clips.keys().next().unwrap();
        let layout = layout_clip(&comp.clips[&clip], &metrics);

        let (engine, status) = match Engine::new(compile(&comp), soundfont) {
            Ok(e) => (Some(e), "audio ready".to_string()),
            Err(e) => (None, format!("audio unavailable: {e}")),
        };

        App {
            comp,
            history: History::default(),
            clip,
            layout,
            metrics,
            leland,
            space,
            palette: VoicePalette::default_palette(),
            engine,
            cursor: MusicalTime::ZERO,
            duration: MusicalDuration::quarters(1),
            base_octave: 4,
            active_voice: 0,
            selection: None,
            held: HashMap::new(),
            status,
        }
    }

    pub fn frame(&mut self, ui: &imgui::Ui) {
        self.handle_keys(ui);

        ui.window("Tracken")
            .position([20.0, 20.0], imgui::Condition::FirstUseEver)
            .size([1100.0, 640.0], imgui::Condition::FirstUseEver)
            .build(|| {
                self.transport_row(ui);
                ui.separator();
                self.toolbar(ui);
                ui.separator();
                self.canvas(ui);
                ui.separator();
                ui.text_disabled(&self.status);
            });
    }

    fn transport_row(&mut self, ui: &imgui::Ui) {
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
            ui.text(format!("{:.2}s {}", e.playhead_seconds(), if e.is_playing() { ">" } else { "[]" }));
        }
        ui.same_line();
        if ui.button("Undo") {
            self.undo();
        }
        ui.same_line();
        if ui.button("Redo") {
            self.redo();
        }
    }

    fn toolbar(&mut self, ui: &imgui::Ui) {
        ui.text("Dur:");
        for (label, dur) in [
            ("whole", MusicalDuration::quarters(4)),
            ("half", MusicalDuration::quarters(2)),
            ("quarter", MusicalDuration::quarters(1)),
            ("eighth", MusicalDuration::frac(1, 2)),
            ("16th", MusicalDuration::frac(1, 4)),
        ] {
            ui.same_line();
            let selected = self.duration == dur;
            if selected {
                ui.text(format!("[{label}]"));
            } else if ui.button(label) {
                self.duration = dur;
            }
        }

        ui.text("Voice:");
        let indices: Vec<u8> = self
            .comp
            .clips
            .get(&self.clip)
            .and_then(|c| c.parts.values().next())
            .map(|p| {
                let mut v: Vec<u8> = p.staff.voices.values().map(|v| v.index).collect();
                v.sort_unstable();
                v
            })
            .unwrap_or_default();
        for idx in indices {
            ui.same_line();
            if self.active_voice == idx {
                ui.text(format!("[V{idx}]"));
            } else if ui.button(format!("V{idx}")) {
                self.active_voice = idx;
            }
        }

        ui.same_line();
        ui.text(format!("  Oct {}", self.base_octave));
        ui.same_line();
        if ui.button("-") {
            self.base_octave = (self.base_octave - 1).max(0);
        }
        ui.same_line();
        if ui.button("+") {
            self.base_octave = (self.base_octave + 1).min(8);
        }
        ui.same_line();
        ui.text_disabled(format!("cursor {:.2}q", self.cursor.as_quarters_f64()));
    }

    fn canvas(&mut self, ui: &imgui::Ui) {
        let space = self.space;
        let cursor_pos = ui.cursor_screen_pos();
        let origin = [cursor_pos[0] + 12.0, cursor_pos[1] + 24.0];

        draw_layout(ui, self.leland, space, &self.layout, origin, &self.palette, &self.metrics);
        self.draw_overlays(ui, origin);

        let height_spaces = self.layout.staves.last().map(|s| s.y_offset + 4.0).unwrap_or(8.0) + 6.0;
        let size = [self.layout.width * space + 24.0, height_spaces * space + 24.0];
        if ui.invisible_button("canvas", size) {
            let mp = ui.io().mouse_pos;
            self.on_click([mp[0] - origin[0], mp[1] - origin[1]]);
        }
    }

    fn draw_overlays(&self, ui: &imgui::Ui, origin: [f32; 2]) {
        let dl = ui.get_window_draw_list();
        let space = self.space;
        // edit cursor
        let cx = origin[0] + proportional_x(self.cursor) * space;
        let top = origin[1];
        let bot = origin[1] + (self.layout.staves.last().map(|s| s.y_offset + 4.0).unwrap_or(4.0)) * space;
        dl.add_line([cx, top], [cx, bot], [0.9, 0.8, 0.3, 0.8]).thickness(1.0).build();
        // selection highlight
        if let Some(sel) = self.selection {
            for ps in &self.layout.staves {
                let oy = origin[1] + ps.y_offset * space;
                for h in ps.staff.hit_rects.iter().filter(|h| h.note == sel) {
                    let a = [origin[0] + h.x * space - 1.0, oy + h.y * space - 1.0];
                    let b = [origin[0] + (h.x + h.w) * space + 1.0, oy + (h.y + h.h) * space + 1.0];
                    dl.add_rect(a, b, [1.0, 0.9, 0.2, 0.9]).thickness(1.5).build();
                }
            }
        }
    }

    fn on_click(&mut self, rel: [f32; 2]) {
        let space = self.space;
        // select a note under the cursor, else move the edit cursor to the click x
        for ps in &self.layout.staves {
            let oy = ps.y_offset * space;
            for h in &ps.staff.hit_rects {
                let x0 = h.x * space;
                let y0 = oy + h.y * space;
                if rel[0] >= x0 && rel[0] <= x0 + h.w * space && rel[1] >= y0 && rel[1] <= y0 + h.h * space {
                    self.selection = Some(h.note);
                    return;
                }
            }
        }
        // snap cursor to the nearest grid position (by current duration)
        let q = ((rel[0] / space - 4.0) / 3.0).max(0.0); // inverse of proportional_x
        let step = self.duration.as_quarters_f64();
        let snapped = (q as f64 / step).round() * step;
        self.cursor = MusicalTime::frac((snapped * 720.0) as i64, 720);
        self.selection = None;
    }

    fn handle_keys(&mut self, ui: &imgui::Ui) {
        let io = ui.io();
        let ctrl = io.key_ctrl;
        let shift = io.key_shift;

        if ctrl {
            if ui.is_key_pressed(Key::Z) {
                if shift {
                    self.redo();
                } else {
                    self.undo();
                }
            }
            if ui.is_key_pressed(Key::Y) {
                self.redo();
            }
            return; // don't treat ctrl-combos as piano input
        }

        if ui.is_key_pressed(Key::LeftArrow) {
            let back = MusicalTime(self.cursor.0 - self.duration.0);
            self.cursor = if back < MusicalTime::ZERO { MusicalTime::ZERO } else { back };
        }
        if ui.is_key_pressed(Key::RightArrow) {
            self.cursor = MusicalTime(self.cursor.0 + self.duration.0);
        }
        if ui.is_key_pressed(Key::Backspace) || ui.is_key_pressed(Key::Delete) {
            self.delete_selected();
        }

        // piano: insert on press (audition note-on), note-off on release
        for (key, offset) in PIANO {
            if ui.is_key_pressed(key) {
                let pitch = self.pitch_for(offset);
                if let Some(a) = self.insert(pitch) {
                    if let Some(e) = &mut self.engine {
                        e.send_live(a.channel, PerfMsg::Program { bank: a.bank, program: a.program });
                        e.send_live(a.channel, PerfMsg::NoteOn { key: a.key, velocity: 90 });
                    }
                    self.held.insert(offset, (a.channel, a.key));
                }
            }
            if ui.is_key_released(key) {
                if let Some((ch, k)) = self.held.remove(&offset) {
                    if let Some(e) = &mut self.engine {
                        e.send_live(ch, PerfMsg::NoteOff { key: k });
                    }
                }
            }
        }
    }

    fn pitch_for(&self, offset: i32) -> Pitch {
        let midi = (self.base_octave as i32 + 1) * 12 + offset;
        pitch_from_midi(midi)
    }

    fn first_part(&self) -> Option<PartId> {
        self.comp.clips.get(&self.clip)?.parts.keys().next().copied()
    }

    fn bound_track(&self, part: PartId) -> Option<TrackId> {
        let clip = self.comp.clips.get(&self.clip)?;
        clip.default_binding.iter().find(|b| b.part == part).map(|b| b.track)
    }

    /// Decide the target voice for an insert: active voice on a Single track,
    /// occupancy-assigned on a VPG (rejection -> Err with reason).
    fn resolve_voice(&self, part: PartId, onset: MusicalTime, dur: MusicalDuration) -> Result<VoiceId, String> {
        let clip = self.comp.clips.get(&self.clip).ok_or("no clip")?;
        let staff = &clip.parts.get(&part).ok_or("no part")?.staff;
        let track = self.bound_track(part).and_then(|t| self.comp.tracks.get(&t));

        let idx = match track.map(|t| &t.backing) {
            Some(TrackBacking::Vpg(vpg)) => match assign(staff, vpg.members.len() as u8, onset, dur) {
                VoiceAssignment::Assign(vi) => vi,
                VoiceAssignment::Rejected(_) => {
                    return Err(format!("no free voice at {:.2}q", onset.as_quarters_f64()))
                }
            },
            _ => self.active_voice,
        };
        staff
            .voices
            .iter()
            .find(|(_, v)| v.index == idx)
            .map(|(id, _)| *id)
            .ok_or_else(|| format!("voice {idx} not present"))
    }

    fn insert(&mut self, pitch: Pitch) -> Option<AuditionNote> {
        let part = self.first_part()?;
        let onset = self.cursor;
        let dur = self.duration;
        let voice = match self.resolve_voice(part, onset, dur) {
            Ok(v) => v,
            Err(e) => {
                self.status = e;
                return None;
            }
        };

        let audition = self.audition_for(part, voice, pitch);

        let note_id: NoteId = self.comp.ids.fresh();
        let note = Note::single(note_id, onset, dur, pitch);
        let at = {
            let els = &self.comp.clips[&self.clip].parts[&part].staff.voices[&voice].elements;
            sorted_index(els, onset)
        };
        self.history.execute(&mut self.comp, Box::new(InsertNote { clip: self.clip, part, voice, at, note }));
        self.selection = Some(note_id);
        self.cursor = MusicalTime(onset.0 + dur.0);
        self.status = format!("inserted {:?}", pitch.step);
        self.recompute();
        audition
    }

    fn delete_selected(&mut self) {
        let Some(sel) = self.selection else { return };
        let Some(part) = self.first_part() else { return };
        // find which voice holds the note
        let voice = self.comp.clips.get(&self.clip).and_then(|c| {
            c.parts.get(&part).and_then(|p| {
                p.staff.voices.iter().find_map(|(id, v)| {
                    v.elements
                        .iter()
                        .any(|e| matches!(e, Element::Note(n) if n.id == sel))
                        .then_some(*id)
                })
            })
        });
        if let Some(voice) = voice {
            self.history.execute(
                &mut self.comp,
                Box::new(RemoveNote { clip: self.clip, part, voice, note: sel }),
            );
            self.selection = None;
            self.status = "deleted note".into();
            self.recompute();
        }
    }

    fn undo(&mut self) {
        if self.history.undo(&mut self.comp) {
            self.status = "undo".into();
            self.recompute();
        }
    }

    fn redo(&mut self) {
        if self.history.redo(&mut self.comp) {
            self.status = "redo".into();
            self.recompute();
        }
    }

    fn recompute(&mut self) {
        if let Some(clip) = self.comp.clips.get(&self.clip) {
            self.layout = layout_clip(clip, &self.metrics);
        }
        if let Some(e) = &self.engine {
            e.set_performance(compile(&self.comp));
        }
    }

    fn audition_for(&self, part: PartId, voice: VoiceId, pitch: Pitch) -> Option<AuditionNote> {
        let clip = self.comp.clips.get(&self.clip)?;
        let track_id = self.bound_track(part)?;
        let track = self.comp.tracks.get(&track_id)?;
        let voice_index = clip.parts.get(&part)?.staff.voices.get(&voice)?.index;
        let channel = match &track.backing {
            TrackBacking::Single(cs) => cs.midi_channel,
            TrackBacking::Vpg(vpg) => vpg.members.get(voice_index as usize)?.channel.midi_channel,
        };
        let instrument = self.comp.instruments.get(&track.instrument);
        let (bank, program) = instrument
            .and_then(|i| i.articulations.get(&i.default_articulation).map(|a| (a.midi.bank, a.midi.program)))
            .unwrap_or((0, 0));
        Some(AuditionNote { channel, key: pitch.midi().clamp(0, 127) as u8, bank, program })
    }
}

fn pitch_from_midi(midi: i32) -> Pitch {
    let octave = (midi / 12 - 1) as i8;
    let (step, alter) = match midi.rem_euclid(12) {
        0 => (Step::C, 0),
        1 => (Step::C, 1),
        2 => (Step::D, 0),
        3 => (Step::D, 1),
        4 => (Step::E, 0),
        5 => (Step::F, 0),
        6 => (Step::F, 1),
        7 => (Step::G, 0),
        8 => (Step::G, 1),
        9 => (Step::A, 0),
        10 => (Step::A, 1),
        _ => (Step::B, 0),
    };
    Pitch::new(step, alter, octave)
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
