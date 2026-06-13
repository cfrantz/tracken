//! Phase 0 — Spike A: prove `rustysynth` can render inside the cpal audio callback,
//! and instrument a **steady-state allocation check** to confirm it's RT-safe.
//!
//! A process-wide counting allocator records every allocation. The audio callback
//! samples the counter around `synth.render()`; if the count moves after warmup,
//! synthesis is allocating on the audio thread (an RT-safety violation) and we set
//! a flag the main thread reports. Scratch buffers are preallocated so the spike's
//! own callback does not allocate.
//!
//! Run: place a SoundFont at `assets/*.sf2`, then `cargo run -p tracken-engine --example spike_tone`.
//! With no SoundFont it falls back to a sine so the cpal path is still exercised.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

// ---- counting global allocator -------------------------------------------------
struct CountingAlloc;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// flag set by the audio thread when render() allocated after warmup
static ALLOC_IN_CALLBACK: AtomicBool = AtomicBool::new(false);

const MAX_FRAMES: usize = 8192;

fn find_soundfont() -> Option<std::path::PathBuf> {
    let dir = std::path::Path::new("assets");
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let p = e.path();
        (p.extension().and_then(|s| s.to_str()) == Some("sf2")).then_some(p)
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("no default output device")?;
    let config = device.default_output_config()?;
    let sample_rate = config.sample_rate().0;
    let channels = config.channels() as usize;
    println!("output: {} Hz, {} ch", sample_rate, channels);

    // preallocated scratch (no allocation in the callback)
    let mut left = vec![0.0f32; MAX_FRAMES];
    let mut right = vec![0.0f32; MAX_FRAMES];

    let mut synth = match find_soundfont() {
        Some(path) => {
            println!("loading SoundFont: {}", path.display());
            let mut file = std::fs::File::open(&path)?;
            let sf = Arc::new(rustysynth::SoundFont::new(&mut file)?);
            let settings = rustysynth::SynthesizerSettings::new(sample_rate as i32);
            let mut s = rustysynth::Synthesizer::new(&sf, &settings)?;
            // a C-major chord to exercise polyphony
            for key in [60, 64, 67] {
                s.note_on(0, key, 100);
            }
            Some(s)
        }
        None => {
            println!("no assets/*.sf2 found — falling back to a 440 Hz sine");
            None
        }
    };

    let mut warmup: u32 = 0; // skip first few buffers (lazy init is allowed there)
    let mut phase = 0.0f32;
    let phase_inc = 440.0 * std::f32::consts::TAU / sample_rate as f32;

    let stream = device.build_output_stream(
        &config.into(),
        move |data: &mut [f32], _| {
            let frames = (data.len() / channels).min(MAX_FRAMES);

            if let Some(synth) = synth.as_mut() {
                let before = ALLOCS.load(Ordering::Relaxed);
                synth.render(&mut left[..frames], &mut right[..frames]);
                let after = ALLOCS.load(Ordering::Relaxed);
                if warmup > 4 && after != before {
                    ALLOC_IN_CALLBACK.store(true, Ordering::Relaxed);
                }
                for (i, frame) in data.chunks_mut(channels).enumerate().take(frames) {
                    let l = left[i];
                    let r = right[i];
                    for (ch, s) in frame.iter_mut().enumerate() {
                        *s = if ch == 0 { l } else { r };
                    }
                }
            } else {
                for frame in data.chunks_mut(channels) {
                    phase += phase_inc;
                    if phase > std::f32::consts::TAU {
                        phase -= std::f32::consts::TAU;
                    }
                    let v = phase.sin() * 0.2;
                    for s in frame.iter_mut() {
                        *s = v;
                    }
                }
            }
            warmup = warmup.saturating_add(1);
        },
        |err| eprintln!("stream error: {err}"),
        None,
    )?;

    stream.play()?;
    println!("playing for 3s...");
    std::thread::sleep(std::time::Duration::from_secs(3));

    if ALLOC_IN_CALLBACK.load(Ordering::Relaxed) {
        println!("RESULT: ⚠ synth.render() ALLOCATED on the audio thread (RT-safety concern)");
    } else {
        println!("RESULT: ✓ no allocation observed in render() after warmup");
    }
    Ok(())
}
