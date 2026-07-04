//! Render a `Layout` via imgui draw lists. Pure drawing: it consumes the
//! geometry the core layout engine produced and scales staff-spaces to pixels,
//! applying the Phase-0 SMuFL baseline offset and per-voice colors.

use tracken_core::layout::Layout;
use tracken_core::{FontMetrics, MusicalDuration, MusicalTime};

/// SMuFL/imgui scaling for Leland (see Phase-0 spike): imgui maps the font's
/// (ascent-descent) span to `size_pixels`, so one staff space needs
/// `STAFF_SPACE * SIZE_PER_SPACE` pixels and the glyph origin sits
/// `STAFF_SPACE * ASCENT_PER_SPACE` below `add_text`'s top-left point.
pub const SIZE_PER_SPACE: f32 = 16.096;
pub const ASCENT_PER_SPACE: f32 = 8.048;

const STAFF_RGBA: [f32; 4] = [0.82, 0.82, 0.88, 1.0];
const BARLINE_RGBA: [f32; 4] = [0.72, 0.72, 0.80, 1.0];
/// Barlines and gridlines are drawn thicker than staff/ledger lines so they
/// stay legible against dense note content.
const EMPHASIS_LINE_THICK: f32 = 3.0;
/// Measure numbers above the top staff's barlines.
const MEASURE_NUM_RGBA: [f32; 4] = [0.62, 0.62, 0.70, 0.9];

/// Colors indexed by voice (drives the VPG color-by-voice display).
pub struct VoicePalette(pub Vec<[f32; 4]>);

impl VoicePalette {
    pub fn default_palette() -> Self {
        VoicePalette(vec![
            [0.40, 0.60, 1.00, 1.0], // voice 0 - blue
            [1.00, 0.62, 0.20, 1.0], // voice 1 - orange
            [0.40, 0.82, 0.45, 1.0], // voice 2 - green
            [0.90, 0.50, 0.90, 1.0], // voice 3 - magenta
        ])
    }

    fn color(&self, voice: Option<u8>) -> [f32; 4] {
        match voice {
            None => STAFF_RGBA,
            Some(v) => self.0[v as usize % self.0.len()],
        }
    }
}

/// Display toggles for the notation canvas.
pub struct RenderOpts {
    pub show_rests: bool,
    pub show_grid: bool,
    pub grid_div: MusicalDuration,
    pub grid_color: [f32; 4],
}

