//! Phase 0 — Spike B: bring up an imgui-rs window (winit 0.30 + glutin + glow) and
//! render SMuFL notation glyphs from the Leland font via the draw list. Confirms the
//! pragmatic-engraving approach (manual staff lines + glyph placement) is viable.
//!
//! Run: place `assets/Leland.otf` (SMuFL), then
//!   `cargo run -p tracken-app --example spike_imgui`
//! Without the font it still opens the window and prints guidance.

use std::num::NonZeroU32;
use std::time::Instant;

use glow::HasContext;
use glutin::{
    config::ConfigTemplateBuilder,
    context::{ContextAttributesBuilder, NotCurrentGlContext, PossiblyCurrentContext},
    display::{GetGlDisplay, GlDisplay},
    surface::{GlSurface, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface},
};
use imgui_glow_renderer::AutoRenderer;
use imgui_winit_support::{HiDpiMode, WinitPlatform};
use raw_window_handle::HasWindowHandle;
use winit::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::EventLoop,
    window::{Window, WindowAttributes},
};

// SMuFL codepoints (Private Use Area) we want from Leland.
const SMUFL_G_CLEF: char = '\u{E050}';
const SMUFL_NOTEHEAD_BLACK: char = '\u{E0A4}';

// SMuFL/imgui scaling, derived from Leland.otf (unitsPerEm=1000, hhea ascender/
// descender = +/-2012, span 4024). imgui scales a font so its (ascent-descent)
// span fills `size_pixels`; SMuFL coordinates are in staff spaces (em = 4 spaces).
// So to make one staff space = `STAFF_SPACE` logical px:
//   size_pixels = STAFF_SPACE * 4*span/upm  (= * 16.096)
//   baseline (glyph origin y=0) sits `STAFF_SPACE * 4*ascender/upm` (= * 8.048)
//   below the top-left point that `add_text` positions.
// Phase 3's layout engine reads these from the font + Leland.json generically.
const SIZE_PER_SPACE: f32 = 16.096;
const ASCENT_PER_SPACE: f32 = 8.048;
const STAFF_SPACE: f32 = 12.0; // logical px between adjacent staff lines

fn create_window(title: &str) -> (EventLoop<()>, Window, Surface<WindowSurface>, PossiblyCurrentContext) {
    let event_loop = EventLoop::new().unwrap();
    let window_attributes = WindowAttributes::default()
        .with_title(title)
        .with_inner_size(LogicalSize::new(1024, 768));
    let (window, cfg) = glutin_winit::DisplayBuilder::new()
        .with_window_attributes(Some(window_attributes))
        .build(&event_loop, ConfigTemplateBuilder::new(), |mut configs| configs.next().unwrap())
        .expect("failed to create OpenGL window");
    let window = window.unwrap();

    let context_attribs =
        ContextAttributesBuilder::new().build(Some(window.window_handle().unwrap().as_raw()));
    let context = unsafe {
        cfg.display()
            .create_context(&cfg, &context_attribs)
            .expect("failed to create OpenGL context")
    };

    let surface_attribs = SurfaceAttributesBuilder::<WindowSurface>::new().with_srgb(Some(true)).build(
        window.window_handle().unwrap().as_raw(),
        NonZeroU32::new(1024).unwrap(),
        NonZeroU32::new(768).unwrap(),
    );
    let surface = unsafe {
        cfg.display()
            .create_window_surface(&cfg, &surface_attribs)
            .expect("failed to create OpenGL surface")
    };
    let context = context.make_current(&surface).expect("failed to make context current");
    surface
        .set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::new(1).unwrap()))
        .expect("failed to set swap interval");
    (event_loop, window, surface, context)
}

fn glow_context(context: &PossiblyCurrentContext) -> glow::Context {
    unsafe { glow::Context::from_loader_function_cstr(|s| context.display().get_proc_address(s).cast()) }
}

