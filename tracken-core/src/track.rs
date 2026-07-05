//! Tracks (arranger lanes / playback destinations), their backing, and VPGs.

use serde::{Deserialize, Serialize};

use crate::ids::{BackendId, InstrumentId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    pub instrument: InstrumentId,
    pub backing: TrackBacking,
    #[serde(default)]
    pub state: TrackState,
    /// Notation color for non-VPG tracks. `None` falls back to the default
    /// palette; ignored for VPG tracks (whose members carry per-voice colors).
    #[serde(default)]
    pub color: Option<Color>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TrackBacking {
    /// A naturally polyphonic destination (e.g. a SoundFont channel) or a plain
    /// monophonic line.
    Single(ChannelSpec),
    /// A pool of monophonic member channels (voice i -> member i).
    Vpg(VirtualPolyphonyGroup),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VirtualPolyphonyGroup {
    pub members: Vec<VpgMember>,
}

impl VirtualPolyphonyGroup {
    pub fn voice_count(&self) -> u8 {
        self.members.len() as u8
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VpgMember {
    pub channel: ChannelSpec,
    pub label: String,
    /// The voice color shown in the notation editor.
    pub color: Color,
    #[serde(default)]
    pub caps: ChannelCaps,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSpec {
    pub backend: BackendId,
    pub midi_channel: u8,
}

/// Channel capabilities (mainly for chip backends; permissive for MIDI).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelCaps {
    pub pitched: bool,
}

impl Default for ChannelCaps {
    fn default() -> Self {
        ChannelCaps { pitched: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackState {
    pub muted: bool,
    pub soloed: bool,
    pub gain: f32,
    pub pan: f32,
}

impl Default for TrackState {
    fn default() -> Self {
        TrackState { muted: false, soloed: false, gain: 1.0, pan: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Color { r, g, b, a: 1.0 }
    }
}
