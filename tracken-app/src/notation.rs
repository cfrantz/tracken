//! Render a `Layout` via imgui draw lists. Pure drawing: it consumes the
//! geometry the core layout engine produced and scales staff-spaces to pixels,
//! applying the Phase-0 SMuFL baseline offset and per-voice colors.

use tracken_core::layout::Layout;
use tracken_core::FontMetrics;

/// SMuFL/imgui scaling for Leland (see Phase-0 spike): imgui maps the font's
/// (ascent-descent) span to `size_pixels`, so one staff space needs
/// `STAFF_SPACE * SIZE_PER_SPACE` pixels and the glyph origin sits
/// `STAFF_SPACE * ASCENT_PER_SPACE` below `add_text`'s top-left point.
pub const SIZE_PER_SPACE: f32 = 16.096;
pub const ASCENT_PER_SPACE: f32 = 8.048;

const STAFF_RGBA: [f32; 4] = [0.82, 0.82, 0.88, 1.0];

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

/// Draw `layout` at screen-space `origin`, scaling by `space` px per staff space.
pub fn draw_layout(
    ui: &imgui::Ui,
    leland: imgui::FontId,
    space: f32,
    layout: &Layout,
    origin: [f32; 2],
    palette: &VoicePalette,
    metrics: &FontMetrics,
) {
    let dl = ui.get_window_draw_list();
    let ascent = space * ASCENT_PER_SPACE;
    let line_thick = (metrics.staff_line_thickness * space).max(1.0);
    let stem_thick = (metrics.stem_thickness * space).max(1.0);

    for ps in &layout.staves {
        let ox = origin[0];
        let oy = origin[1] + ps.y_offset * space;

        // Staff lines.
        for i in 0..5 {
            let y = oy + i as f32 * space;
            dl.add_line([ox, y], [ox + ps.staff.width * space, y], STAFF_RGBA)
                .thickness(line_thick)
                .build();
        }
        // Ledger lines.
        for l in &ps.staff.ledgers {
            let y = oy + l.y * space;
            dl.add_line([ox + l.x * space, y], [ox + (l.x + l.width) * space, y], STAFF_RGBA)
                .thickness(line_thick)
                .build();
        }
        // Stems.
        for s in &ps.staff.stems {
            let x = ox + s.x * space;
            dl.add_line([x, oy + s.y0 * space], [x, oy + s.y1 * space], palette.color(Some(s.voice)))
                .thickness(stem_thick)
                .build();
        }
        // Glyphs (notation font).
        let _font = ui.push_font(leland);
        for g in &ps.staff.glyphs {
            let x = ox + g.x * space;
            let y = oy + g.y * space - ascent;
            dl.add_text([x, y], palette.color(g.voice), g.glyph.codepoint().to_string());
        }
    }
}