fn main() {
    let (event_loop, window, surface, context) = create_window("Tracken — notation spike");

    let mut imgui_context = imgui::Context::create();
    imgui_context.set_ini_filename(None);
    let mut platform = WinitPlatform::new(&mut imgui_context);
    platform.attach_window(imgui_context.io_mut(), &window, HiDpiMode::Rounded);
    imgui_context
        .fonts()
        .add_font(&[imgui::FontSource::DefaultFontData { config: None }]);

    // Load Leland sized so one staff space == STAFF_SPACE logical px (crisp on HiDPI:
    // rasterize at physical resolution, then scale back down via font_global_scale).
    // Only the glyphs the spike draws are included, so the atlas stays small.
    let hidpi = platform.hidpi_factor() as f32;
    let leland_bytes = std::fs::read("assets/Leland.otf").ok();
    let leland_font = leland_bytes.as_ref().map(|data| {
        imgui_context.fonts().add_font(&[imgui::FontSource::TtfData {
            data,
            size_pixels: STAFF_SPACE * SIZE_PER_SPACE * hidpi,
            config: Some(imgui::FontConfig {
                glyph_ranges: imgui::FontGlyphRanges::from_slice(&[
                    0x0020, 0x007E, // basic ASCII (unused, harmless)
                    0xE050, 0xE050, // gClef
                    0xE0A4, 0xE0A4, // noteheadBlack
                    0,
                ]),
                ..Default::default()
            }),
        }])
    });
    if leland_font.is_none() {
        eprintln!("note: assets/Leland.otf not found — window will show placeholder text");
    }
    imgui_context.io_mut().font_global_scale = 1.0 / hidpi;

    let gl = glow_context(&context);
    let mut renderer = AutoRenderer::new(gl, &mut imgui_context).expect("failed to create renderer");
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
                    gl.clear_color(0.06, 0.06, 0.09, 1.0);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                }

                let ui = imgui_context.new_frame();
                ui.window("notation")
                    .size([520.0, 240.0], imgui::Condition::FirstUseEver)
                    .build(|| {
                        let dl = ui.get_window_draw_list();
                        let o = ui.cursor_screen_pos();
                        let gap = STAFF_SPACE;
                        let x0 = o[0] + 24.0;
                        let top = o[1] + 60.0; // top staff line; index 0=top .. 4=bottom
                        let staff = [0.85, 0.85, 0.9, 1.0];
                        let line_y = |i: f32| top + i * gap; // i in staff-line units (0.5 = a space)
                        for i in 0..5 {
                            let y = line_y(i as f32);
                            dl.add_line([x0, y], [x0 + 360.0, y], staff)
                                .thickness(0.11 * gap) // SMuFL staffLineThickness
                                .build();
                        }
                        // add_text positions the glyph's TOP-LEFT; the SMuFL origin (y=0)
                        // is `ascent` below that, and x=0 is the left edge.
                        let ascent = STAFF_SPACE * ASCENT_PER_SPACE;
                        let place = |origin_x: f32, origin_y: f32| [origin_x, origin_y - ascent];
                        match leland_font {
                            Some(font) => {
                                let _f = ui.push_font(font);
                                // gClef: origin sits on the G line (2nd line from bottom = index 3).
                                dl.add_text(place(x0 + 4.0, line_y(3.0)), staff, SMUFL_G_CLEF.to_string());
                                // noteheads: origin is the vertical center -> lands on a line/space.
                                let blue = [0.35, 0.55, 1.0, 1.0];
                                let orange = [1.0, 0.6, 0.2, 1.0];
                                let nx = x0 + 110.0;
                                dl.add_text(place(nx, line_y(2.0)), blue, SMUFL_NOTEHEAD_BLACK.to_string()); // middle line (B)
                                dl.add_text(place(nx + 46.0, line_y(1.5)), orange, SMUFL_NOTEHEAD_BLACK.to_string()); // space above
                            }
                            None => ui.text_colored(
                                [1.0, 0.5, 0.5, 1.0],
                                "place assets/Leland.otf to render SMuFL glyphs",
                            ),
                        }
                    });

                platform.prepare_render(ui, &window);
                let draw_data = imgui_context.render();
                renderer.render(draw_data).expect("render failed");
                surface.swap_buffers(&context).expect("swap failed");
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => window_target.exit(),
            Event::WindowEvent { event: WindowEvent::Resized(size), .. } => {
                if let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
                    surface.resize(&context, w, h);
                }
            }
            event => platform.handle_event(imgui_context.io_mut(), &window, &event),
        })
        .unwrap();
}
