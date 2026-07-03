//! The sequencer that runs inside the cpal callback.
//!
//! Reads an immutable `Arc<Performance>` (swapped in via `arc_swap`), dispatches
//! events to the [`Backend`] sample-accurately within each buffer, and writes the
//! playhead back for the UI. Transport state and live input arrive lock-free.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use arc_swap::ArcSwap;
use rtrb::Consumer;
use tracken_core::{PerfMsg, Performance};

use crate::backend::Backend;

/// A note/control to audition immediately (note entry, QWERTY/MIDI input).
pub struct LiveEvent {
    pub channel: u8,
    pub msg: PerfMsg,
}

/// Sentinel for `Shared::seek_frames`: no seek requested.
pub const NO_SEEK: u64 = u64::MAX;

/// State shared between the UI thread and the audio callback.
pub struct Shared {
    pub playing: AtomicBool,
    /// Target frame to jump to (`NO_SEEK` when idle); rewind is a seek to 0.
    pub seek_frames: AtomicU64,
    pub playhead_frames: AtomicU64,
    pub perf: ArcSwap<Performance>,
}

impl Shared {
    pub fn new(perf: Performance) -> Arc<Self> {
        Arc::new(Shared {
            playing: AtomicBool::new(false),
            seek_frames: AtomicU64::new(NO_SEEK),
            playhead_frames: AtomicU64::new(0),
            perf: ArcSwap::from_pointee(perf),
        })
    }
}

pub struct Player {
    backend: Box<dyn Backend>,
    shared: Arc<Shared>,
    live: Consumer<LiveEvent>,
    sample_rate: f64,
    channels: usize,
    cur_perf: Arc<Performance>,
    cursor: usize,
    frame: u64,
    resync: bool,
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
}

impl Player {
    pub fn new(
        backend: Box<dyn Backend>,
        shared: Arc<Shared>,
        live: Consumer<LiveEvent>,
        sample_rate: f64,
        channels: usize,
        max_frames: usize,
    ) -> Self {
        let cur_perf = shared.perf.load_full();
        Player {
            backend,
            shared,
            live,
            sample_rate,
            channels,
            cur_perf,
            cursor: 0,
            frame: 0,
            resync: true,
            scratch_l: vec![0.0; max_frames],
            scratch_r: vec![0.0; max_frames],
        }
    }

    pub fn process(&mut self, data: &mut [f32]) {
        let frames = data.len() / self.channels;
        let sr = self.sample_rate;

        // Live input: audition immediately, ahead of sequenced events.
        while let Ok(ev) = self.live.pop() {
            self.backend.handle(ev.channel, &ev.msg);
        }

        // Pick up a swapped-in performance (recompile) without hanging notes.
        let perf = self.shared.perf.load_full();
        if !Arc::ptr_eq(&perf, &self.cur_perf) {
            self.cur_perf = perf;
            self.backend.all_notes_off();
            self.resync = true;
        }
        // Jump the playhead. Notes sounding across the seek are cut; a note
        // whose onset precedes the target is skipped entirely (its Program /
        // PitchBend / NoteOn all live before the target). Every note carries
        // its own Program event, so no state replay is needed.
        let seek = self.shared.seek_frames.swap(NO_SEEK, Ordering::AcqRel);
        if seek != NO_SEEK {
            self.frame = seek;
            self.backend.all_notes_off();
            self.resync = true;
        }
        let playing = self.shared.playing.load(Ordering::Acquire);
        if self.resync {
            self.cursor = self
                .cur_perf
                .events
                .partition_point(|e| e.time * sr < self.frame as f64);
            self.resync = false;
        }

        let mut done = 0usize;
        while done < frames {
            let next_ev_frame = if playing {
                self.cur_perf
                    .events
                    .get(self.cursor)
                    .map(|e| (e.time * sr).round() as u64)
            } else {
                None
            };
            let cur_abs = self.frame + done as u64;
            match next_ev_frame {
                Some(ef) if ef <= cur_abs => {
                    let e = self.cur_perf.events[self.cursor];
                    self.backend.handle(e.channel, &e.msg);
                    self.cursor += 1;
                }
                Some(ef) => {
                    let until = (ef - self.frame).min(frames as u64) as usize;
                    let n = until - done;
                    render_chunk(self.backend.as_mut(), &mut self.scratch_l, &mut self.scratch_r, data, done, n, self.channels);
                    done += n;
                }
                None => {
                    let n = frames - done;
                    render_chunk(self.backend.as_mut(), &mut self.scratch_l, &mut self.scratch_r, data, done, n, self.channels);
                    done += n;
                }
            }
        }

        if playing {
            self.frame += frames as u64;
        }
        self.shared.playhead_frames.store(self.frame, Ordering::Release);

        // Auto-stop a short tail after the last event.
        if playing
            && self.cursor >= self.cur_perf.events.len()
            && self.frame as f64 / sr > self.cur_perf.end + 0.5
        {
            self.shared.playing.store(false, Ordering::Release);
        }
    }
}

fn render_chunk(
    backend: &mut dyn Backend,
    sl: &mut [f32],
    sr: &mut [f32],
    data: &mut [f32],
    done: usize,
    n: usize,
    channels: usize,
) {
    if n == 0 {
        return;
    }
    backend.render(&mut sl[..n], &mut sr[..n]);
    for i in 0..n {
        let base = (done + i) * channels;
        data[base] = sl[i];
        if channels > 1 {
            data[base + 1] = sr[i];
        }
        for c in 2..channels {
            data[base + c] = 0.0;
        }
    }
}
