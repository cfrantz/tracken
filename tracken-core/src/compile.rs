//! Compile a [`Composition`] into a [`Performance`].
//!
//! Flattens the arrangement (placements x bindings x transpose) through the
//! clips' voices into timestamped backend events: articulation -> program, the
//! VPG voice -> member channel mapping, microtonal cents -> pitch bend, and the
//! tempo map -> seconds. [`lower_note`] is the shared lowering reused by audition.
//!
//! NOTE: v1 uses the explicit `midi_channel` carried by each `ChannelSpec`. The
//! channel-allocation/stealing pass (for >16 destinations and per-note-bend
//! microtonal) is deferred; see `docs/DESIGN.md`.

use crate::composition::Composition;
use crate::ids::ClipId;
use crate::instrument::MidiArticulation;
use crate::note::{Dynamic, Element, Marking, Note};
use crate::perf::{PerfEvent, PerfMsg, Performance};
use crate::tempo::{TempoCurve, TempoMap};
use crate::timing::{MusicalDuration, MusicalTime};
use crate::track::{Track, TrackBacking};

/// Absolute seconds at musical position `at`, integrating the tempo map.
pub fn seconds_at(tempo: &TempoMap, at: MusicalTime) -> f64 {
    let target = at.as_quarters_f64();
    let pts = &tempo.points;
    let mut secs = 0.0;
    for i in 0..pts.len() {
        let q0 = pts[i].pos.as_quarters_f64();
        if q0 >= target {
            break;
        }
        let b0 = pts[i].bpm;
        let (q1, b1) = match pts.get(i + 1) {
            Some(p) => (p.pos.as_quarters_f64(), p.bpm),
            None => (f64::INFINITY, b0),
        };
        let seg_end = q1.min(target);
        let dq = seg_end - q0;
        if dq <= 0.0 {
            continue;
        }
        match pts[i].curve {
            TempoCurve::LinearToNext if q1.is_finite() && (b1 - b0).abs() > 1e-9 => {
                // bpm linear over [q0,q1]; integral of 60/bpm dq over [q0, seg_end]
                let slope = (b1 - b0) / (q1 - q0);
                let b_end = b0 + slope * dq;
                secs += 60.0 / slope * (b_end / b0).ln();
            }
            _ => secs += dq * 60.0 / b0,
        }
    }
    secs
}

fn channel_for(track: &Track, voice_index: u8) -> u8 {
    match &track.backing {
        TrackBacking::Single(cs) => cs.midi_channel,
        TrackBacking::Vpg(vpg) => vpg
            .members
            .get(voice_index as usize)
            .map(|m| m.channel.midi_channel)
            .unwrap_or(0),
    }
}

fn velocity_of(note: &Note) -> u8 {
    for m in &note.markings {
        if let Marking::Dynamic(d) = m {
            return dynamic_velocity(*d);
        }
    }
    80 // mf default
}

fn dynamic_velocity(d: Dynamic) -> u8 {
    match d {
        Dynamic::Pppp => 8,
        Dynamic::Ppp => 20,
        Dynamic::Pp => 33,
        Dynamic::P => 49,
        Dynamic::Mp => 64,
        Dynamic::Mf => 80,
        Dynamic::F => 96,
        Dynamic::Ff => 112,
        Dynamic::Fff => 120,
        Dynamic::Ffff => 127,
    }
}

/// cents -> 14-bit pitch bend assuming a +/-2 semitone bend range.
fn bend_of(cents: i16) -> i16 {
    (cents as f64 * 40.96).round().clamp(-8191.0, 8191.0) as i16
}

/// Lower one note to backend events on `channel`, applying `transpose`,
/// `program` (articulation), and microtonal `cents`. `base` is the placement's
/// start; times come from integrating `tempo`. Shared by `compile` and audition.
pub fn lower_note(
    out: &mut Vec<PerfEvent>,
    note: &Note,
    channel: u8,
    transpose: i8,
    program: MidiArticulation,
    base: MusicalTime,
    tempo: &TempoMap,
) {
    let on = seconds_at(tempo, base + note.onset);
    let off = seconds_at(tempo, base + note.onset + note.duration);
    let velocity = velocity_of(note);
    for pitch in note.pitches.iter() {
        let key = (pitch.midi() + transpose as i32).clamp(0, 127) as u8;
        out.push(PerfEvent {
            time: on,
            channel,
            msg: PerfMsg::Program { bank: program.bank, program: program.program },
        });
        if let Some(cents) = pitch.cents {
            out.push(PerfEvent { time: on, channel, msg: PerfMsg::PitchBend { value: bend_of(cents) } });
        }
        out.push(PerfEvent { time: on, channel, msg: PerfMsg::NoteOn { key, velocity } });
        out.push(PerfEvent { time: off, channel, msg: PerfMsg::NoteOff { key } });
    }
}

