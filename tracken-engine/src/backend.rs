//! The `Backend` trait and its v1 rustysynth (SoundFont) implementation.

use std::path::Path;
use std::sync::Arc;

use tracken_core::perf::BEND_RANGE_SEMITONES;
use tracken_core::PerfMsg;

/// A playback destination driven from the audio thread. v1 = SoundFont; future
/// chip emulators (2A03/SID) and a MIDI-out sink implement the same trait.
pub trait Backend: Send {
    /// Apply one event on `channel`.
    fn handle(&mut self, channel: u8, msg: &PerfMsg);
    /// Render `left.len()` frames into the (equal-length) L/R buffers.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);
    /// Silence everything (used on rewind / performance swap to avoid hung notes).
    fn all_notes_off(&mut self);
}

/// A preset (bank + program + name) listed from a SoundFont, for UI pickers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetInfo {
    pub name: String,
    pub bank: u16,
    pub program: u8,
}

/// List the presets a SoundFont file offers (sorted by bank, then program) —
/// feeds the instrument editor's program picker. Playback parses its own copy.
pub fn soundfont_presets(path: &Path) -> Result<Vec<PresetInfo>, Box<dyn std::error::Error>> {
    let mut file = std::fs::File::open(path)?;
    let sf = rustysynth::SoundFont::new(&mut file)?;
    let mut out: Vec<PresetInfo> = sf
        .get_presets()
        .iter()
        .map(|p| PresetInfo {
            name: p.get_name().to_string(),
            bank: p.get_bank_number().clamp(0, u16::MAX as i32) as u16,
            program: p.get_patch_number().clamp(0, 127) as u8,
        })
        .collect();
    out.sort_by_key(|p| (p.bank, p.program));
    Ok(out)
}

pub struct SoundFontBackend {
    synth: rustysynth::Synthesizer,
}

impl SoundFontBackend {
    pub fn new(soundfont: &Path, sample_rate: u32) -> Result<Self, Box<dyn std::error::Error>> {
        let mut file = std::fs::File::open(soundfont)?;
        let sf = Arc::new(rustysynth::SoundFont::new(&mut file)?);
        let settings = rustysynth::SynthesizerSettings::new(sample_rate as i32);
        let mut synth = rustysynth::Synthesizer::new(&sf, &settings)?;
        for ch in 0..16 {
            synth.process_midi_message(ch, 0xB0, 101, 0); // RPN MSB: pitch bend range
            synth.process_midi_message(ch, 0xB0, 100, 0); // RPN LSB: pitch bend range
            synth.process_midi_message(ch, 0xB0, 6, BEND_RANGE_SEMITONES); // range in semitones
            synth.process_midi_message(ch, 0xB0, 38, 0);
            synth.process_midi_message(ch, 0xB0, 101, 127); // RPN MSB null
            synth.process_midi_message(ch, 0xB0, 100, 127); // RPN LSB null
        }
        Ok(SoundFontBackend { synth })
    }
}

impl Backend for SoundFontBackend {
    fn handle(&mut self, channel: u8, msg: &PerfMsg) {
        let ch = channel as i32;
        match *msg {
            PerfMsg::NoteOn { key, velocity } => {
                self.synth.note_on(ch, key as i32, velocity as i32)
            }
            PerfMsg::NoteOff { key } => self.synth.note_off(ch, key as i32),
            PerfMsg::Program { bank, program } => {
                // Bank select (MSB/LSB) then program change.
                self.synth.process_midi_message(ch, 0xB0, 0x00, (bank >> 7) as i32 & 0x7F);
                self.synth.process_midi_message(ch, 0xB0, 0x20, bank as i32 & 0x7F);
                self.synth.process_midi_message(ch, 0xC0, program as i32, 0);
            }
            PerfMsg::PitchBend { value } => {
                let v = (value as i32 + 8192).clamp(0, 16383);
                self.synth.process_midi_message(ch, 0xE0, v & 0x7F, (v >> 7) & 0x7F);
            }
            PerfMsg::ControlChange { controller, value } => {
                self.synth.process_midi_message(ch, 0xB0, controller as i32, value as i32)
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.synth.render(left, right);
    }

    fn all_notes_off(&mut self) {
        for ch in 0..16 {
            self.synth.process_midi_message(ch, 0xB0, 123, 0); // CC123 All Notes Off
            self.synth.process_midi_message(ch, 0xE0, 0, 64); // pitch bend center
            self.synth.process_midi_message(ch, 0xB0, 101, 0); // RPN MSB: pitch bend range
            self.synth.process_midi_message(ch, 0xB0, 100, 0); // RPN LSB: pitch bend range
            self.synth.process_midi_message(ch, 0xB0, 6, BEND_RANGE_SEMITONES); // range in semitones
            self.synth.process_midi_message(ch, 0xB0, 38, 0);
            self.synth.process_midi_message(ch, 0xB0, 101, 127); // RPN MSB null
            self.synth.process_midi_message(ch, 0xB0, 100, 127); // RPN LSB null
        }
    }
}