/// Draw `layout` at screen-space `origin`, scaling by `space` px per staff space.
/// `palettes` holds one palette per staff (same order as `layout.staves` — i.e.
/// clip-part order); the last one covers any extra staves.
#[allow(clippy::too_many_arguments)]
pub fn draw_layout(
    ui: &imgui::Ui,
    leland: imgui::FontId,
    space: f32,
    layout: &Layout,
    origin: [f32; 2],
    palettes: &[VoicePalette],
    metrics: &FontMetrics,
    opts: &RenderOpts,
) {
    let fallback = VoicePalette::default_palette();
    let dl = ui.get_window_draw_list();
    let ascent = space * ASCENT_PER_SPACE;
    let line_thick = (metrics.staff_line_thickness * space).max(1.0);
    let stem_thick = (metrics.stem_thickness * space).max(1.0);

    // Background grid (behind everything) at the snap-grid divisions.
    if opts.show_grid {
        if let Some(last) = layout.staves.last() {
            let top = origin[1];
            let bot = origin[1] + (last.y_offset + 4.0) * space;
            let mut onset = MusicalTime::ZERO;
            let mut guard = 0;
            while guard < 4096 {
                let xs = layout.spacing.x(onset);
                if xs > layout.width {
                    break;
                }
                let x = origin[0] + xs * space;
                dl.add_line([x, top], [x, bot], opts.grid_color).thickness(EMPHASIS_LINE_THICK).build();
                onset = MusicalTime(onset.0 + opts.grid_div.0);
                guard += 1;
            }
        }
    }

    for (si, ps) in layout.staves.iter().enumerate() {
        let palette = palettes.get(si).or(palettes.last()).unwrap_or(&fallback);
        let ox = origin[0];
        let oy = origin[1] + ps.y_offset * space;

        for i in 0..5 {
            let y = oy + i as f32 * space;
            dl.add_line([ox, y], [ox + ps.staff.width * space, y], STAFF_RGBA).thickness(line_thick).build();
        }
        let n_barlines = ps.staff.barlines.len();
        for (bi, &bx) in ps.staff.barlines.iter().enumerate() {
            let x = ox + bx * space;
            dl.add_line([x, oy], [x, oy + 4.0 * space], BARLINE_RGBA).thickness(EMPHASIS_LINE_THICK).build();
            // Measure number above the top staff. barlines[bi] begins measure
            // bi + 2 (measure 1 has no barline before it); the last barline is
            // the terminal one and begins no measure, so skip it.
            if si == 0 && bi + 1 < n_barlines {
                dl.add_text([x + 3.0, oy - 1.75 * space], MEASURE_NUM_RGBA, format!("{}", bi + 2));
            }
        }
        for l in &ps.staff.ledgers {
            let y = oy + l.y * space;
            dl.add_line([ox + l.x * space, y], [ox + (l.x + l.width) * space, y], STAFF_RGBA).thickness(line_thick).build();
        }
        for s in &ps.staff.stems {
            let x = ox + s.x * space;
            dl.add_line([x, oy + s.y0 * space], [x, oy + s.y1 * space], palette.color(Some(s.voice)))
                .thickness(stem_thick)
                .build();
        }
        for bm in &ps.staff.beams {
            let y = oy + bm.y * space;
            dl.add_line([ox + bm.x0 * space, y], [ox + bm.x1 * space, y], palette.color(Some(bm.voice)))
                .thickness(0.5 * space)
                .build();
        }
        // Ties (cubic-bezier arcs).
        for t in &ps.staff.ties {
            let y = oy + t.y * space;
            let x0 = ox + t.x0 * space;
            let x1 = ox + t.x1 * space;
            let cy = y + if t.up { -0.9 } else { 0.9 } * space;
            let w = x1 - x0;
            dl.add_bezier_curve([x0, y], [x0 + 0.25 * w, cy], [x1 - 0.25 * w, cy], [x1, y], palette.color(Some(t.voice)))
                .thickness(1.5)
                .build();
        }
        for gl in &ps.staff.glisses {
            let x0 = ox + gl.x0 * space;
            let y0 = oy + gl.y0 * space;
            let x1 = ox + gl.x1 * space;
            let y1 = oy + gl.y1 * space;
            dl.add_line([x0, y0], [x1, y1], palette.color(Some(gl.voice)))
                .thickness(stem_thick)
                .build();
        }

        for t in &ps.staff.tuplets {
            let color = palette.color(Some(t.voice));
            let x0_s = ox + t.x0 * space;
            let x1_s = ox + t.x1 * space;
            let mid_s = ox + ((t.x0 + t.x1) / 2.0) * space;
            let y_line_s = oy + (t.y + 0.3) * space;
            let y_hook_s = oy + (t.y + 0.3 + 0.75) * space;
            let mid_left_s = mid_s - 0.9 * space;
            let mid_right_s = mid_s + 0.9 * space;

            if t.bracket {
                dl.add_line([x0_s, y_hook_s], [x0_s, y_line_s], color).thickness(stem_thick).build();
                dl.add_line([x0_s, y_line_s], [mid_left_s, y_line_s], color).thickness(stem_thick).build();
                dl.add_line([mid_right_s, y_line_s], [x1_s, y_line_s], color).thickness(stem_thick).build();
                dl.add_line([x1_s, y_line_s], [x1_s, y_hook_s], color).thickness(stem_thick).build();
            }
        }

        // Technique texts: prose in the UI font, so drawn before the Leland
        // push (the SMuFL ascent offset doesn't apply).
        for t in &ps.staff.texts {
            dl.add_text([ox + t.x * space, oy + t.y * space], palette.color(t.voice), &t.text);
        }

        let _font = ui.push_font(leland);
        if opts.show_rests {
            for g in &ps.staff.rests {
                let x = ox + g.x * space;
                let y = oy + g.y * space - ascent;
                dl.add_text([x, y], palette.color(g.voice), g.glyph.codepoint().to_string());
            }
        }
        for g in &ps.staff.glyphs {
            let x = ox + g.x * space;
            let y = oy + g.y * space - ascent;
            dl.add_text([x, y], palette.color(g.voice), g.glyph.codepoint().to_string());
        }
        for t in &ps.staff.tuplets {
            let n_str = t.n.to_string();
            let digits_len = n_str.len();
            let mid_x = (t.x0 + t.x1) / 2.0;
            let start_x = mid_x - (digits_len - 1) as f32 * 0.7 / 2.0;
            for (i, ch) in n_str.chars().enumerate() {
                if let Some(digit) = ch.to_digit(10) {
                    let g = tracken_core::smufl::Glyph::tuplet_digit(digit as u8);
                    let x = ox + (start_x + i as f32 * 0.7) * space;
                    let y = oy + t.y * space - ascent;
                    dl.add_text([x, y], palette.color(Some(t.voice)), g.codepoint().to_string());
                }
            }
        }
    }
}