/// Same set of sounding pitches (by MIDI number).
fn same_pitches(a: &Note, b: &Note) -> bool {
    if a.pitches.len() != b.pitches.len() {
        return false;
    }
    let mut am: Vec<i32> = a.pitches.iter().map(|p| p.midi()).collect();
    let mut bm: Vec<i32> = b.pitches.iter().map(|p| p.midi()).collect();
    am.sort_unstable();
    bm.sort_unstable();
    am == bm
}

/// A voice's notes (rests dropped) with tied chains merged into single sustained
/// notes, so a tie plays as one note rather than re-attacking.
fn merge_tied(elements: &[Element]) -> Vec<Note> {
    let notes: Vec<&Note> = elements
        .iter()
        .filter_map(|e| match e {
            Element::Note(n) => Some(n),
            _ => None,
        })
        .collect();
    let mut out: Vec<Note> = Vec::new();
    let mut i = 0;
    while i < notes.len() {
        let mut cur = notes[i].clone();
        while cur.tie_to_next && i + 1 < notes.len() {
            let nxt = notes[i + 1];
            let cur_end = cur.onset.0 + cur.duration.0;
            if nxt.onset.0 == cur_end && same_pitches(&cur, nxt) {
                cur.duration = MusicalDuration(cur.duration.0 + nxt.duration.0);
                cur.tie_to_next = nxt.tie_to_next;
                i += 1;
            } else {
                break;
            }
        }
        out.push(cur);
        i += 1;
    }
    out
}

/// Compile the whole composition into a time-sorted [`Performance`].
pub fn compile(comp: &Composition) -> Performance {
    let mut events: Vec<PerfEvent> = Vec::new();

    for placement in comp.arrangement.placements.values() {
        let Some(clip) = comp.clips.get(&placement.clip) else { continue };
        for b in &placement.bindings {
            let (Some(part), Some(track)) = (clip.parts.get(&b.part), comp.tracks.get(&b.track))
            else {
                continue;
            };
            let instrument = comp.instruments.get(&track.instrument);
            for voice in part.staff.voices.values() {
                let channel = channel_for(track, voice.index);
                for n in merge_tied(&voice.elements) {
                    let program = instrument
                        .and_then(|i| {
                            let art = n.articulation.unwrap_or(i.default_articulation);
                            i.articulations.get(&art).map(|a| a.midi)
                        })
                        .unwrap_or(MidiArticulation { bank: 0, program: 0 });
                    lower_note(&mut events, &n, channel, b.transpose, program, placement.start, &comp.tempo_map);
                }
            }
        }
    }

    events.sort_by(|a, b| a.time.total_cmp(&b.time).then(a.msg.rank().cmp(&b.msg.rank())));
    let end = events
        .iter()
        .filter(|e| matches!(e.msg, PerfMsg::NoteOff { .. }))
        .map(|e| e.time)
        .fold(0.0, f64::max);
    Performance { events, end }
}

