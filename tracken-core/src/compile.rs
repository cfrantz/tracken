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

use crate::clip::Part;
use crate::composition::Composition;
use crate::ids::ClipId;
use crate::instrument::{ArticulationTrigger, Instrument, MidiArticulation};
use crate::note::{Dynamic, Element, Marking, Note};
use crate::perf::{PerfEvent, PerfMsg, Performance};
use crate::pitch::diatonic_upper;
use crate::staff::{KeySignature, MidiMessage, StaffEventKind};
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

/// The note's own dynamic, else the one inherited from earlier in the staff.
fn velocity_of(note: &Note, inherited: Option<Dynamic>) -> u8 {
    note.markings
        .iter()
        .find_map(|m| match m {
            Marking::Dynamic(d) => Some(*d),
            _ => None,
        })
        .or(inherited)
        .map(dynamic_velocity)
        .unwrap_or(80) // mf default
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

/// cents -> 14-bit pitch bend assuming a +/-24 semitone bend range.
fn bend_of(cents: i16) -> i16 {
    (cents as f64 * 8192.0 / (crate::perf::BEND_RANGE_SEMITONES as f64 * 100.0))
        .round()
        .clamp(-8191.0, 8191.0) as i16
}

/// Lower one note to backend events on `channel`, applying `transpose`,
/// `program` (articulation), the track `gain`, and microtonal `cents`. `base` is
/// the placement's start; times come from integrating `tempo`. `dynamic` is the
/// dynamic in effect at the note (a marking on the note itself wins). Shared by
/// `compile` and audition. A gain that scales velocity below 1 silences the note.
#[allow(clippy::too_many_arguments)]
pub fn lower_note(
    out: &mut Vec<PerfEvent>,
    note: &Note,
    channel: u8,
    transpose: i8,
    program: MidiArticulation,
    gain: f32,
    base: MusicalTime,
    tempo: &TempoMap,
    dynamic: Option<Dynamic>,
    key: KeySignature,
    gliss_target: Option<i32>,
) {
    let on = seconds_at(tempo, base + note.onset);
    let dur = if note.markings.contains(&Marking::Staccato) {
        note.duration.0 / 2
    } else {
        note.duration.0
    };
    let off = seconds_at(tempo, base + note.onset + MusicalDuration(dur));
    let mut velocity = (velocity_of(note, dynamic) as f32 * gain).round() as i32;
    if velocity < 1 {
        return; // gained down to silence
    }
    if note.markings.contains(&Marking::Accent) {
        velocity += 15;
    }
    if note.markings.contains(&Marking::Marcato) {
        velocity += 25;
    }
    let velocity = velocity.min(127) as u8;

    if note.markings.contains(&Marking::Trill) {
        let seg_len = num_rational::Rational64::new(1, 8);
        for pitch in note.pitches.iter() {
            out.push(PerfEvent {
                time: on,
                channel,
                msg: PerfMsg::Program { bank: program.bank, program: program.program },
            });
            let bend = pitch.cents.map(bend_of).unwrap_or(0);
            out.push(PerfEvent { time: on, channel, msg: PerfMsg::PitchBend { value: bend } });

            let upper_pitch = diatonic_upper(*pitch, key);
            let mut t = note.onset.0;
            let end_time = note.onset.0 + dur;
            let mut i = 0;
            while t < end_time {
                let seg_onset = t;
                let seg_end = (t + seg_len).min(end_time);
                if seg_end <= seg_onset {
                    break;
                }
                let current_pitch = if i % 2 == 1 { upper_pitch } else { *pitch };
                let k_val = (current_pitch.midi() + transpose as i32).clamp(0, 127) as u8;
                let seg_on = seconds_at(tempo, base + MusicalTime(seg_onset));
                let seg_off = seconds_at(tempo, base + MusicalTime(seg_end));
                out.push(PerfEvent { time: seg_on, channel, msg: PerfMsg::NoteOn { key: k_val, velocity } });
                out.push(PerfEvent { time: seg_off, channel, msg: PerfMsg::NoteOff { key: k_val } });
                t = seg_end;
                i += 1;
            }
        }
    } else {
        for pitch in note.pitches.iter() {
            let key_val = (pitch.midi() + transpose as i32).clamp(0, 127) as u8;
            out.push(PerfEvent {
                time: on,
                channel,
                msg: PerfMsg::Program { bank: program.bank, program: program.program },
            });
            let bend = pitch.cents.map(bend_of).unwrap_or(0);
            out.push(PerfEvent { time: on, channel, msg: PerfMsg::PitchBend { value: bend } });
            out.push(PerfEvent { time: on, channel, msg: PerfMsg::NoteOn { key: key_val, velocity } });
            out.push(PerfEvent { time: off, channel, msg: PerfMsg::NoteOff { key: key_val } });
        }
        // Gliss ramp: from the note's own bend to the next note's nominal
        // pitch (which restates its own bend at onset). One ramp per note —
        // it follows the first pitch, since one channel carries one bend.
        if note.gliss_to_next {
            if let (Some(target), Some(pitch)) = (gliss_target, note.pitches.first()) {
                let units_per_semi = 8192.0 / crate::perf::BEND_RANGE_SEMITONES as f64;
                let start_units = pitch.cents.unwrap_or(0) as f64 / 100.0 * units_per_semi;
                let end_units = (target - pitch.midi()) as f64 * units_per_semi;
                for step in 1..=16 {
                    let ticks = note.onset.0 + (dur * step) / 16;
                    let event_time = seconds_at(tempo, base + MusicalTime(ticks));
                    if event_time > off {
                        continue;
                    }
                    let t_frac = step as f64 / 16.0;
                    let interpolated = start_units + t_frac * (end_units - start_units);
                    let bend_val = interpolated.round().clamp(-8191.0, 8191.0) as i16;
                    out.push(PerfEvent {
                        time: event_time,
                        channel,
                        msg: PerfMsg::PitchBend { value: bend_val },
                    });
                }
            }
        }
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
                cur.gliss_to_next = nxt.gliss_to_next;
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

/// True when `track` should sound, given whether any track is soloed.
fn audible(track: &Track, any_solo: bool) -> bool {
    !track.state.muted && (!any_solo || track.state.soloed)
}

const NO_PROGRAM: MidiArticulation = MidiArticulation { bank: 0, program: 0 };

/// The program for `note`: an explicit per-note articulation wins; else the
/// latest technique text at/before the onset selects the articulation whose
/// trigger matches; else the instrument's default.
fn resolve_articulation(
    note: &Note,
    texts: &[(MusicalTime, &str)],
    instrument: Option<&Instrument>,
) -> MidiArticulation {
    let Some(inst) = instrument else { return NO_PROGRAM };
    if let Some(a) = note.articulation.and_then(|id| inst.articulations.get(&id)) {
        return a.midi;
    }
    if let Some((_, s)) = texts.iter().rev().find(|(t, _)| *t <= note.onset) {
        let hit = inst
            .articulations
            .values()
            .find(|a| matches!(&a.trigger, ArticulationTrigger::TechniqueText(t) if t == s));
        if let Some(a) = hit {
            return a.midi;
        }
    }
    inst.articulations.get(&inst.default_articulation).map(|a| a.midi).unwrap_or(NO_PROGRAM)
}

/// Lower every voice of `part` (bound to `track`) into `events`, applying the
/// track's instrument/articulations, its gain, `transpose`, and `base`.
fn lower_part(
    events: &mut Vec<PerfEvent>,
    comp: &Composition,
    part: &Part,
    track: &Track,
    transpose: i8,
    base: MusicalTime,
) {
    let instrument = comp.instruments.get(&track.instrument);
    // A transposing instrument shifts sounding pitch below/above its notation;
    // fold it into the placement transpose (notation is unaffected).
    let transpose = transpose.saturating_add(instrument.map(|i| i.transpose).unwrap_or(0));
    // Technique-text changes on this staff, in onset order.
    let mut texts: Vec<(MusicalTime, &str)> = part
        .staff
        .events
        .iter()
        .filter_map(|e| match &e.kind {
            StaffEventKind::TechniqueText(s) => Some((e.onset, s.as_str())),
            _ => None,
        })
        .collect();
    texts.sort_by_key(|(t, _)| *t);
    // Dynamic markings apply to the whole staff (every voice) from their onset
    // until the next dynamic, like technique text above.
    let mut dyns: Vec<(MusicalTime, Dynamic)> = part
        .staff
        .voices
        .values()
        .flat_map(|v| v.elements.iter())
        .filter_map(|e| match e {
            Element::Note(n) => n.markings.iter().find_map(|m| match m {
                Marking::Dynamic(d) => Some((n.onset, *d)),
                _ => None,
            }),
            _ => None,
        })
        .collect();
    dyns.sort_by_key(|(t, _)| *t);
    let mut keys: Vec<(MusicalTime, KeySignature)> = part
        .staff
        .events
        .iter()
        .filter_map(|e| match &e.kind {
            StaffEventKind::KeyChange(k) => Some((e.onset, *k)),
            _ => None,
        })
        .collect();
    keys.sort_by_key(|(t, _)| *t);
    let mut progs: Vec<(MusicalTime, Option<u8>, u16, u8)> = part
        .staff
        .events
        .iter()
        .filter_map(|e| match &e.kind {
            StaffEventKind::ProgramChange { target_voice, bank, program, .. } => {
                Some((e.onset, *target_voice, *bank, *program))
            }
            _ => None,
        })
        .collect();
    progs.sort_by_key(|(t, ..)| *t);
    for voice in part.staff.voices.values() {
        let channel = channel_for(track, voice.index);
        let merged = merge_tied(&voice.elements);
        for i in 0..merged.len() {
            let n = &merged[i];
            let gliss_target = if i + 1 < merged.len() {
                merged[i + 1].pitches.first().map(|p| p.midi())
            } else {
                None
            };
            let base_program = resolve_articulation(n, &texts, instrument);
            let program = progs
                .iter()
                .rev()
                .find(|(t, tv, ..)| *t <= n.onset && (tv.is_none() || *tv == Some(voice.index)))
                .map(|(_, _, bank, prog)| MidiArticulation { bank: *bank, program: *prog })
                .unwrap_or(base_program);
            let dynamic = dyns.iter().rev().find(|(t, _)| *t <= n.onset).map(|(_, d)| *d);
            let key = keys
                .iter()
                .rev()
                .find(|(t, _)| *t <= n.onset)
                .map(|(_, k)| *k)
                .unwrap_or(part.staff.default_key);
            lower_note(events, n, channel, transpose, program, track.state.gain, base, &comp.tempo_map, dynamic, key, gliss_target);
        }
    }

    for e in &part.staff.events {
        let StaffEventKind::RawMidi {
            target_voice,
            msg: MidiMessage::ControlChange { controller, value },
            ..
        } = &e.kind
        else {
            continue;
        };
        let time = seconds_at(&comp.tempo_map, base + e.onset);
        // Distinct target channels (a Single-backed track shares one channel across
        // its voices; a VPG maps each voice to its own channel).
        let mut channels: Vec<u8> = part
            .staff
            .voices
            .values()
            .filter(|v| target_voice.is_none() || *target_voice == Some(v.index))
            .map(|v| channel_for(track, v.index))
            .collect();
        channels.sort_unstable();
        channels.dedup();
        for channel in channels {
            events.push(PerfEvent {
                time,
                channel,
                msg: PerfMsg::ControlChange { controller: *controller, value: *value },
            });
        }
    }
}

/// Time-sort the events and wrap them as a [`Performance`].
fn finish(mut events: Vec<PerfEvent>) -> Performance {
    events.sort_by(|a, b| a.time.total_cmp(&b.time).then(a.msg.rank().cmp(&b.msg.rank())));
    let end = events
        .iter()
        .filter(|e| matches!(e.msg, PerfMsg::NoteOff { .. }))
        .map(|e| e.time)
        .fold(0.0, f64::max);
    Performance { events, end }
}

/// Compile the whole composition into a time-sorted [`Performance`].
pub fn compile(comp: &Composition) -> Performance {
    let mut events: Vec<PerfEvent> = Vec::new();
    let any_solo = comp.tracks.values().any(|t| t.state.soloed);

    for placement in comp.arrangement.placements.values() {
        let Some(clip) = comp.clips.get(&placement.clip) else { continue };
        for b in &placement.bindings {
            let (Some(part), Some(track)) = (clip.parts.get(&b.part), comp.tracks.get(&b.track))
            else {
                continue;
            };
            if !audible(track, any_solo) {
                continue;
            }
            lower_part(&mut events, comp, part, track, b.transpose, placement.start);
        }
    }

    finish(events)
}

/// Compile a single clip in isolation (its default bindings, at time 0, no
/// per-placement transpose) — for the fragment/audition transport.
pub fn compile_clip(comp: &Composition, clip_id: ClipId) -> Performance {
    let mut events: Vec<PerfEvent> = Vec::new();
    let any_solo = comp.tracks.values().any(|t| t.state.soloed);
    if let Some(clip) = comp.clips.get(&clip_id) {
        for db in &clip.default_binding {
            let (Some(part), Some(track)) = (clip.parts.get(&db.part), comp.tracks.get(&db.track)) else {
                continue;
            };
            if !audible(track, any_solo) {
                continue;
            }
            lower_part(&mut events, comp, part, track, 0, MusicalTime::ZERO);
        }
    }
    finish(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::{Clip, MeterMap, Part, PartKind};
    use crate::ids::*;
    use crate::instrument::{Articulation, ArticulationTrigger, Instrument};
    use crate::pitch::{Pitch, Step};
    use crate::staff::{Staff, Voice, TextEvent};
    use crate::tempo::TempoPoint;
    use crate::timing::{MusicalDuration, MusicalTime};
    use crate::track::{ChannelSpec, Color, Track, TrackBacking, VirtualPolyphonyGroup, VpgMember};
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
        c.instruments.insert(inst, Instrument { name: "i".into(), transpose: 0, default_articulation: art, articulations: arts });

        let track: TrackId = c.ids.fresh();
        c.tracks.insert(
            track,
            Track {
                name: "t".into(),
                instrument: inst,
                backing: TrackBacking::Single(ChannelSpec { backend: BackendId(0), midi_channel: 3 }),
                state: Default::default(),
                color: None,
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
        // Program, PitchBend(0), NoteOn at t=0; NoteOff at t=0.5 (quarter @120bpm)
        assert_eq!(perf.events.len(), 4);
        assert_eq!(perf.events[0].msg, PerfMsg::Program { bank: 0, program: 40 });
        assert_eq!(perf.events[1].msg, PerfMsg::PitchBend { value: 0 });
        assert_eq!(perf.events[2].channel, 3);
        // C4(60) transposed +12 = 72
        assert_eq!(perf.events[2].msg, PerfMsg::NoteOn { key: 72, velocity: 80 });
        assert_eq!(perf.events[3].msg, PerfMsg::NoteOff { key: 72 });
        assert!((perf.events[3].time - 0.5).abs() < 1e-9);
        assert!((perf.end - 0.5).abs() < 1e-9);
    }

    #[test]
    fn instrument_transpose_shifts_sounding_pitch() {
        // one_note_comp binds the placement at +12 (written C4/60 -> sounding 72).
        // A transposing instrument at -12 folds in and cancels it, so the note
        // sounds at the written C4 (60). Notation is untouched by construction.
        let mut c = one_note_comp();
        for inst in c.instruments.values_mut() {
            inst.transpose = -12;
        }
        let perf = compile(&c);
        let noteon = perf.events.iter().find(|e| matches!(e.msg, PerfMsg::NoteOn { .. })).unwrap();
        assert_eq!(noteon.msg, PerfMsg::NoteOn { key: 60, velocity: 80 });
    }

    #[test]
    fn percussion_note_plays_on_channel_9() {
        use crate::pitch::spell_midi;
        use crate::staff::{Clef, KeySignature};

        let mut c = Composition::new();
        let art: ArticulationId = c.ids.fresh();
        let mut arts = IndexMap::new();
        arts.insert(
            art,
            Articulation {
                name: "kit".into(),
                trigger: ArticulationTrigger::Default,
                midi: MidiArticulation { bank: 0, program: 0 },
            },
        );
        let inst: InstrumentId = c.ids.fresh();
        c.instruments.insert(inst, Instrument { name: "Drum Kit".into(), transpose: 0, default_articulation: art, articulations: arts });

        let track: TrackId = c.ids.fresh();
        c.tracks.insert(
            track,
            Track {
                name: "Drums".into(),
                instrument: inst,
                backing: TrackBacking::Single(ChannelSpec { backend: BackendId(0), midi_channel: 9 }),
                state: Default::default(),
                color: None,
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
                    spell_midi(38, KeySignature::default()),
                ))],
            },
        );
        let staff = Staff { voices, clef: Clef::Percussion, ..Default::default() };
        let mut parts = IndexMap::new();
        parts.insert(part, Part { name: "Drums".into(), kind: PartKind::Percussion, voice_count: 1, staff });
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
                bindings: vec![crate::arrangement::PartBinding { part, track, transpose: 0 }],
            },
        );

        let perf = compile(&c);
        // Program, PitchBend(0), NoteOn, NoteOff
        assert_eq!(perf.events.len(), 4);
        assert_eq!(perf.events[0].channel, 9);
        assert_eq!(perf.events[0].msg, PerfMsg::Program { bank: 0, program: 0 });
        assert_eq!(perf.events[1].channel, 9);
        assert_eq!(perf.events[1].msg, PerfMsg::PitchBend { value: 0 });
        assert_eq!(perf.events[2].channel, 9);
        assert_eq!(perf.events[2].msg, PerfMsg::NoteOn { key: 38, velocity: 80 });
        assert_eq!(perf.events[3].channel, 9);
        assert_eq!(perf.events[3].msg, PerfMsg::NoteOff { key: 38 });
        assert!((perf.events[3].time - 0.5).abs() < 1e-9);
        assert!((perf.end - 0.5).abs() < 1e-9);
    }

    #[test]
    fn bend_resets_after_a_microtonal_note() {
        let mut c = one_note_comp();
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        let v = part.staff.voices.values_mut().next().unwrap();
        // a +50c note followed by a plain note on the same channel
        let mut bent = Note::single(NoteId(10), MusicalTime::quarters(0), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
        bent.pitches[0].cents = Some(50);
        let plain = Note::single(NoteId(11), MusicalTime::quarters(1), MusicalDuration::quarters(1), Pitch::new(Step::D, 0, 4));
        v.elements = vec![Element::Note(bent), Element::Note(plain)];

        let perf = compile(&c);
        let bends: Vec<(f64, i16)> = perf
            .events
            .iter()
            .filter_map(|e| match e.msg {
                PerfMsg::PitchBend { value } => Some((e.time, value)),
                _ => None,
            })
            .collect();
        assert_eq!(bends.len(), 2);
        assert_eq!(bends[0].1, bend_of(50), "microtonal note bends");
        assert_eq!(bends[1].1, 0, "the following plain note resets the bend");
    }

    #[test]
    fn dynamics_persist_until_the_next_change() {
        let mut c = one_note_comp();
        let note_at = |q: i64, id: u64, d: Option<Dynamic>| {
            let mut n = Note::single(
                NoteId(id),
                MusicalTime::quarters(q),
                MusicalDuration::quarters(1),
                Pitch::new(Step::C, 0, 4),
            );
            if let Some(d) = d {
                n.markings.push(Marking::Dynamic(d));
            }
            Element::Note(n)
        };
        let vid: VoiceId = c.ids.fresh();
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        // voice 0: unmarked, p, unmarked, f
        part.staff.voices.values_mut().next().unwrap().elements = vec![
            note_at(0, 10, None),
            note_at(1, 11, Some(Dynamic::P)),
            note_at(2, 12, None),
            note_at(3, 13, Some(Dynamic::F)),
        ];
        // voice 1: an unmarked note that inherits voice 0's p (staff-wide)
        part.staff.voices.insert(vid, Voice { index: 1, elements: vec![note_at(2, 20, None)] });
        part.voice_count = 2;

        let perf = compile(&c);
        let mut ons: Vec<(f64, u8)> = perf
            .events
            .iter()
            .filter_map(|e| match e.msg {
                PerfMsg::NoteOn { velocity, .. } => Some((e.time, velocity)),
                _ => None,
            })
            .collect();
        ons.sort_by(|a, b| a.0.total_cmp(&b.0));
        let vels: Vec<u8> = ons.iter().map(|(_, v)| *v).collect();
        // q0 default mf (before any dynamic), q1 p, q2 both voices inherit p, q3 f
        assert_eq!(vels, vec![80, 49, 49, 49, 96]);
    }

    #[test]
    fn muted_track_is_silent() {
        let mut c = one_note_comp();
        c.tracks.values_mut().next().unwrap().state.muted = true;
        assert!(compile(&c).events.is_empty());
    }

    #[test]
    fn solo_isolates_track() {
        // Second track on channel 5 + a second placement binding the same part to it.
        let mut c = one_note_comp();
        let inst = *c.instruments.keys().next().unwrap();
        let part = *c.clips.values().next().unwrap().parts.keys().next().unwrap();
        let clip = *c.clips.keys().next().unwrap();
        let track2: TrackId = c.ids.fresh();
        c.tracks.insert(
            track2,
            Track {
                name: "t2".into(),
                instrument: inst,
                backing: TrackBacking::Single(ChannelSpec { backend: BackendId(0), midi_channel: 5 }),
                state: Default::default(),
                color: None,
            },
        );
        let pl2: PlacementId = c.ids.fresh();
        c.arrangement.placements.insert(
            pl2,
            crate::arrangement::Placement {
                clip,
                start: MusicalTime::quarters(0),
                bindings: vec![crate::arrangement::PartBinding { part, track: track2, transpose: 0 }],
            },
        );
        assert_eq!(compile(&c).events.len(), 8, "both tracks sound without solo");

        c.tracks.get_mut(&track2).unwrap().state.soloed = true;
        let perf = compile(&c);
        assert_eq!(perf.events.len(), 4, "solo silences the other track");
        assert!(perf.events.iter().all(|e| e.channel == 5));
    }

    #[test]
    fn gain_scales_velocity() {
        let mut c = one_note_comp();
        c.tracks.values_mut().next().unwrap().state.gain = 0.5;
        let perf = compile(&c);
        assert_eq!(perf.events[2].msg, PerfMsg::NoteOn { key: 72, velocity: 40 });
    }

    #[test]
    fn zero_gain_is_silent() {
        let mut c = one_note_comp();
        c.tracks.values_mut().next().unwrap().state.gain = 0.0;
        assert!(compile(&c).events.is_empty());
    }

    /// Add a "pizz." articulation (program 45) to the comp's instrument and
    /// return its id.
    fn add_pizz(c: &mut Composition) -> ArticulationId {
        let pizz: ArticulationId = c.ids.fresh();
        c.instruments.values_mut().next().unwrap().articulations.insert(
            pizz,
            Articulation {
                name: "pizz".into(),
                trigger: ArticulationTrigger::TechniqueText("pizz.".into()),
                midi: MidiArticulation { bank: 0, program: 45 },
            },
        );
        pizz
    }

    #[test]
    fn technique_text_selects_articulation() {
        let mut c = one_note_comp();
        add_pizz(&mut c);
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        part.staff.events.push(crate::staff::StaffEvent {
            onset: MusicalTime::ZERO,
            kind: StaffEventKind::TechniqueText("pizz.".into()),
        });
        let perf = compile(&c);
        assert_eq!(perf.events[0].msg, PerfMsg::Program { bank: 0, program: 45 });
    }

    #[test]
    fn technique_text_applies_from_its_onset() {
        // Text at beat 2 must not affect a note at beat 0.
        let mut c = one_note_comp();
        add_pizz(&mut c);
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        part.staff.events.push(crate::staff::StaffEvent {
            onset: MusicalTime::quarters(2),
            kind: StaffEventKind::TechniqueText("pizz.".into()),
        });
        let perf = compile(&c);
        assert_eq!(perf.events[0].msg, PerfMsg::Program { bank: 0, program: 40 });
    }

    #[test]
    fn program_change_overrides_after_onset() {
        let mut c = one_note_comp();
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        let voice = part.staff.voices.values_mut().next().unwrap();
        let note2_id: NoteId = c.ids.fresh();
        voice.elements.push(Element::Note(Note::single(
            note2_id,
            MusicalTime::quarters(2),
            MusicalDuration::quarters(1),
            Pitch::new(Step::E, 0, 4),
        )));

        let text_id: TextEventId = c.ids.fresh();
        part.staff.events.push(crate::staff::StaffEvent {
            onset: MusicalTime::quarters(2),
            kind: StaffEventKind::ProgramChange {
                target_voice: None,
                bank: 2,
                program: 42,
                label: TextEvent::default_program_label(text_id),
            },
        });

        let perf = compile(&c);
        let prog_events: Vec<(f64, PerfMsg)> = perf
            .events
            .iter()
            .filter(|e| matches!(e.msg, PerfMsg::Program { .. }))
            .map(|e| (e.time, e.msg.clone()))
            .collect();
        
        assert_eq!(prog_events.len(), 2);
        assert_eq!(prog_events[0], (0.0, PerfMsg::Program { bank: 0, program: 40 }));
        assert_eq!(prog_events[1], (1.0, PerfMsg::Program { bank: 2, program: 42 }));
    }

    #[test]
    fn program_change_targets_one_voice() {
        let mut c = one_note_comp();
        let track_id = *c.tracks.keys().next().unwrap();
        let track = c.tracks.get_mut(&track_id).unwrap();
        track.backing = TrackBacking::Vpg(VirtualPolyphonyGroup {
            members: vec![
                VpgMember {
                    channel: ChannelSpec { backend: BackendId(0), midi_channel: 3 },
                    label: "v0".into(),
                    color: Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 },
                    caps: Default::default(),
                },
                VpgMember {
                    channel: ChannelSpec { backend: BackendId(0), midi_channel: 5 },
                    label: "v1".into(),
                    color: Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 },
                    caps: Default::default(),
                },
            ],
        });

        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        part.voice_count = 2;
        let voice1_id: VoiceId = c.ids.fresh();
        part.staff.voices.insert(
            voice1_id,
            Voice {
                index: 1,
                elements: vec![Element::Note(Note::single(
                    c.ids.fresh(),
                    MusicalTime::quarters(0),
                    MusicalDuration::quarters(1),
                    Pitch::new(Step::E, 0, 4),
                ))],
            },
        );

        let text_id: TextEventId = c.ids.fresh();
        part.staff.events.push(crate::staff::StaffEvent {
            onset: MusicalTime::quarters(0),
            kind: StaffEventKind::ProgramChange {
                target_voice: Some(1),
                bank: 2,
                program: 42,
                label: TextEvent::default_program_label(text_id),
            },
        });

        let perf = compile(&c);
        let prog_events: Vec<(u8, PerfMsg)> = perf
            .events
            .iter()
            .filter(|e| matches!(e.msg, PerfMsg::Program { .. }))
            .map(|e| (e.channel, e.msg.clone()))
            .collect();

        assert_eq!(prog_events.len(), 2);
        let chan3_prog = prog_events.iter().find(|(chan, _)| *chan == 3).map(|(_, msg)| msg);
        let chan5_prog = prog_events.iter().find(|(chan, _)| *chan == 5).map(|(_, msg)| msg);
        
        assert_eq!(chan3_prog, Some(&PerfMsg::Program { bank: 0, program: 40 }));
        assert_eq!(chan5_prog, Some(&PerfMsg::Program { bank: 2, program: 42 }));
    }

    #[test]
    fn control_change_emits() {
        let mut c = one_note_comp();
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();

        part.staff.events.push(crate::staff::StaffEvent {
            onset: MusicalTime::quarters(2),
            kind: StaffEventKind::RawMidi {
                target_voice: None,
                msg: MidiMessage::ControlChange { controller: 91, value: 64 },
                label: TextEvent::default_cc_label(c.ids.fresh()),
            },
        });

        let perf = compile(&c);
        let cc_events: Vec<(f64, u8, PerfMsg)> = perf
            .events
            .iter()
            .filter(|e| matches!(e.msg, PerfMsg::ControlChange { .. }))
            .map(|e| (e.time, e.channel, e.msg.clone()))
            .collect();

        assert_eq!(cc_events.len(), 1);
        assert_eq!(
            cc_events[0],
            (1.0, 3, PerfMsg::ControlChange { controller: 91, value: 64 })
        );
    }

    #[test]
    fn control_change_targets_one_voice() {
        let mut c = one_note_comp();
        let track_id = *c.tracks.keys().next().unwrap();
        let track = c.tracks.get_mut(&track_id).unwrap();
        track.backing = TrackBacking::Vpg(VirtualPolyphonyGroup {
            members: vec![
                VpgMember {
                    channel: ChannelSpec { backend: BackendId(0), midi_channel: 3 },
                    label: "v0".into(),
                    color: Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 },
                    caps: Default::default(),
                },
                VpgMember {
                    channel: ChannelSpec { backend: BackendId(0), midi_channel: 5 },
                    label: "v1".into(),
                    color: Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 },
                    caps: Default::default(),
                },
            ],
        });

        {
            let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
            part.voice_count = 2;
            let voice1_id: VoiceId = c.ids.fresh();
            part.staff.voices.insert(
                voice1_id,
                Voice {
                    index: 1,
                    elements: vec![Element::Note(Note::single(
                        c.ids.fresh(),
                        MusicalTime::quarters(0),
                        MusicalDuration::quarters(1),
                        Pitch::new(Step::E, 0, 4),
                    ))],
                },
            );

            // Test Some(1) targeting only the second voice (channel 5)
            let text_id1: TextEventId = c.ids.fresh();
            part.staff.events.push(crate::staff::StaffEvent {
                onset: MusicalTime::quarters(0),
                kind: StaffEventKind::RawMidi {
                    target_voice: Some(1),
                    msg: MidiMessage::ControlChange { controller: 91, value: 64 },
                    label: TextEvent::default_cc_label(text_id1),
                },
            });
        }

        let perf = compile(&c);
        let cc_events: Vec<(u8, PerfMsg)> = perf
            .events
            .iter()
            .filter(|e| matches!(e.msg, PerfMsg::ControlChange { .. }))
            .map(|e| (e.channel, e.msg.clone()))
            .collect();

        assert_eq!(cc_events.len(), 1);
        assert_eq!(cc_events[0], (5, PerfMsg::ControlChange { controller: 91, value: 64 }));

        // Test None targeting all voices (channels 3 and 5)
        {
            let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
            part.staff.events.clear();
            let text_id2: TextEventId = c.ids.fresh();
            part.staff.events.push(crate::staff::StaffEvent {
                onset: MusicalTime::quarters(0),
                kind: StaffEventKind::RawMidi {
                    target_voice: None,
                    msg: MidiMessage::ControlChange { controller: 91, value: 64 },
                    label: TextEvent::default_cc_label(text_id2),
                },
            });
        }

        let perf = compile(&c);
        let mut cc_events2: Vec<(u8, PerfMsg)> = perf
            .events
            .iter()
            .filter(|e| matches!(e.msg, PerfMsg::ControlChange { .. }))
            .map(|e| (e.channel, e.msg.clone()))
            .collect();
        cc_events2.sort_by_key(|(chan, _)| *chan);

        assert_eq!(cc_events2.len(), 2);
        assert_eq!(cc_events2[0], (3, PerfMsg::ControlChange { controller: 91, value: 64 }));
        assert_eq!(cc_events2[1], (5, PerfMsg::ControlChange { controller: 91, value: 64 }));
    }

    #[test]
    fn per_note_articulation_beats_technique_text() {
        let mut c = one_note_comp();
        add_pizz(&mut c);
        let arco = *c.instruments.values().next().unwrap().articulations.keys().next().unwrap();
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        part.staff.events.push(crate::staff::StaffEvent {
            onset: MusicalTime::ZERO,
            kind: StaffEventKind::TechniqueText("pizz.".into()),
        });
        for v in part.staff.voices.values_mut() {
            for e in &mut v.elements {
                if let Element::Note(n) = e {
                    n.articulation = Some(arco);
                }
            }
        }
        let perf = compile(&c);
        assert_eq!(perf.events[0].msg, PerfMsg::Program { bank: 0, program: 40 });
    }

    #[test]
    fn staccato_halves_the_sounded_duration() {
        let mut c = one_note_comp();
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        for v in part.staff.voices.values_mut() {
            for e in &mut v.elements {
                if let Element::Note(n) = e {
                    n.markings.push(Marking::Staccato);
                }
            }
        }
        let perf = compile(&c);
        // NoteOn at t=0, NoteOff at t=0.25 (which is half of the original 0.5s duration)
        let note_on = perf.events.iter().find(|e| matches!(e.msg, PerfMsg::NoteOn { .. })).unwrap();
        let note_off = perf.events.iter().find(|e| matches!(e.msg, PerfMsg::NoteOff { .. })).unwrap();
        assert_eq!(note_on.time, 0.0);
        assert_eq!(note_off.time, 0.25);
    }

    #[test]
    fn accent_and_marcato_raise_velocity() {
        let mut c = one_note_comp();
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        // Add one note with Accent and one with Marcato to test both
        let v = part.staff.voices.values_mut().next().unwrap();
        v.elements = vec![
            Element::Note({
                let mut n = Note::single(NoteId(10), MusicalTime::quarters(0), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
                n.markings.push(Marking::Accent);
                n
            }),
            Element::Note({
                let mut n = Note::single(NoteId(11), MusicalTime::quarters(2), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
                n.markings.push(Marking::Marcato);
                n
            }),
        ];
        let perf = compile(&c);
        let velocities: Vec<u8> = perf.events.iter().filter_map(|e| match e.msg {
            PerfMsg::NoteOn { velocity, .. } => Some(velocity),
            _ => None,
        }).collect();
        // Default mf dynamic is 80.
        // Accent note: 80 + 15 = 95.
        // Marcato note: 80 + 25 = 105.
        assert_eq!(velocities, vec![95, 105]);
    }

    #[test]
    fn bend_scaling_fits_24_semitones() {
        assert_eq!(bend_of(2400), 8191);
        assert_eq!(bend_of(-2400), -8191);
        assert_eq!(bend_of(2500), 8191);
        assert_eq!(bend_of(-2500), -8191);
        assert_eq!(bend_of(100), 341);
        assert_eq!(bend_of(50), 171);
        assert_eq!(bend_of(1200), 4096);
    }

    #[test]
    fn trill_expansion_cases() {
        let tempo = TempoMap::default(); // 120 bpm
        let program = MidiArticulation { bank: 0, program: 0 };

        // Case 1: C4 in C major (fifths = 0)
        let mut note1 = Note::single(
            NoteId(1),
            MusicalTime::quarters(0),
            MusicalDuration::quarters(1),
            Pitch::new(Step::C, 0, 4), // C4 (midi 60)
        );
        note1.markings.push(Marking::Trill);

        let mut out1 = Vec::new();
        lower_note(&mut out1, &note1, 0, 0, program, 1.0, MusicalTime::quarters(0), &tempo, None, KeySignature { fifths: 0 }, None);

        // 2 setup events (Program, PitchBend) + 16 NoteOn/NoteOff events (8 segments) = 18 total
        assert_eq!(out1.len(), 18);

        // Check program and bend
        assert!(matches!(out1[0].msg, PerfMsg::Program { .. }));
        assert!(matches!(out1[1].msg, PerfMsg::PitchBend { .. }));

        // Check alternate keys and times
        let mut last_off = 0.0;
        for i in 0..8 {
            let on_idx = 2 + i * 2;
            let off_idx = on_idx + 1;

            let expected_key = if i % 2 == 1 { 62 } else { 60 };
            let expected_on = i as f64 * 0.0625;
            let expected_off = (i + 1) as f64 * 0.0625;

            match &out1[on_idx].msg {
                PerfMsg::NoteOn { key, velocity } => {
                    assert_eq!(*key, expected_key);
                    assert_eq!(*velocity, 80); // default velocity
                }
                other => panic!("expected NoteOn, got {:?}", other),
            }
            assert_eq!(out1[on_idx].time, expected_on);

            match &out1[off_idx].msg {
                PerfMsg::NoteOff { key } => {
                    assert_eq!(*key, expected_key);
                }
                other => panic!("expected NoteOff, got {:?}", other),
            }
            assert_eq!(out1[off_idx].time, expected_off);

            // Contiguous times check
            if i > 0 {
                assert_eq!(out1[on_idx].time, last_off);
            }
            last_off = out1[off_idx].time;
        }

        // Case 2: F#4 in G major (fifths = 1)
        let mut note2 = Note::single(
            NoteId(2),
            MusicalTime::quarters(0),
            MusicalDuration::quarters(1),
            Pitch::new(Step::F, 1, 4), // F#4 (midi 66)
        );
        note2.markings.push(Marking::Trill);

        let mut out2 = Vec::new();
        lower_note(&mut out2, &note2, 0, 0, program, 1.0, MusicalTime::quarters(0), &tempo, None, KeySignature { fifths: 1 }, None);

        assert_eq!(out2.len(), 18);
        for i in 0..8 {
            let on_idx = 2 + i * 2;
            let expected_key = if i % 2 == 1 { 67 } else { 66 };
            match &out2[on_idx].msg {
                PerfMsg::NoteOn { key, .. } => {
                    assert_eq!(*key, expected_key);
                }
                other => panic!("expected NoteOn, got {:?}", other),
            }
        }
    }

    #[test]
    fn glissando_compile_ramp() {
        let mut c = one_note_comp();
        let part = c.clips.values_mut().next().unwrap().parts.values_mut().next().unwrap();
        let v = part.staff.voices.values_mut().next().unwrap();

        // Note 1: C4 (midi 60) glissando to next
        let mut n1 = Note::single(NoteId(10), MusicalTime::quarters(0), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
        n1.gliss_to_next = true;

        // Note 2: C5 (midi 72)
        let n2 = Note::single(NoteId(11), MusicalTime::quarters(1), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 5));

        v.elements = vec![Element::Note(n1), Element::Note(n2)];

        let perf = compile(&c);

        let bends: Vec<(f64, i16)> = perf
            .events
            .iter()
            .filter_map(|e| match e.msg {
                PerfMsg::PitchBend { value } => Some((e.time, value)),
                _ => None,
            })
            .collect();

        assert_eq!(bends.len(), 18);
        assert_eq!(bends[0], (0.0, 0));

        let mut last_val = bends[0].1;
        for i in 1..=16 {
            let (t, val) = bends[i];
            let expected_time = i as f64 * 0.03125;
            assert!((t - expected_time).abs() < 1e-4);
            assert!(val >= last_val, "Ramp must be monotonic: val={} last_val={}", val, last_val);
            last_val = val;
        }

        assert_eq!(bends[16].1, 4096);
        assert_eq!(bends[17], (0.5, 0));
    }

    #[test]
    fn merge_tied_carries_gliss() {
        let mut n0 = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
        n0.tie_to_next = true;

        let mut n1 = Note::single(NoteId(2), MusicalTime::quarters(1), MusicalDuration::quarters(1), Pitch::new(Step::C, 0, 4));
        n1.gliss_to_next = true;

        let merged = merge_tied(&[Element::Note(n0), Element::Note(n1)]);
        assert_eq!(merged.len(), 1, "tied pair merges to one note");
        assert_eq!(merged[0].duration, MusicalDuration::quarters(2));
        assert!(merged[0].gliss_to_next, "gliss_to_next flag is carried forward");
    }
}
