//! `tracken-app` — the imgui shell: notation editor, fragment arranger, input,
//! preferences, file dialogs. Phase 3b renders a clip as notation.

use std::collections::HashMap;
use std::time::Instant;

use glow::HasContext;
use glutin::surface::GlSurface;
use imgui_glow_renderer::AutoRenderer;
use imgui_winit_support::{HiDpiMode, WinitPlatform};
use tracken_core::FontMetrics;
use winit::event::{Event, WindowEvent};

mod app;
mod docking;
mod notation;
mod platform;

/// Font Awesome 5 (free) icon codepoints for UI toolbar / command icons.
/// Only the glyphs listed in `FA_RANGE` below are rasterized into the atlas.
#[allow(dead_code)]
mod font_awesome_5;

/// Pixels per staff space (notation zoom). Fixed for now.
const STAFF_SPACE: f32 = 12.0;

fn main() {
    let (event_loop, window, surface, context) = platform::create_window("Tracken");

    let mut imgui_context = imgui::Context::create();
    imgui_context.io_mut().config_flags |= imgui::ConfigFlags::DOCKING_ENABLE;
    // Persist window/panel layout across runs (imgui.ini in the user config
    // dir, e.g. ~/.config/tracken/); fall back to the working directory.
    let ini_path = directories::ProjectDirs::from("", "", "tracken")
        .map(|d| {
            let dir = d.config_dir();
            let _ = std::fs::create_dir_all(dir);
            dir.join("imgui.ini")
        })
        .unwrap_or_else(|| std::path::PathBuf::from("imgui.ini"));
    imgui_context.set_ini_filename(Some(ini_path));
    let mut platform = WinitPlatform::new(&mut imgui_context);
    platform.attach_window(imgui_context.io_mut(), &window, HiDpiMode::Rounded);
    let hidpi = platform.hidpi_factor() as f32;

    // DPI scaling: enlarge widget metrics, rasterize fonts at physical size, and
    // scale glyphs back to logical units so the UI is crisp and correctly sized.
    imgui_context.style_mut().scale_all_sizes(hidpi);

    // UI font (DPI-scaled) with Font Awesome merged in for icon buttons, then
    // Leland sized for the chosen staff space (font bytes kept alive for the
    // whole run so the atlas references stay valid).
    let fa_bytes =
        std::fs::read("assets/fontawesome-webfont.ttf").expect("assets/fontawesome-webfont.ttf present");
    // Transport block (step/fast backward/forward, backward, play, pause,
    // stop, forward, eject), the "bars" drag grip, and the follow-playback
    // location arrow.
    static FA_RANGE: [u32; 7] = [0xf048, 0xf052, 0xf0c9, 0xf0c9, 0xf124, 0xf124, 0];
    imgui_context.fonts().add_font(&[
        imgui::FontSource::DefaultFontData {
            config: Some(imgui::FontConfig { size_pixels: 13.0 * hidpi, ..Default::default() }),
        },
        imgui::FontSource::TtfData {
            data: &fa_bytes,
            size_pixels: 13.0 * hidpi,
            config: Some(imgui::FontConfig {
                glyph_ranges: imgui::FontGlyphRanges::from_slice(&FA_RANGE),
                ..Default::default()
            }),
        },
    ]);
    let leland_bytes = std::fs::read("assets/Leland.otf").expect("assets/Leland.otf present");
    let mut ranges: Vec<u32> = vec![0x20, 0x7E];
    for g in tracken_core::smufl::Glyph::ALL {
        let cp = g.codepoint() as u32;
        ranges.push(cp);
        ranges.push(cp);
    }
    ranges.push(0);
    // FontGlyphRanges::from_slice needs a 'static slice; leak the one-time table.
    let ranges: &'static [u32] = ranges.leak();
    let leland = imgui_context.fonts().add_font(&[imgui::FontSource::TtfData {
        data: &leland_bytes,
        size_pixels: STAFF_SPACE * notation::SIZE_PER_SPACE * hidpi,
        config: Some(imgui::FontConfig {
            glyph_ranges: imgui::FontGlyphRanges::from_slice(ranges),
            ..Default::default()
        }),
    }]);
    imgui_context.io_mut().font_global_scale = 1.0 / hidpi;

    let gl = platform::glow_context(&context);
    let mut renderer = AutoRenderer::new(gl, &mut imgui_context).expect("failed to create renderer");

    let gl_ref = renderer.gl_context();
    let mut duration_textures = HashMap::new();
    for (label, filename) in [
        ("whole", "duration_whole.png"),
        ("half", "duration_half.png"),
        ("quarter", "duration_quarter.png"),
        ("eighth", "duration_eighth.png"),
        ("16th", "duration_16th.png"),
        ("32nd", "duration_32nd.png"),
        ("64th", "duration_64th.png"),
    ] {
        let path = format!("assets/{}", filename);
        match load_texture(gl_ref, &path) {
            Ok(tex_id) => {
                duration_textures.insert(label.to_string(), tex_id);
            }
            Err(e) => {
                eprintln!("Warning: failed to load duration texture {}: {}", path, e);
            }
        }
    }

    let metrics = std::fs::read_to_string("assets/Leland.json")
        .ok()
        .map(|j| FontMetrics::from_smufl_json(&j))
        .unwrap_or_default();
    let mut app = app::App::new(
        leland,
        STAFF_SPACE,
        metrics,
        std::path::Path::new("assets/GeneralUser_LV2.sf2"),
        duration_textures,
    );

    let mut last_frame = Instant::now();

    #[allow(deprecated)]
    event_loop
        .run(move |event, window_target| match event {
            Event::NewEvents(_) => {
                let now = Instant::now();
                imgui_context.io_mut().update_delta_time(now - last_frame);
                last_frame = now;
            }
            Event::AboutToWait => {
                platform.prepare_frame(imgui_context.io_mut(), &window).unwrap();
                window.request_redraw();
            }
            Event::WindowEvent { event: WindowEvent::RedrawRequested, .. } => {
                unsafe {
                    let gl = renderer.gl_context();
                    gl.clear_color(0.10, 0.10, 0.12, 1.0);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                }
                let ui = imgui_context.new_frame();
                app.frame(ui);
                platform.prepare_render(ui, &window);
                let draw_data = imgui_context.render();
                renderer.render(draw_data).expect("render failed");
                surface.swap_buffers(&context).expect("swap failed");
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => window_target.exit(),
            event => {
                // Resize the GL surface AND let imgui update its display size, so it
                // doesn't keep drawing/clipping to the previous window size.
                if let Event::WindowEvent { event: WindowEvent::Resized(size), .. } = &event {
                    if let (Some(w), Some(h)) =
                        (std::num::NonZeroU32::new(size.width), std::num::NonZeroU32::new(size.height))
                    {
                        surface.resize(&context, w, h);
                    }
                }
                platform.handle_event(imgui_context.io_mut(), &window, &event);
            }
        })
        .unwrap();
}

fn load_texture(gl: &glow::Context, path: &str) -> Result<imgui::TextureId, String> {
    let img = image::open(path)
        .map_err(|e| format!("Failed to open {path}: {e}"))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    let data = img.into_raw();
    unsafe {
        let tex = gl.create_texture().map_err(|e| format!("GL texture creation failed: {e}"))?;
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA as i32,
            width as i32,
            height as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            Some(&data),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);
        let raw_id: u32 = std::mem::transmute(tex);
        Ok(imgui::TextureId::new(raw_id as usize))
    }
}