/// Compile a single clip in isolation (its default bindings, at time 0, no
/// per-placement transpose) — for the fragment/audition transport.
pub fn compile_clip(comp: &Composition, clip_id: ClipId) -> Performance {
    let mut events: Vec<PerfEvent> = Vec::new();
    if let Some(clip) = comp.clips.get(&clip_id) {
        for db in &clip.default_binding {
            let (Some(part), Some(track)) = (clip.parts.get(&db.part), comp.tracks.get(&db.track)) else {
                continue;
            };
            let instrument = comp.instruments.get(&track.instrument);
            for voice in part.staff.voices.values() {
                let channel = channel_for(track, voice.index);
                for n in merge_tied(&voice.elements) {
                    let program = instrument
                        .and_then(|i| {
                            let art = n.articulation.unwrap_or(i.default_articulation);
                            i.articulations.get(&art).map(|a| a.midi)
                        })
                        .unwrap_or(MidiArticulation { bank: 0, program: 0 });
                    lower_note(&mut events, &n, channel, 0, program, MusicalTime::ZERO, &comp.tempo_map);
                }
            }
        }
    }
    events.sort_by(|a, b| a.time.total_cmp(&b.time).then(a.msg.rank().cmp(&b.msg.rank())));
    let end = events
        .iter()
        .filter(|e| matches!(e.msg, PerfMsg::NoteOff { .. }))
        .map(|e| e.time)
        .fold(0.0, f64::max);
    Performance { events, end }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::{Clip, MeterMap, Part, PartKind};
    use crate::ids::*;
    use crate::instrument::{Articulation, ArticulationTrigger, Instrument};
    use crate::pitch::{Pitch, Step};
    use crate::staff::{Staff, Voice};
    use crate::tempo::TempoPoint;
    use crate::timing::{MusicalDuration, MusicalTime};
    use crate::track::{ChannelSpec, Track, TrackBacking};
    use indexmap::IndexMap;

    #[test]
    fn tempo_step_120_bpm() {
        let t = TempoMap::default(); // 120 bpm
        assert!((seconds_at(&t, MusicalTime::quarters(1)) - 0.5).abs() < 1e-9);
        assert!((seconds_at(&t, MusicalTime::quarters(4)) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn tempo_step_change() {
        // 120 bpm for 2 quarters (1.0s), then 60 bpm
        let t = TempoMap {
            points: vec![
                TempoPoint { pos: MusicalTime::quarters(0), bpm: 120.0, curve: TempoCurve::Step },
                TempoPoint { pos: MusicalTime::quarters(2), bpm: 60.0, curve: TempoCurve::Step },
            ],
        };
        assert!((seconds_at(&t, MusicalTime::quarters(2)) - 1.0).abs() < 1e-9);
        // 2 more quarters at 60 bpm = 2.0s -> total 3.0s
        assert!((seconds_at(&t, MusicalTime::quarters(4)) - 3.0).abs() < 1e-9);
    }

    fn one_note_comp() -> Composition {
        let mut c = Composition::new();
        let art: ArticulationId = c.ids.fresh();
        let mut arts = IndexMap::new();
        arts.insert(
            art,
            Articulation {
                name: "a".into(),
                trigger: ArticulationTrigger::Default,
                midi: MidiArticulation { bank: 0, program: 40 },
            },
        );
        let inst: InstrumentId = c.ids.fresh();
        c.instruments.insert(inst, Instrument { name: "i".into(), default_articulation: art, articulations: arts });

        let track: TrackId = c.ids.fresh();
        c.tracks.insert(
            track,
            Track {
                name: "t".into(),
                instrument: inst,
                backing: TrackBacking::Single(ChannelSpec { backend: BackendId(0), midi_channel: 3 }),
                state: Default::default(),
            },
        );

        let part: PartId = c.ids.fresh();
        let voice: VoiceId = c.ids.fresh();
        let note: NoteId = c.ids.fresh();
        let mut voices = IndexMap::new();
        voices.insert(
            voice,
            Voice {
                index: 0,
                elements: vec![Element::Note(Note::single(
                    note,
                    MusicalTime::quarters(0),
                    MusicalDuration::quarters(1),
                    Pitch::new(Step::C, 0, 4), // midi 60
                ))],
            },
        );
        let staff = Staff { voices, ..Default::default() };
        let mut parts = IndexMap::new();
        parts.insert(part, Part { name: "p".into(), kind: PartKind::Pitched, voice_count: 1, staff });
        let clip: ClipId = c.ids.fresh();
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

        let pl: PlacementId = c.ids.fresh();
        c.arrangement.placements.insert(
            pl,
            crate::arrangement::Placement {
                clip,
                start: MusicalTime::quarters(0),
                bindings: vec![crate::arrangement::PartBinding { part, track, transpose: 12 }],
            },
        );
        c
    }

    #[test]
    fn merge_tied_combines_chain() {
        let mut n0 = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
        n0.tie_to_next = true;
        let n1 = Note::single(NoteId(2), MusicalTime::quarters(1), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
        let merged = merge_tied(&[Element::Note(n0), Element::Note(n1)]);
        assert_eq!(merged.len(), 1, "tied pair merges to one note");
        assert_eq!(merged[0].duration, MusicalDuration::quarters(2));
    }

    #[test]
    fn compiles_one_note() {
        let perf = compile(&one_note_comp());
        // Program, NoteOn at t=0; NoteOff at t=0.5 (quarter @120bpm)
        assert_eq!(perf.events.len(), 3);
        assert_eq!(perf.events[0].msg, PerfMsg::Program { bank: 0, program: 40 });
        assert_eq!(perf.events[1].channel, 3);
        // C4(60) transposed +12 = 72
        assert_eq!(perf.events[1].msg, PerfMsg::NoteOn { key: 72, velocity: 80 });
        assert_eq!(perf.events[2].msg, PerfMsg::NoteOff { key: 72 });
        assert!((perf.events[2].time - 0.5).abs() < 1e-9);
        assert!((perf.end - 0.5).abs() < 1e-9);
    }
}
