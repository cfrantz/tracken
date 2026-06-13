//! The audio engine: opens a cpal output stream, owns the realtime [`Player`],
//! and exposes transport + live-input + performance-swap controls to the UI.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rtrb::{Producer, RingBuffer};
use tracken_core::{PerfMsg, Performance};

use crate::backend::SoundFontBackend;
use crate::player::{LiveEvent, Player, Shared};

const MAX_BUFFER_FRAMES: usize = 16384;

pub struct Engine {
    shared: Arc<Shared>,
    live: Producer<LiveEvent>,
    sample_rate: f64,
    _stream: cpal::Stream,
}

impl Engine {
    /// Open the default output device and start the audio thread with `performance`
    /// loaded (paused) and `soundfont` as the v1 backend.
    pub fn new(performance: Performance, soundfont: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or("no default output device")?;
        let config = device.default_output_config()?;
        let sample_rate = config.sample_rate().0 as f64;
        let channels = config.channels() as usize;

        let backend = SoundFontBackend::new(soundfont, sample_rate as u32)?;
        let shared = Shared::new(performance);
        let (producer, consumer) = RingBuffer::<LiveEvent>::new(1024);
        let mut player = Player::new(
            Box::new(backend),
            shared.clone(),
            consumer,
            sample_rate,
            channels,
            MAX_BUFFER_FRAMES,
        );

        let err_fn = |e| eprintln!("audio stream error: {e}");
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(
                &config.into(),
                move |data: &mut [f32], _| player.process(data),
                err_fn,
                None,
            )?,
            other => return Err(format!("unsupported sample format: {other:?}").into()),
        };
        stream.play()?;

        Ok(Engine { shared, live: producer, sample_rate, _stream: stream })
    }

    /// Rewind to the start and begin playback.
    pub fn play_from_start(&self) {
        self.shared.rewind.store(true, Ordering::Release);
        self.shared.playing.store(true, Ordering::Release);
    }

    pub fn stop(&self) {
        self.shared.playing.store(false, Ordering::Release);
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Acquire)
    }

    /// Current playhead in seconds (for the UI).
    pub fn playhead_seconds(&self) -> f64 {
        self.shared.playhead_frames.load(Ordering::Acquire) as f64 / self.sample_rate
    }

    /// Swap in a freshly compiled performance (after an edit). Lock-free.
    pub fn set_performance(&self, performance: Performance) {
        self.shared.perf.store(Arc::new(performance));
    }

    /// Audition an event immediately (note entry / live input).
    pub fn send_live(&mut self, channel: u8, msg: PerfMsg) {
        let _ = self.live.push(LiveEvent { channel, msg });
    }
}
