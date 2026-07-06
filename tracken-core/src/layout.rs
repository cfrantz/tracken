//! The notation layout engine: turn a clip into positioned glyphs, staff lines,
//! stems, ledger lines, and a hit-test map. Pure and GUI-free, so it is
//! golden-testable; the renderer just walks the output.
//!
//! All coordinates are in **staff spaces**, the SMuFL design unit (the renderer
//! scales by a chosen pixels-per-space). Within a staff, `y = 0` is the top staff
//! line and `y` increases downward; the five lines sit at `y = 0..=4`. Glyph
//! positions are the SMuFL glyph *origin* (the renderer applies the baseline
//! offset, exactly as the Phase-0 spike did).
//!
//! Engraving is intentionally pragmatic: proportional (time-based) horizontal
//! spacing, flags rather than beams, noteheads stacked for chords. Beaming and
//! optical spacing are later polish.

use std::collections::{HashMap, HashSet};

use num_rational::Rational64;

use crate::clip::{Clip, MeterMap};
use crate::ids::{NoteId, PartId};
use crate::note::{Dynamic, Element, Marking, Note};
use crate::pitch::{Pitch, Step};
use crate::smufl::Glyph;
use crate::staff::{Clef, KeySignature, Staff, Voice};
use crate::timing::{MusicalDuration, MusicalTime};

// Layout constants (staff spaces). Spacing is FIXED-GRID: x is a pure function of
// onset plus furniture widths inserted at measure boundaries (see [`Spacing`]),
// so notes, rests, barlines, grid, and cursor all share one mapping and never
// reflow on edit. QUARTER_WIDTH is wide enough that adjacent sixteenths
// (QUARTER_WIDTH/4 apart) clear a notehead.
const QUARTER_WIDTH: f32 = 6.0; // horizontal space per quarter note
const NOTES_START: f32 = 6.0; // x where note content begins (after clef + time signature)
const STEM_LENGTH: f32 = 3.5;
pub const STAFF_HEIGHT: f32 = 4.0; // 4 spaces between the 5 lines
pub const STAFF_GAP: f32 = 6.0; // vertical gap between staves
const LEDGER_EXT: f32 = 0.3; // ledger overhang each side of a notehead
const ACCIDENTAL_GAP: f32 = 0.25;
const DOT_GAP: f32 = 0.3;
const BEAM_GAP: f32 = 0.75; // center-to-center spacing between stacked beams
const BEAMLET: f32 = 1.0; // partial-beam stub length
const TS_X: f32 = 3.3; // x of the initial time signature (clear of the clef, ~2.56 wide)
const TS_DIGIT_W: f32 = 1.7; // time-signature digit advance
const TS_TRAIL: f32 = NOTES_START - TS_X - TS_DIGIT_W; // pad between the initial TS and the notes
const KEY_SIG_X: f32 = 3.3; // x where the key signature starts (right after the clef)
const KEY_ACC_W: f32 = 1.0; // key-signature accidental advance
const KEY_SIG_PAD: f32 = 0.5; // trailing pad after the last key accidental
const CLEF_CHANGE_W: f32 = 2.5; // advance of a cue-size change clef
const INSERT_LEAD: f32 = 0.4; // pad between a barline and the first change glyph
const INSERT_TRAIL: f32 = 0.4; // pad between the last change glyph and the notes
const ITEM_GAP: f32 = 0.3; // gap between change items inside one insert
const DYNAMIC_Y: f32 = 6.0; // 2 spaces below the bottom line
const DYNAMIC_CLEAR: f32 = 1.5; // baseline drop below an obstruction (glyph ascent + gap)
const TECH_TEXT_Y: f32 = -2.0; // technique text sits 2 spaces above the top line

/// Per-font metrics the layout needs, in staff spaces. Defaults are reasonable
/// SMuFL values; [`FontMetrics::from_smufl_json`] reads the real ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub notehead_black_w: f32,
    pub notehead_half_w: f32,
    pub notehead_whole_w: f32,
    pub accidental_w: f32,
    pub stem_thickness: f32,
    pub staff_line_thickness: f32,
}

impl Default for FontMetrics {
    fn default() -> Self {
        FontMetrics {
            notehead_black_w: 1.18,
            notehead_half_w: 1.18,
            notehead_whole_w: 1.68,
            accidental_w: 0.9,
            stem_thickness: 0.12,
            staff_line_thickness: 0.11,
        }
    }
}

impl FontMetrics {
    /// Read engraving defaults and glyph bounding boxes from SMuFL font metadata
    /// (e.g. `Leland.json`), falling back to defaults for anything missing.
    pub fn from_smufl_json(json: &str) -> Self {
        let mut m = FontMetrics::default();
        let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
            return m;
        };
        if let Some(ed) = v.get("engravingDefaults") {
            if let Some(x) = ed.get("staffLineThickness").and_then(|x| x.as_f64()) {
                m.staff_line_thickness = x as f32;
            }
            if let Some(x) = ed.get("stemThickness").and_then(|x| x.as_f64()) {
                m.stem_thickness = x as f32;
            }
        }
        let width = |name: &str| -> Option<f32> {
            let b = v.get("glyphBBoxes")?.get(name)?;
            let ne = b.get("bBoxNE")?.as_array()?;
            let sw = b.get("bBoxSW")?.as_array()?;
            Some((ne[0].as_f64()? - sw[0].as_f64()?) as f32)
        };
        if let Some(w) = width("noteheadBlack") {
            m.notehead_black_w = w;
        }
        if let Some(w) = width("noteheadHalf") {
            m.notehead_half_w = w;
        }
        if let Some(w) = width("noteheadWhole") {
            m.notehead_whole_w = w;
        }
        if let Some(w) = width("accidentalSharp") {
            m.accidental_w = w;
        }
        m
    }

    fn notehead_width(&self, g: Glyph) -> f32 {
        match g {
            Glyph::NoteheadWhole | Glyph::NoteheadDiamondWhole => self.notehead_whole_w,
            Glyph::NoteheadHalf | Glyph::NoteheadDiamondHalf | Glyph::NoteheadCircleX => self.notehead_half_w,
            _ => self.notehead_black_w,
        }
    }
}

/// A glyph to draw at an origin position (staff-relative spaces).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphInstance {
    pub glyph: Glyph,
    pub x: f32,
    pub y: f32,
    /// Voice that owns this glyph (drives color); `None` for staff furniture
    /// like the clef.
    pub voice: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StemLine {
    pub x: f32,
    pub y0: f32,
    pub y1: f32,
    pub voice: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LedgerLine {
    pub x: f32,
    pub y: f32,
    pub width: f32,
}

/// A beam connecting a run of stems (horizontal; centerline at `y`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamLine {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
    pub voice: u8,
}

/// A tie arc between two noteheads at the same pitch `y`; `up` bows above.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TieArc {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
    pub up: bool,
    pub voice: u8,
}

/// A glissando line between two consecutive noteheads in a voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlissLine {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub voice: u8,
}

/// A tuplet numeral and optional bracket marking a run of non-dyadic notes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TupletMark {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
    pub n: u32,
    pub bracket: bool,
    pub voice: u8,
}

/// Stacking order for articulation marks: closest to the notehead first,
/// fermata always outermost.
fn marking_order(m: &Marking) -> usize {
    match m {
        Marking::Staccato => 0,
        Marking::Tenuto => 1,
        Marking::Accent => 2,
        Marking::Marcato => 3,
        Marking::Trill => 4,
        Marking::Fermata => 5,
        _ => 6,
    }
}

/// Internal: a note's articulation marks pending placement — they sit on the
/// notehead side opposite the stem, so they wait for the stem pass to decide
/// direction.
struct ArticCand {
    voice: u8,
    onset: Rational64,
    x: f32,
    nw: f32,
    top: f32,    // highest notehead y (smallest)
    bottom: f32, // lowest notehead y (largest)
    markings: Vec<Marking>,
    stemmed: bool,
}

/// Internal: a dynamic marking pending placement — it goes below the staff
/// only after stems, beams, and articulation marks exist, so it can dodge
/// anything hanging lower into its column.
struct DynCand {
    x: f32,
    nw: f32,
    bottom: f32, // lowest notehead y (largest)
    voice: u8,
    d: Dynamic,
}

/// Internal: a note that needs a stem, pending beam grouping.
struct StemCand {
    voice: u8,
    onset: Rational64,
    x: f32,
    nw: f32,
    top: f32,    // highest notehead y (smallest)
    bottom: f32, // lowest notehead y (largest)
    flags: u8,
    tuplet: Option<(u32, u32)>,
}

/// Pickable region for a note (staff-relative spaces).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub note: NoteId,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StaffLayout {
    pub width: f32,
    pub glyphs: Vec<GlyphInstance>,
    pub stems: Vec<StemLine>,
    pub ledgers: Vec<LedgerLine>,
    pub hit_rects: Vec<HitRect>,
    /// Auto-derived rest glyphs (kept separate so the renderer can hide them and
    /// they don't participate in hit-testing).
    pub rests: Vec<GlyphInstance>,
    /// Barline x positions (staff spaces).
    pub barlines: Vec<f32>,
    /// Beams connecting beamed stem runs.
    pub beams: Vec<BeamLine>,
    /// Tie arcs between same-pitch noteheads.
    pub ties: Vec<TieArc>,
    pub glisses: Vec<GlissLine>,
    /// Technique texts drawn above the staff (rendered with the UI font, not
    /// SMuFL glyphs).
    pub texts: Vec<TextLabel>,
    /// Tuplet markings (numerals and brackets) above the staff.
    pub tuplets: Vec<TupletMark>,
}

/// A prose label positioned in staff space (x, y = its top-left corner).
#[derive(Clone, Debug, PartialEq)]
pub struct TextLabel {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub voice: Option<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedStaff {
    /// y of this staff's top line within the clip layout (spaces).
    pub y_offset: f32,
    pub staff: StaffLayout,
}

/// The horizontal spacing map for a clip: x is a pure function of onset (the
/// fixed grid) **plus** extra widths inserted at measure boundaries to make room
/// for furniture (clef/key/meter changes). Owned by [`Layout`] and shared by all
/// staves so they stay column-aligned; note edits still never reflow.
#[derive(Clone, Debug, PartialEq)]
pub struct Spacing {
    /// Left gutter before onset 0 (clef + key sig + initial TS). Was NOTES_START.
    pub gutter: f32,
    /// (boundary onset, extra width) pairs, sorted by onset; the gap opens at
    /// that onset and shifts everything at or after it right.
    pub inserts: Vec<(MusicalTime, f32)>,
    pub quarter_width: f32,
}

impl Spacing {
    /// Today's fixed grid: gutter 6.0, no inserts.
    pub fn fixed() -> Self {
        Spacing { gutter: NOTES_START, inserts: Vec::new(), quarter_width: QUARTER_WIDTH }
    }

    /// x (staff spaces) for an onset — the single mapping notes, rests,
    /// barlines, the grid, and the cursor all use.
    pub fn x(&self, onset: MusicalTime) -> f32 {
        let mut x = self.gutter + onset.as_quarters_f64() as f32 * self.quarter_width;
        for (at, w) in &self.inserts {
            if *at <= onset {
                x += w;
            } else {
                break;
            }
        }
        x
    }

    /// Width of the insert exactly at `onset` (0 when none).
    pub fn insert_at(&self, onset: MusicalTime) -> f32 {
        self.inserts.iter().find(|(t, _)| *t == onset).map(|(_, w)| *w).unwrap_or(0.0)
    }

    /// Left edge of the gap at `onset`: where the barline sits and change
    /// furniture starts. Equals [`Spacing::x`] when no insert is there.
    pub fn gap_start(&self, onset: MusicalTime) -> f32 {
        self.x(onset) - self.insert_at(onset)
    }

    /// Inverse of [`Spacing::x`]: quarter-note position for an x (staff spaces).
    /// An x inside an inserted gap maps to that gap's boundary onset.
    pub fn quarters_at_x(&self, x: f32) -> f64 {
        let mut base = self.gutter;
        for (at, w) in &self.inserts {
            let bx = base + at.as_quarters_f64() as f32 * self.quarter_width;
            if x < bx {
                break;
            }
            if x < bx + w {
                return at.as_quarters_f64();
            }
            base += w;
        }
        ((x - base) / self.quarter_width) as f64
    }
}

impl Default for Spacing {
    fn default() -> Self {
        Spacing::fixed()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub staves: Vec<PlacedStaff>,
    /// The onset→x map shared by every staff (and by the app's grid, cursor,
    /// and click mapping).
    pub spacing: Spacing,
}

/// The staff's clef and key changes as (measure-snapped onset, value) lists,
/// sorted by onset. Event onsets should already sit on measure starts; snap
/// defensively with `bar_ceil` when reading.
fn staff_changes(staff: &Staff, meter: &MeterMap) -> (Vec<(MusicalTime, Clef)>, Vec<(MusicalTime, KeySignature)>) {
    let mut clefs = Vec::new();
    let mut keys = Vec::new();
    for ev in &staff.events {
        let b = meter.bar_ceil(ev.onset);
        match &ev.kind {
            crate::staff::StaffEventKind::ClefChange(c) => clefs.push((b, *c)),
            crate::staff::StaffEventKind::KeyChange(k) => keys.push((b, *k)),
            _ => {}
        }
    }
    clefs.sort_by_key(|(t, _)| t.0);
    keys.sort_by_key(|(t, _)| t.0);
    (clefs, keys)
}

/// The value in effect at `at` from a sorted change list, else `base`.
fn change_at<T: Copy>(base: T, changes: &[(MusicalTime, T)], at: MusicalTime) -> T {
    changes.iter().take_while(|(t, _)| t.0 <= at.0).last().map(|(_, v)| *v).unwrap_or(base)
}

/// Advance of a mid-staff time signature (widest digit row).
fn ts_width(num: u8, den: u8) -> f32 {
    ts_digits(num).len().max(ts_digits(den).len()) as f32 * TS_DIGIT_W
}

/// Extra gutter width when the initial time signature is wider than the one
/// digit column NOTES_START budgets for (e.g. 12/8).
fn initial_ts_extra(meter: &MeterMap) -> f32 {
    let (num, den) = meter_at(meter, Rational64::from_integer(0));
    (ts_width(num, den) - TS_DIGIT_W).max(0.0)
}

/// Extra width to insert at each measure boundary for change furniture:
/// max across staves of (change-clef + new-key-signature width), plus the
/// clip-wide time-signature width and padding.
fn boundary_inserts<'a>(
    staves: impl Iterator<Item = &'a Staff>,
    meter: &MeterMap,
    length: MusicalDuration,
) -> Vec<(MusicalTime, f32)> {
    use std::collections::BTreeMap;
    let mut widths: BTreeMap<Rational64, f32> = BTreeMap::new();
    for staff in staves {
        let (clefs, keys) = staff_changes(staff, meter);
        let mut per_staff: BTreeMap<Rational64, f32> = BTreeMap::new();
        for (b, _) in &clefs {
            if b.0 > Rational64::from_integer(0) && b.0 <= length.0 {
                *per_staff.entry(b.0).or_default() += CLEF_CHANGE_W + ITEM_GAP;
            }
        }
        for (b, k) in &keys {
            let w = key_acc_count(*k) as f32 * KEY_ACC_W;
            if b.0 > Rational64::from_integer(0) && b.0 <= length.0 && w > 0.0 {
                *per_staff.entry(b.0).or_default() += w + ITEM_GAP;
            }
        }
        for (b, w) in per_staff {
            let e = widths.entry(b).or_default();
            *e = e.max(w);
        }
    }
    for pt in &meter.points {
        if pt.pos.0 > Rational64::from_integer(0) && pt.pos.0 <= length.0 {
            *widths.entry(pt.pos.0).or_default() += ts_width(pt.numerator, pt.denominator) + ITEM_GAP;
        }
    }
    widths
        .into_iter()
        .map(|(b, w)| (MusicalTime(b), INSERT_LEAD + w + (INSERT_TRAIL - ITEM_GAP)))
        .collect()
}

/// Lay out a whole clip: one staff per part, stacked vertically. Computes ONE
/// [`Spacing`] for the whole clip (staves must stay column-aligned): the gutter
/// grows to fit the widest key signature across staves, and measure boundaries
/// with clef/key/meter changes get insert room shared by every staff.
/// `hidden` names `(part, voice index)` pairs to omit from the layout (a display
/// filter for dense staves; playback is unaffected — that goes through compile).
pub fn layout_clip(clip: &Clip, m: &FontMetrics, h_scale: f32, hidden: &HashSet<(PartId, u8)>) -> Layout {
    let key_w = clip
        .parts
        .values()
        .map(|p| key_sig_width(p.staff.clef, p.staff.default_key))
        .fold(0.0f32, f32::max);
    let spacing = Spacing {
        gutter: NOTES_START + key_w + initial_ts_extra(&clip.meter_map),
        inserts: boundary_inserts(clip.parts.values().map(|p| &p.staff), &clip.meter_map, clip.length),
        quarter_width: QUARTER_WIDTH * h_scale,
    };
    let mut staves = Vec::new();
    let mut width = 0.0f32;
    for (i, (pid, part)) in clip.parts.iter().enumerate() {
        let staff_hidden: HashSet<u8> =
            hidden.iter().filter(|(p, _)| p == pid).map(|(_, v)| *v).collect();
        let sl = layout_staff_in(&part.staff, clip.length, &clip.meter_map, m, &spacing, &staff_hidden);
        width = width.max(sl.width);
        staves.push(PlacedStaff { y_offset: i as f32 * (STAFF_HEIGHT + STAFF_GAP), staff: sl });
    }
    Layout { width, staves, spacing }
}

/// Lay out a single staff with its own gutter and inserts (test/standalone
/// convenience; [`layout_clip`] threads its shared spacing instead).
pub fn layout_staff(staff: &Staff, length: MusicalDuration, meter: &MeterMap, m: &FontMetrics) -> StaffLayout {
    let spacing = Spacing {
        gutter: NOTES_START + key_sig_width(staff.clef, staff.default_key) + initial_ts_extra(meter),
        inserts: boundary_inserts(std::iter::once(staff), meter, length),
        quarter_width: QUARTER_WIDTH,
    };
    layout_staff_in(staff, length, meter, m, &spacing, &HashSet::new())
}

/// Lay out a single staff (clef + all voices) over a clip of `length`.
/// `hidden` names voice indices to omit (display filter; see [`layout_clip`]).
fn layout_staff_in(staff: &Staff, length: MusicalDuration, meter: &MeterMap, m: &FontMetrics, sp: &Spacing, hidden: &HashSet<u8>) -> StaffLayout {
    let mut glyphs = Vec::new();
    let mut stems = Vec::new();
    let mut ledgers = Vec::new();
    let mut hit_rects = Vec::new();
    let mut cands: Vec<StemCand> = Vec::new();
    let mut dyn_cands: Vec<DynCand> = Vec::new();
    let mut artic_cands: Vec<ArticCand> = Vec::new();
    let mut stem_dirs: HashMap<(u8, Rational64), bool> = HashMap::new();
    let mut texts = Vec::new();

    glyphs.push(GlyphInstance { glyph: clef_glyph(staff.clef), x: 0.5, y: clef_y(staff.clef), voice: None });
    push_key_sig(&mut glyphs, staff.clef, staff.default_key, KEY_SIG_X);

    let (clef_changes, key_changes) = staff_changes(staff, meter);

    // Time signatures: the initial one right-aligned against the note start
    // (so a wide signature grows left into the room `initial_ts_extra`
    // reserved, staying aligned across staves); meter changes sit in their
    // boundary's inserted gap, right-aligned so they line up across staves.
    for pt in &meter.points {
        if pt.pos.0 > length.0 {
            break;
        }
        let x = if pt.pos == MusicalTime::ZERO {
            sp.gutter - TS_TRAIL - ts_width(pt.numerator, pt.denominator)
        } else {
            sp.x(pt.pos) - INSERT_TRAIL - ts_width(pt.numerator, pt.denominator)
        };
        push_time_sig(&mut glyphs, pt.numerator, pt.denominator, x);
    }

    // Mid-staff clef and key changes, drawn inside the inserted gap just after
    // the barline (cue clef first, then the new key's signature).
    let mut change_bars: Vec<MusicalTime> = clef_changes.iter().map(|(t, _)| *t).chain(key_changes.iter().map(|(t, _)| *t)).collect();
    change_bars.sort_by_key(|t| t.0);
    change_bars.dedup();
    for b in change_bars {
        if b.0 <= Rational64::from_integer(0) || b.0 > length.0 {
            continue;
        }
        let mut fx = sp.gap_start(b) + INSERT_LEAD;
        if let Some((_, c)) = clef_changes.iter().find(|(t, _)| *t == b) {
            glyphs.push(GlyphInstance { glyph: clef_change_glyph(*c), x: fx, y: clef_y(*c), voice: None });
            fx += CLEF_CHANGE_W + ITEM_GAP;
        }
        if let Some((_, k)) = key_changes.iter().find(|(t, _)| *t == b) {
            let clef_here = change_at(staff.clef, &clef_changes, b);
            push_key_sig(&mut glyphs, clef_here, *k, fx);
        }
    }

    // `voice_count` stays the full count so hiding a voice doesn't flip the
    // remaining voices' stem directions (multi-voice up/down stays stable).
    let voice_count = staff.voices.len();
    let mut voices: Vec<&Voice> = staff.voices.values().filter(|v| !hidden.contains(&v.index)).collect();
    voices.sort_by_key(|v| v.index);

    let acc_plan = accidental_plan(staff, meter, length, &key_changes, hidden);

    for v in &voices {
        for el in &v.elements {
            let x = sp.x(el.onset());
            match el {
                Element::Rest(r) => {
                    let (glyph, y) = rest_glyph(r.duration);
                    glyphs.push(GlyphInstance { glyph, x, y, voice: Some(v.index) });
                }
                Element::Note(n) => {
                    if n.pitches.is_empty() {
                        continue;
                    }
                    let (head, flags, dots, stemmed) = classify(n.duration.0);
                    let clef = change_at(staff.clef, &clef_changes, n.onset);
                    let nw = if clef == Clef::Percussion {
                        let first_g = percussion_head(crate::drums::drum_head(n.pitches[0].midi()), head);
                        m.notehead_width(first_g)
                    } else {
                        m.notehead_width(head)
                    };
                    let ys: Vec<f32> = n.pitches.iter().map(|p| pitch_y(clef, *p)).collect();

                    for (pi, &y) in ys.iter().enumerate() {
                        let (pi_glyph, pi_nw) = if clef == Clef::Percussion {
                            let pg = percussion_head(crate::drums::drum_head(n.pitches[pi].midi()), head);
                            (pg, m.notehead_width(pg))
                        } else {
                            (head, nw)
                        };
                        glyphs.push(GlyphInstance { glyph: pi_glyph, x, y, voice: Some(v.index) });
                        if let Some(acc) = acc_plan.get(&n.id).and_then(|per| per.get(pi)).copied().flatten() {
                            glyphs.push(GlyphInstance {
                                glyph: acc,
                                x: x - m.accidental_w - ACCIDENTAL_GAP,
                                y,
                                voice: Some(v.index),
                            });
                        }
                        for d in 0..dots {
                            glyphs.push(GlyphInstance {
                                glyph: Glyph::AugmentationDot,
                                x: x + pi_nw + DOT_GAP * (d as f32 + 1.0),
                                y,
                                voice: Some(v.index),
                            });
                        }
                        ledger_lines(y, x, pi_nw, &mut ledgers);
                        hit_rects.push(HitRect { x, y: y - 0.5, w: pi_nw, h: 1.0, note: n.id });
                    }

                    // Cents (microtonal) annotations are displayed by the app as
                    // positionable text-event boxes (`Note::cents_label`), not by
                    // core layout — see docs/plans/pitch-bend-textevent.md.

                    if let Some(d) = n.markings.iter().find_map(|m| match m {
                        Marking::Dynamic(d) => Some(*d),
                        _ => None,
                    }) {
                        let bottom = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                        dyn_cands.push(DynCand { x, nw, bottom, voice: v.index, d });
                    }

                    let artic_markings: Vec<Marking> = n.markings.iter().filter(|m| matches!(m,
                        Marking::Staccato | Marking::Accent | Marking::Tenuto | Marking::Marcato | Marking::Fermata | Marking::Trill
                    )).copied().collect();
                    if !artic_markings.is_empty() {
                        let top = ys.iter().copied().fold(f32::INFINITY, f32::min);
                        let bottom = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                        artic_cands.push(ArticCand {
                            voice: v.index,
                            onset: n.onset.0,
                            x,
                            nw,
                            top,
                            bottom,
                            markings: artic_markings,
                            stemmed,
                        });
                    }

                    if stemmed {
                        let top = ys.iter().copied().fold(f32::INFINITY, f32::min);
                        let bottom = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                        cands.push(StemCand {
                            voice: v.index,
                            onset: n.onset.0,
                            x,
                            nw,
                            top,
                            bottom,
                            flags,
                            tuplet: tuplet_factor(n.duration.0),
                        });
                    }
                }
            }
        }
    }

    // Stems, flags, and beams from the collected candidates: beam consecutive
    // beamable notes (flags >= 1) sharing a beat in a voice; others get a stem
    // (with a flag if beamable but alone).
    let mut beams: Vec<BeamLine> = Vec::new();
    cands.sort_by(|a, b| a.voice.cmp(&b.voice).then(a.onset.cmp(&b.onset)));
    let mut i = 0;
    while i < cands.len() {
        if cands[i].flags == 0 {
            emit_single(&cands[i], voice_count, m, &mut stems, &mut glyphs, &mut stem_dirs);
            i += 1;
            continue;
        }
        let v = cands[i].voice;
        let beat = beam_beat(meter, cands[i].onset);
        let beat_idx = (cands[i].onset / beat).floor().to_integer();
        let mut j = i + 1;
        while j < cands.len()
            && cands[j].voice == v
            && cands[j].flags >= 1
            && (cands[j].onset / beat).floor().to_integer() == beat_idx
            && cands[j].tuplet == cands[i].tuplet
        {
            j += 1;
        }
        if j - i >= 2 {
            emit_beam_group(&cands[i..j], m, &mut stems, &mut beams, &mut stem_dirs);
        } else {
            emit_single(&cands[i], voice_count, m, &mut stems, &mut glyphs, &mut stem_dirs);
        }
        i = j;
    }

    // Articulation marks: on the notehead side opposite the stem (fermata
    // always above the staff), stacked outward in `marking_order`. Below-side
    // stacks are recorded so the dynamics pass can drop under them.
    let mut mark_floors: Vec<(f32, f32, f32)> = Vec::new(); // (x0, x1, bottom edge)
    for c in &artic_cands {
        let up = if c.stemmed {
            *stem_dirs.get(&(c.voice, c.onset)).unwrap_or(&((c.top + c.bottom) / 2.0 > 2.0))
        } else {
            (c.top + c.bottom) / 2.0 > 2.0
        };

        let mut above_markings = Vec::new();
        let mut below_markings = Vec::new();
        for &m in &c.markings {
            if matches!(m, Marking::Fermata | Marking::Trill) {
                above_markings.push(m);
            } else if up {
                below_markings.push(m);
            } else {
                above_markings.push(m);
            }
        }

        above_markings.sort_by_key(|m| marking_order(m));
        below_markings.sort_by_key(|m| marking_order(m));

        let mut next_above_y = f32::min(-0.75, c.top - 0.75);
        for m in &above_markings {
            let glyph = match m {
                Marking::Staccato => Glyph::ArticStaccatoAbove,
                Marking::Tenuto => Glyph::ArticTenutoAbove,
                Marking::Accent => Glyph::ArticAccentAbove,
                Marking::Marcato => Glyph::ArticMarcatoAbove,
                Marking::Fermata => {
                    next_above_y = next_above_y.min(-1.5);
                    Glyph::FermataAbove
                }
                Marking::Trill => Glyph::OrnamentTrill,
                _ => continue,
            };
            glyphs.push(GlyphInstance {
                glyph,
                x: c.x + c.nw / 2.0,
                y: next_above_y,
                voice: Some(c.voice),
            });
            next_above_y -= 0.75;
        }

        let mut next_below_y = f32::max(4.75, c.bottom + 0.75);
        for m in &below_markings {
            let glyph = match m {
                Marking::Staccato => Glyph::ArticStaccatoBelow,
                Marking::Tenuto => Glyph::ArticTenutoBelow,
                Marking::Accent => Glyph::ArticAccentBelow,
                Marking::Marcato => Glyph::ArticMarcatoBelow,
                _ => continue,
            };
            glyphs.push(GlyphInstance {
                glyph,
                x: c.x + c.nw / 2.0,
                y: next_below_y,
                voice: Some(c.voice),
            });
            next_below_y += 0.75;
        }
        if !below_markings.is_empty() {
            // last baseline + ~1.0 glyph descent = the stack's bottom edge
            mark_floors.push((c.x, c.x + c.nw, next_below_y - 0.75 + 1.0));
        }
    }

    // Dynamics: below the staff at the notehead x, dropped further when a
    // below-staff notehead, a down-stem, a beam, or an articulation-mark
    // stack hangs into their band.
    for c in &dyn_cands {
        let mut floor = c.bottom + 0.5; // the lowest notehead's bottom edge
        for s in stems.iter().filter(|s| s.x >= c.x - 0.2 && s.x <= c.x + c.nw + 0.2) {
            floor = floor.max(s.y0.max(s.y1));
        }
        for b in beams.iter().filter(|b| b.x1 >= c.x - 0.2 && b.x0 <= c.x + c.nw + 0.2) {
            floor = floor.max(b.y + 0.4);
        }
        for &(_, _, bottom) in mark_floors.iter().filter(|(x0, x1, _)| *x1 >= c.x - 0.2 && *x0 <= c.x + c.nw + 0.2) {
            floor = floor.max(bottom);
        }
        let y = (floor + DYNAMIC_CLEAR).max(DYNAMIC_Y);
        glyphs.push(GlyphInstance { glyph: Glyph::dynamic(c.d), x: c.x, y, voice: Some(c.voice) });
    }

    let end = MusicalTime(length.0);
    // Barlines: each measure start after the first, plus a final barline at the
    // end. A barline sits at the left edge of its boundary's inserted gap so
    // change furniture reads as belonging to the new measure.
    let mut barlines: Vec<f32> = measure_starts(meter, length).iter().skip(1).map(|s| sp.gap_start(*s)).collect();
    barlines.push(sp.gap_start(end));

    // Auto-derived rests and tuplet markings grouping
    let mut rests = Vec::new();
    let mut tuplets = Vec::new();
    for v in &voices {
        let vr = voice_rests(v, length, meter);
        for &(onset, glyph, y) in &vr {
            rests.push(GlyphInstance { glyph, x: sp.x(onset), y, voice: Some(v.index) });
        }

        // Collect notes and user-rests from v.elements
        let mut items = Vec::new();
        for el in &v.elements {
            match el {
                Element::Note(n) => {
                    let (head, _, _, _) = classify(n.duration.0);
                    let nw = m.notehead_width(head);
                    let x = sp.x(n.onset);
                    items.push((n.onset.0, n.duration.0, x, x + nw));
                }
                Element::Rest(r) => {
                    let x = sp.x(r.onset);
                    items.push((r.onset.0, r.duration.0, x, x));
                }
            }
        }

        // Collect derived rests
        let mut derived_rest_onsets = Vec::new();
        for &(onset, _glyph, _y) in &vr {
            let x = sp.x(onset);
            derived_rest_onsets.push((onset.0, x));
        }

        // Combine and sort
        let mut timeline: Vec<(Rational64, Option<Rational64>, f32, f32)> = Vec::new();
        for (onset, dur, x0, x1) in items {
            timeline.push((onset, Some(dur), x0, x1));
        }
        for (onset, x) in derived_rest_onsets {
            timeline.push((onset, None, x, x));
        }
        timeline.sort_by_key(|item| item.0);

        // Fill missing durations for derived rests
        let mut final_timeline = Vec::new();
        for idx in 0..timeline.len() {
            let (onset, opt_dur, x0, x1) = timeline[idx];
            let duration = match opt_dur {
                Some(d) => d,
                None => {
                    if idx + 1 < timeline.len() {
                        timeline[idx + 1].0 - onset
                    } else {
                        length.0 - onset
                    }
                }
            };
            final_timeline.push((onset, duration, x0, x1));
        }

        // Walk and group
        let mut idx = 0;
        while idx < final_timeline.len() {
            let (onset, dur, x0, x1) = final_timeline[idx];
            if let Some((n, _m_val)) = tuplet_factor(dur) {
                let mut group = vec![(onset, dur, x0, x1)];
                let mut accumulated_span = dur;
                let mut j = idx + 1;
                while j < final_timeline.len() {
                    let (next_onset, next_dur, next_x0, next_x1) = final_timeline[j];
                    let prev_item = group.last().unwrap();
                    let gapless = next_onset == prev_item.0 + prev_item.1;
                    let same_n = tuplet_factor(next_dur).map(|(next_n, _)| next_n) == Some(n);
                    if gapless && same_n {
                        group.push((next_onset, next_dur, next_x0, next_x1));
                        accumulated_span += next_dur;
                        j += 1;
                        if odd_part(accumulated_span) == 1 {
                            break;
                        }
                    } else {
                        break;
                    }
                }

                // Compute x0, x1 for the mark
                let x0_mark = group.iter().map(|item| item.2).fold(f32::INFINITY, f32::min);
                let x1_mark = group.iter().map(|item| item.3).fold(f32::NEG_INFINITY, f32::max);

                // Compute bracket
                let bracket = !beams.iter().any(|b| {
                    b.voice == v.index && b.x0 <= x0_mark + 1.2 && b.x1 >= x1_mark - 1.2
                });

                // Compute y
                let mut mark_y = -1.0_f32;
                for s in &stems {
                    if s.x >= x0_mark - 0.01 && s.x <= x1_mark + 0.01 {
                        let stem_top = s.y0.min(s.y1);
                        mark_y = mark_y.min(stem_top - 0.75);
                    }
                }
                for b in &beams {
                    if b.x1 >= x0_mark - 0.01 && b.x0 <= x1_mark + 0.01 {
                        mark_y = mark_y.min(b.y - 0.75);
                    }
                }
                for g in &glyphs {
                    if matches!(g.glyph, Glyph::NoteheadWhole | Glyph::NoteheadHalf | Glyph::NoteheadBlack) {
                        if g.x >= x0_mark - 0.01 && g.x <= x1_mark + 0.01 {
                            mark_y = mark_y.min(g.y - 0.75);
                        }
                    }
                }

                tuplets.push(TupletMark {
                    x0: x0_mark,
                    x1: x1_mark,
                    y: mark_y,
                    n,
                    bracket,
                    voice: v.index,
                });

                idx = j;
            } else {
                idx += 1;
            }
        }
    }

    // Tie arcs: a note marked tie_to_next, to the matching pitch of the next note.
    let mut ties = Vec::new();
    for v in &voices {
        let notes: Vec<&Note> = v.elements.iter().filter_map(|e| match e {
            Element::Note(n) => Some(n),
            _ => None,
        }).collect();
        for w in notes.windows(2) {
            let (a, b) = (w[0], w[1]);
            if !a.tie_to_next {
                continue;
            }
            let (head, _, _, _) = classify(a.duration.0);
            let x0 = sp.x(a.onset) + m.notehead_width(head);
            let x1 = sp.x(b.onset);
            for pa in a.pitches.iter() {
                if b.pitches.iter().any(|pb| pb.midi() == pa.midi()) {
                    let y = pitch_y(change_at(staff.clef, &clef_changes, a.onset), *pa);
                    ties.push(TieArc { x0, x1, y, up: y < 2.0, voice: v.index });
                }
            }
        }
    }

    // Glissando lines
    let mut glisses = Vec::new();
    for v in &voices {
        for w in v.elements.windows(2) {
            if let (Element::Note(a), Element::Note(b)) = (&w[0], &w[1]) {
                if a.gliss_to_next {
                    if let (Some(pa), Some(pb)) = (a.pitches.first(), b.pitches.first()) {
                        let (head, _, _, _) = classify(a.duration.0);
                        let x0 = sp.x(a.onset) + m.notehead_width(head) + 0.3;
                        let y0 = pitch_y(change_at(staff.clef, &clef_changes, a.onset), *pa);
                        let x1 = sp.x(b.onset) - 0.3;
                        let y1 = pitch_y(change_at(staff.clef, &clef_changes, b.onset), *pb);
                        glisses.push(GlissLine { x0, y0, x1, y1, voice: v.index });
                    }
                }
            }
        }
    }

    // Technique texts, snapped to measure boundaries like other staff events
    // (last text at a bar wins, matching the replace-on-insert UI; events past
    // the clip are dropped).
    let mut texts_by_bar = std::collections::BTreeMap::new();
    for ev in &staff.events {
        if let crate::staff::StaffEventKind::TechniqueText(text) = &ev.kind {
            let snapped = meter.bar_ceil(ev.onset);
            if snapped.0 <= length.0 {
                texts_by_bar.insert(snapped.0, text.clone());
            }
        }
    }
    for (b, text) in texts_by_bar {
        texts.push(TextLabel {
            x: sp.x(MusicalTime(b)),
            y: TECH_TEXT_Y,
            text,
            voice: None,
        });
    }

    let width = sp.x(end) + 3.0;
    StaffLayout { width, glyphs, stems, ledgers, hit_rects, rests, barlines, beams, ties, texts, glisses, tuplets }
}

/// Fixed-grid x (staff spaces) for an onset, ignoring inserts (test reference
/// for [`Spacing::fixed`]).
#[cfg(test)]
fn proportional_x(onset: MusicalTime) -> f32 {
    NOTES_START + onset.as_quarters_f64() as f32 * QUARTER_WIDTH
}

/// Vertical position (staff spaces, `y=0` top line) of a pitch in a clef.
pub fn pitch_y(clef: Clef, pitch: Pitch) -> f32 {
    if clef == Clef::Percussion {
        return crate::drums::drum_y(pitch.midi());
    }
    // (reference diatonic, y of that reference line)
    let (ref_dia, ref_y) = match clef {
        Clef::Treble => (32, 3.0),   // G4 on the 2nd line from the bottom
        Clef::Bass => (24, 1.0),     // F3 on the 4th line from the bottom
        Clef::Alto => (28, 2.0),     // C4 on the middle line
        Clef::Tenor => (28, 1.0),    // C4 on the 4th line from the bottom
        Clef::Percussion => (28, 2.0),
    };
    ref_y - (pitch.diatonic() - ref_dia) as f32 * 0.5
}

/// Factoring rule for tuplet durations:
/// Reduces `dur` to lowest terms `p/q`, lets `n` be the odd part of `q`.
/// If `n == 1`, returns `None`.
/// Else, returns `Some((n, m))` where `m` is the largest power of two strictly less than `n`.
/// Non-positive durations return `None`.
pub fn tuplet_factor(dur: Rational64) -> Option<(u32, u32)> {
    if *dur.numer() <= 0 {
        return None;
    }
    let mut q = *dur.denom();
    while q % 2 == 0 {
        q /= 2;
    }
    if q == 1 {
        None
    } else {
        if q > u32::MAX as i64 {
            return None;
        }
        let n = q as u32;
        let m = 1 << (31 - (n - 1).leading_zeros());
        Some((n, m))
    }
}

/// Notehead glyph, flag count, augmentation dots, and whether the note has a
/// stem, from a duration in quarter notes.
pub fn classify(dur: Rational64) -> (Glyph, u8, u8, bool) {
    let target_dur = if let Some((n, m)) = tuplet_factor(dur) {
        dur * Rational64::new(n as i64, m as i64)
    } else {
        dur
    };
    let bases: [(Rational64, Glyph, u8, bool); 7] = [
        (Rational64::new(4, 1), Glyph::NoteheadWhole, 0, false),
        (Rational64::new(2, 1), Glyph::NoteheadHalf, 0, true),
        (Rational64::new(1, 1), Glyph::NoteheadBlack, 0, true),
        (Rational64::new(1, 2), Glyph::NoteheadBlack, 1, true), // eighth
        (Rational64::new(1, 4), Glyph::NoteheadBlack, 2, true), // sixteenth
        (Rational64::new(1, 8), Glyph::NoteheadBlack, 3, true), // thirty-second
        (Rational64::new(1, 16), Glyph::NoteheadBlack, 4, true), // sixty-fourth
    ];
    let dot_mults = [
        (0u8, Rational64::new(1, 1)),
        (1, Rational64::new(3, 2)),
        (2, Rational64::new(7, 4)),
    ];
    for (base, head, flags, stemmed) in bases {
        for (dots, mult) in dot_mults {
            if target_dur == base * mult {
                return (head, flags, dots, stemmed);
            }
        }
    }
    (Glyph::NoteheadBlack, 0, 0, true) // fallback (e.g. irregular tuplet member)
}

fn percussion_head(shape: crate::drums::HeadShape, base: Glyph) -> Glyph {
    use crate::drums::HeadShape;
    match shape {
        HeadShape::Normal => base,
        HeadShape::X => match base {
            Glyph::NoteheadWhole => Glyph::NoteheadDiamondWhole,
            Glyph::NoteheadHalf => Glyph::NoteheadDiamondHalf,
            _ => Glyph::NoteheadXBlack,
        },
        HeadShape::CircleX => Glyph::NoteheadCircleX,
        HeadShape::Diamond => match base {
            Glyph::NoteheadWhole => Glyph::NoteheadDiamondWhole,
            Glyph::NoteheadHalf => Glyph::NoteheadDiamondHalf,
            _ => Glyph::NoteheadDiamondBlack,
        },
    }
}

fn rest_glyph(dur: MusicalDuration) -> (Glyph, f32) {
    let (head, _, _, _) = classify(dur.0);
    match head {
        Glyph::NoteheadWhole => (Glyph::RestWhole, 1.0), // hangs from the line below the top
        Glyph::NoteheadHalf => (Glyph::RestHalf, 2.0),   // sits on the middle line
        _ => match classify(dur.0).1 {
            0 => (Glyph::RestQuarter, 2.0),
            1 => (Glyph::Rest8th, 2.0),
            _ => (Glyph::Rest16th, 2.0),
        },
    }
}

/// Barline onsets: measure starts from `0` while `< length` (per the meter map).
pub fn measure_starts(meter: &MeterMap, length: MusicalDuration) -> Vec<MusicalTime> {
    let total = length.0;
    let mut out = Vec::new();
    let mut t = Rational64::from_integer(0);
    let mut guard = 0;
    while t < total && guard < 100_000 {
        out.push(MusicalTime(t));
        let mlen = measure_len(meter, t);
        if mlen <= Rational64::from_integer(0) {
            break;
        }
        t += mlen;
        guard += 1;
    }
    out
}

fn meter_at(meter: &MeterMap, at: Rational64) -> (u8, u8) {
    meter.meter_at(at)
}

fn measure_len(meter: &MeterMap, at: Rational64) -> Rational64 {
    meter.measure_len_at(at)
}

fn is_multiple(t: Rational64, d: Rational64) -> bool {
    d != Rational64::from_integer(0) && (t / d).is_integer()
}

/// Rests filling a voice's gaps within `[0, length)`, as (onset, glyph, y).
fn voice_rests(voice: &Voice, length: MusicalDuration, meter: &MeterMap) -> Vec<(MusicalTime, Glyph, f32)> {
    let mut occ: Vec<(Rational64, Rational64)> =
        voice.elements.iter().map(|e| (e.onset().0, e.onset().0 + e.duration().0)).collect();
    occ.sort_by_key(|x| x.0);

    let total = length.0;
    let mut out = Vec::new();
    let mut t = Rational64::from_integer(0);
    for (s, e) in occ {
        if s > t {
            decompose_gap(t, s.min(total), meter, &mut out);
        }
        if e > t {
            t = e;
        }
        if t >= total {
            break;
        }
    }
    if t < total {
        decompose_gap(t, total, meter, &mut out);
    }
    out
}

fn decompose_gap(start: Rational64, end: Rational64, meter: &MeterMap, out: &mut Vec<(MusicalTime, Glyph, f32)>) {
    if end <= start {
        return;
    }
    // split the gap at measure boundaries so no rest crosses a barline
    let mut seg_start = start;
    for ms in measure_starts(meter, MusicalDuration(end)) {
        if ms.0 > seg_start && ms.0 < end {
            decompose_segment(seg_start, ms.0, meter, out);
            seg_start = ms.0;
        }
    }
    decompose_segment(seg_start, end, meter, out);
}

fn odd_part(val: Rational64) -> i64 {
    let mut q = *val.denom();
    while q % 2 == 0 {
        q /= 2;
    }
    q.abs()
}

fn decompose_segment(start: Rational64, end: Rational64, meter: &MeterMap, out: &mut Vec<(MusicalTime, Glyph, f32)>) {
    if end <= start {
        return;
    }
    // a full measure of rest is conventionally a whole rest
    let mlen = measure_len(meter, start);
    if is_multiple(start, mlen) && end - start == mlen {
        out.push((MusicalTime(start), Glyph::RestWhole, 1.0));
        return;
    }
    let durs = [
        Rational64::new(2, 1),
        Rational64::new(1, 1),
        Rational64::new(1, 2),
        Rational64::new(1, 4),
    ];
    let mut t = start;
    let mut guard = 0;
    while t < end && guard < 1000 {
        let rem = end - t;
        let mut d = durs.into_iter().find(|d| *d <= rem && is_multiple(t, *d));
        if d.is_none() {
            let mut n = odd_part(t);
            if n == 1 {
                n = odd_part(rem);
            }
            if n > 1 {
                if let Some((n_val, m_val)) = tuplet_factor(Rational64::new(1, n)) {
                    let scale = Rational64::new(m_val as i64, n_val as i64);
                    d = durs.into_iter()
                        .map(|x| x * scale)
                        .find(|sd| *sd <= rem && is_multiple(t, *sd));
                }
            }
        }
        let d = d.unwrap_or(rem);
        let (glyph, y) = rest_glyph(MusicalDuration(d));
        out.push((MusicalTime(t), glyph, y));
        t += d;
        guard += 1;
    }
}

/// A lone stemmed note: pitch-based direction for a single voice, fixed
/// (v0 up / v1 down) for multi-voice; a beamable note alone keeps its flag.
fn emit_single(
    c: &StemCand,
    voice_count: usize,
    m: &FontMetrics,
    stems: &mut Vec<StemLine>,
    glyphs: &mut Vec<GlyphInstance>,
    stem_dirs: &mut HashMap<(u8, Rational64), bool>,
) {
    let up = if voice_count > 1 { c.voice.is_multiple_of(2) } else { (c.top + c.bottom) / 2.0 > 2.0 };
    stem_dirs.insert((c.voice, c.onset), up);
    let (sx, y0, y1) = if up {
        (c.x + c.nw - m.stem_thickness, c.bottom, c.top - STEM_LENGTH)
    } else {
        (c.x, c.top, c.bottom + STEM_LENGTH)
    };
    stems.push(StemLine { x: sx, y0, y1, voice: c.voice });
    if c.flags > 0 {
        let fy = if up { c.top - STEM_LENGTH } else { c.bottom + STEM_LENGTH };
        glyphs.push(GlyphInstance { glyph: flag_glyph(c.flags, up), x: sx, y: fy, voice: Some(c.voice) });
    }
}

/// A run of >=2 beamable notes: stems to a shared horizontal beam, no flags.
/// Each beam level (eighth, sixteenth, ...) spans the maximal consecutive notes
/// that reach that level; a note isolated at a level gets a partial beamlet
/// pointing back toward the beat, so mixed runs (8th + 16ths) read correctly.
fn emit_beam_group(
    run: &[StemCand],
    m: &FontMetrics,
    stems: &mut Vec<StemLine>,
    beams: &mut Vec<BeamLine>,
    stem_dirs: &mut HashMap<(u8, Rational64), bool>,
) {
    let avg = run.iter().map(|c| (c.top + c.bottom) / 2.0).sum::<f32>() / run.len() as f32;
    let up = avg > 2.0;
    let beam_y = if up {
        run.iter().map(|c| c.top).fold(f32::INFINITY, f32::min) - STEM_LENGTH
    } else {
        run.iter().map(|c| c.bottom).fold(f32::NEG_INFINITY, f32::max) + STEM_LENGTH
    };
    let voice = run[0].voice;
    let dir = if up { 1.0 } else { -1.0 };

    // stems + per-note stem x
    let mut sx = Vec::with_capacity(run.len());
    for c in run {
        stem_dirs.insert((c.voice, c.onset), up);
        let x = if up { c.x + c.nw - m.stem_thickness } else { c.x };
        let (y0, y1) = if up { (c.bottom, beam_y) } else { (c.top, beam_y) };
        stems.push(StemLine { x, y0, y1, voice: c.voice });
        sx.push(x);
    }

    let max_flags = run.iter().map(|c| c.flags).max().unwrap_or(1);
    for level in 1..=max_flags {
        let y = beam_y + (level as f32 - 1.0) * BEAM_GAP * dir;
        let mut k = 0;
        while k < run.len() {
            if run[k].flags < level {
                k += 1;
                continue;
            }
            let start = k;
            while k < run.len() && run[k].flags >= level {
                k += 1;
            }
            if k - start >= 2 {
                beams.push(BeamLine { x0: sx[start], x1: sx[k - 1], y, voice });
            } else {
                // isolated at this level: a partial beamlet toward the beat
                let s = sx[start];
                let (x0, x1) = if start > 0 { (s - BEAMLET, s) } else { (s, s + BEAMLET) };
                beams.push(BeamLine { x0, x1, y, voice });
            }
        }
    }
}

fn ts_digits(n: u8) -> Vec<u8> {
    n.to_string().bytes().map(|b| b - b'0').collect()
}

/// Stacked numerator/denominator time-signature digits centered at `x`.
fn push_time_sig(glyphs: &mut Vec<GlyphInstance>, num: u8, den: u8, x: f32) {
    let nd = ts_digits(num);
    let dd = ts_digits(den);
    let center = x + nd.len().max(dd.len()) as f32 * TS_DIGIT_W / 2.0;
    for (row, y) in [(nd, 1.0_f32), (dd, 3.0_f32)] {
        let start = center - row.len() as f32 * TS_DIGIT_W / 2.0;
        for (i, d) in row.iter().enumerate() {
            glyphs.push(GlyphInstance {
                glyph: Glyph::time_sig_digit(*d),
                x: start + i as f32 * TS_DIGIT_W,
                y,
                voice: None,
            });
        }
    }
}

/// The beat unit used for beam grouping, from the active time signature: a dotted
/// value for compound meters (6/8, 9/8, ...), else the denominator value.
fn beam_beat(meter: &MeterMap, at: Rational64) -> Rational64 {
    let (num, den) = meter_at(meter, at);
    let base = Rational64::new(4, den.max(1) as i64);
    if den >= 8 && num % 3 == 0 {
        base * Rational64::from_integer(3)
    } else if den <= 4 {
        base
    } else {
        base * Rational64::from_integer(2)
    }
}

fn clef_glyph(c: Clef) -> Glyph {
    match c {
        Clef::Treble => Glyph::GClef,
        Clef::Bass => Glyph::FClef,
        Clef::Alto | Clef::Tenor => Glyph::CClef,
        Clef::Percussion => Glyph::PercussionClef,
    }
}

/// Cue-size clef for a mid-staff change (percussion has no cue variant; the
/// full-size glyph stands in).
fn clef_change_glyph(c: Clef) -> Glyph {
    match c {
        Clef::Treble => Glyph::GClefChange,
        Clef::Bass => Glyph::FClefChange,
        Clef::Alto | Clef::Tenor => Glyph::CClefChange,
        Clef::Percussion => Glyph::PercussionClef,
    }
}

fn clef_y(c: Clef) -> f32 {
    match c {
        Clef::Treble => 3.0,
        Clef::Bass => 1.0,
        Clef::Alto => 2.0,
        Clef::Tenor => 1.0,
        Clef::Percussion => 2.0,
    }
}

/// Glyph for an alteration; 0 is a natural (the caller decides *whether* an
/// accidental is shown — see [`accidental_plan`]).
fn accidental_glyph(alter: i8) -> Glyph {
    match alter {
        2 => Glyph::AccidentalDoubleSharp,
        1 => Glyph::AccidentalSharp,
        -1 => Glyph::AccidentalFlat,
        -2 => Glyph::AccidentalDoubleFlat,
        _ => Glyph::AccidentalNatural,
    }
}

/// Number of accidentals a key signature draws (0..=7).
fn key_acc_count(key: KeySignature) -> usize {
    (key.fifths.unsigned_abs() as usize).min(7)
}

/// The key's base alteration for a step (+1 in sharp keys' sharped steps, ...).
fn key_alter(key: KeySignature, step: Step) -> i8 {
    key.alter_of(step)
}

/// Horizontal room the key signature needs (0 when nothing is drawn).
fn key_sig_width(clef: Clef, key: KeySignature) -> f32 {
    let n = key_acc_count(key);
    if clef == Clef::Percussion || n == 0 {
        0.0
    } else {
        n as f32 * KEY_ACC_W + KEY_SIG_PAD
    }
}

/// y of the `i`-th key-signature accidental in a clef, standard engraving
/// positions. Tenor sharps have their own pattern (F#/G# drop an octave to
/// stay on the staff); everything else is the treble pattern shifted by the
/// clef's offset.
fn key_acc_y(clef: Clef, i: usize, sharps: bool) -> f32 {
    const SHARPS_TREBLE: [f32; 7] = [0.0, 1.5, -0.5, 1.0, 2.5, 0.5, 2.0];
    const FLATS_TREBLE: [f32; 7] = [2.0, 0.5, 2.5, 1.0, 3.0, 1.5, 3.5];
    const SHARPS_TENOR: [f32; 7] = [3.0, 1.0, 2.5, 0.5, 2.0, 0.0, 1.5];
    if clef == Clef::Tenor && sharps {
        return SHARPS_TENOR[i];
    }
    let offset = match clef {
        Clef::Treble => 0.0,
        Clef::Bass => 1.0,
        Clef::Alto => 0.5,
        Clef::Tenor => -0.5,
        Clef::Percussion => 0.0,
    };
    (if sharps { SHARPS_TREBLE[i] } else { FLATS_TREBLE[i] }) + offset
}

/// Key-signature accidentals as staff furniture starting at `x0`.
/// Percussion staves draw no key signature.
fn push_key_sig(glyphs: &mut Vec<GlyphInstance>, clef: Clef, key: KeySignature, x0: f32) {
    if clef == Clef::Percussion {
        return;
    }
    let sharps = key.fifths > 0;
    let glyph = if sharps { Glyph::AccidentalSharp } else { Glyph::AccidentalFlat };
    for i in 0..key_acc_count(key) {
        glyphs.push(GlyphInstance {
            glyph,
            x: x0 + i as f32 * KEY_ACC_W,
            y: key_acc_y(clef, i, sharps),
            voice: None,
        });
    }
}

/// Which pitches of which notes get a visible accidental: per staff, walk all
/// notes in onset order across every voice with a per-measure accidental state
/// seeded from the key in effect (default key + key changes). A glyph is
/// emitted only where the written alteration differs from the effective state
/// (a natural when the state says otherwise and the pitch is unaltered); the
/// state then remembers it for the rest of the measure. Percussion staves act
/// as C major.
fn accidental_plan(
    staff: &Staff,
    meter: &MeterMap,
    length: MusicalDuration,
    key_changes: &[(MusicalTime, KeySignature)],
    hidden: &HashSet<u8>,
) -> HashMap<NoteId, Vec<Option<Glyph>>> {
    // Drums never draw accidentals: the spelled pitch is just a MIDI-key carrier.
    if staff.clef == Clef::Percussion {
        return HashMap::new();
    }
    let mut notes: Vec<(u8, &Note)> = Vec::new();
    for v in staff.voices.values() {
        if hidden.contains(&v.index) {
            continue;
        }
        for el in &v.elements {
            if let Element::Note(n) = el {
                notes.push((v.index, n));
            }
        }
    }
    notes.sort_by(|a, b| a.1.onset.0.cmp(&b.1.onset.0).then(a.0.cmp(&b.0)));

    let starts = measure_starts(meter, length);
    let mut next_start = 0;
    let mut state: HashMap<(Step, i8), i8> = HashMap::new();
    let mut plan = HashMap::new();
    for (_, n) in notes {
        while next_start < starts.len() && starts[next_start].0 <= n.onset.0 {
            state.clear();
            next_start += 1;
        }
        let key = change_at(staff.default_key, key_changes, n.onset);
        let mut per = Vec::with_capacity(n.pitches.len());
        for p in &n.pitches {
            let effective = state.get(&(p.step, p.octave)).copied().unwrap_or_else(|| key_alter(key, p.step));
            if p.alter != effective {
                per.push(Some(accidental_glyph(p.alter)));
                state.insert((p.step, p.octave), p.alter);
            } else {
                per.push(None);
            }
        }
        plan.insert(n.id, per);
    }
    plan
}

fn flag_glyph(flags: u8, up: bool) -> Glyph {
    match (flags, up) {
        (1, true) => Glyph::Flag8thUp,
        (1, false) => Glyph::Flag8thDown,
        (2, true) => Glyph::Flag16thUp,
        (2, false) => Glyph::Flag16thDown,
        (3, true) => Glyph::Flag32ndUp,
        (3, false) => Glyph::Flag32ndDown,
        (_, true) => Glyph::Flag64thUp,
        (_, false) => Glyph::Flag64thDown,
    }
}

/// Append ledger lines for a notehead at `y` (staff-relative), if it sits above
/// or below the five staff lines.
fn ledger_lines(y: f32, x: f32, nw: f32, out: &mut Vec<LedgerLine>) {
    let lx = x - LEDGER_EXT;
    let lw = nw + 2.0 * LEDGER_EXT;
    if y < 0.0 {
        for k in 1..=(-y).floor() as i32 {
            out.push(LedgerLine { x: lx, y: -(k as f32), width: lw });
        }
    } else if y > 4.0 {
        for k in 5..=y.floor() as i32 {
            out.push(LedgerLine { x: lx, y: k as f32, width: lw });
        }
    }
}

/// A stable, human-readable dump for golden tests.
pub fn to_debug(layout: &Layout) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(s, "layout width={:.2} staves={}", layout.width, layout.staves.len());
    for (i, ps) in layout.staves.iter().enumerate() {
        let _ = writeln!(s, "staff {i} y_offset={:.2} width={:.2}", ps.y_offset, ps.staff.width);
        for g in &ps.staff.glyphs {
            let _ = writeln!(s, "  glyph {} x={:.2} y={:.2} voice={:?}", g.glyph.smufl_name(), g.x, g.y, g.voice);
        }
        for st in &ps.staff.stems {
            let _ = writeln!(s, "  stem x={:.2} y0={:.2} y1={:.2} voice={}", st.x, st.y0, st.y1, st.voice);
        }
        for l in &ps.staff.ledgers {
            let _ = writeln!(s, "  ledger x={:.2} y={:.2} w={:.2}", l.x, l.y, l.width);
        }
        for h in &ps.staff.hit_rects {
            let _ = writeln!(s, "  hit x={:.2} y={:.2} w={:.2} h={:.2} note={}", h.x, h.y, h.w, h.h, h.note.0);
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{NoteId, VoiceId};
    use crate::note::Note;
    use crate::pitch::Step;
    use crate::staff::Voice;
    use crate::timing::MusicalTime;
    use indexmap::IndexMap;

    fn p(step: Step, alter: i8, octave: i8) -> Pitch {
        Pitch::new(step, alter, octave)
    }

    #[test]
    fn treble_reference_positions() {
        assert_eq!(pitch_y(Clef::Treble, p(Step::G, 0, 4)), 3.0); // 2nd line up
        assert_eq!(pitch_y(Clef::Treble, p(Step::B, 0, 4)), 2.0); // middle line
        assert_eq!(pitch_y(Clef::Treble, p(Step::E, 0, 4)), 4.0); // bottom line
        assert_eq!(pitch_y(Clef::Treble, p(Step::F, 0, 5)), 0.0); // top line
        assert_eq!(pitch_y(Clef::Treble, p(Step::C, 0, 4)), 5.0); // middle C, 1 ledger below
    }

    #[test]
    fn bass_middle_c_is_above_staff() {
        assert_eq!(pitch_y(Clef::Bass, p(Step::F, 0, 3)), 1.0); // F3 on 4th line
        assert_eq!(pitch_y(Clef::Bass, p(Step::C, 0, 4)), -1.0); // middle C, 1 ledger above
    }

    #[test]
    fn classify_durations() {
        use crate::timing::MusicalDuration as D;
        assert_eq!(classify(D::quarters(4).0), (Glyph::NoteheadWhole, 0, 0, false));
        assert_eq!(classify(D::quarters(2).0), (Glyph::NoteheadHalf, 0, 0, true));
        assert_eq!(classify(D::quarters(1).0), (Glyph::NoteheadBlack, 0, 0, true));
        assert_eq!(classify(D::frac(1, 2).0), (Glyph::NoteheadBlack, 1, 0, true)); // eighth
        assert_eq!(classify(D::frac(1, 4).0), (Glyph::NoteheadBlack, 2, 0, true)); // sixteenth
        assert_eq!(classify(D::frac(1, 8).0), (Glyph::NoteheadBlack, 3, 0, true)); // 32nd
        assert_eq!(classify(D::frac(1, 16).0), (Glyph::NoteheadBlack, 4, 0, true)); // 64th
        assert_eq!(classify(D::frac(3, 2).0), (Glyph::NoteheadBlack, 0, 1, true)); // dotted quarter
        assert_eq!(classify(D::quarters(3).0), (Glyph::NoteheadHalf, 0, 1, true)); // dotted half
    }

    #[test]
    fn tuplet_factoring() {
        use crate::timing::MusicalDuration as D;
        assert_eq!(tuplet_factor(D::frac(1, 3).0), Some((3, 2)));
        assert_eq!(tuplet_factor(D::frac(2, 3).0), Some((3, 2)));
        assert_eq!(tuplet_factor(D::frac(1, 5).0), Some((5, 4)));
        assert_eq!(tuplet_factor(D::frac(1, 7).0), Some((7, 4)));
        assert_eq!(tuplet_factor(D::frac(1, 6).0), Some((3, 2)));
        assert_eq!(tuplet_factor(D::frac(1, 2).0), None);
        assert_eq!(tuplet_factor(D::frac(3, 8).0), None);
    }

    #[test]
    fn tuplet_classification() {
        use crate::timing::MusicalDuration as D;
        // classify(1/3) = (NoteheadBlack, 1 flag, 0 dots, stemmed)
        assert_eq!(classify(D::frac(1, 3).0), (Glyph::NoteheadBlack, 1, 0, true));
        // classify(2/3) = (NoteheadBlack, 0 flags, 0 dots, stemmed)
        assert_eq!(classify(D::frac(2, 3).0), (Glyph::NoteheadBlack, 0, 0, true));
        // classify(1/5) = (NoteheadBlack, 2 flags, 0 dots, stemmed)
        assert_eq!(classify(D::frac(1, 5).0), (Glyph::NoteheadBlack, 2, 0, true));

        // Dotted-collapse ambiguity case:
        // 1/2 * 3/2 * 2/3 = 1/2 -> plain eighth (accepted dotted-collapse ambiguity)
        let dotted_collapse = Rational64::new(1, 2) * Rational64::new(3, 2) * Rational64::new(2, 3);
        assert_eq!(dotted_collapse, Rational64::new(1, 2));
        assert_eq!(classify(dotted_collapse), (Glyph::NoteheadBlack, 1, 0, true));
    }

    fn staff_one_voice(clef: Clef, notes: Vec<Note>) -> Staff {
        let mut voices = IndexMap::new();
        voices.insert(VoiceId(0), Voice { index: 0, elements: notes.into_iter().map(Element::Note).collect() });
        Staff { clef, voices, ..Default::default() }
    }

    #[test]
    fn accidental_sits_left_of_notehead_and_stem_direction() {
        let n = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 1, 4)); // C#4
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![n]), MusicalDuration::quarters(1), &MeterMap::default(), &FontMetrics::default());

        let head = sl.glyphs.iter().find(|g| g.glyph == Glyph::NoteheadBlack).unwrap();
        let acc = sl.glyphs.iter().find(|g| g.glyph == Glyph::AccidentalSharp).unwrap();
        assert!(acc.x < head.x, "accidental should be left of the notehead");
        assert_eq!(head.y, 5.0); // middle C
        // C4 is below the middle line -> stem up
        assert_eq!(sl.stems.len(), 1);
        assert!(sl.stems[0].y1 < sl.stems[0].y0, "up-stem rises (smaller y)");
    }

    #[test]
    fn fixed_grid_spacing_is_proportional() {
        // Two sixteenths a 16th apart sit exactly proportional_x apart, regardless
        // of neighbors (no column reflow).
        let a = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::frac(1, 4), p(Step::C, 0, 5));
        let b = Note::single(NoteId(2), MusicalTime::frac(1, 4), MusicalDuration::frac(1, 4), p(Step::C, 0, 5));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![a, b]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        let xs: Vec<f32> = sl.glyphs.iter().filter(|g| g.glyph == Glyph::NoteheadBlack).map(|g| g.x).collect();
        assert_eq!(xs.len(), 2);
        let expect = proportional_x(MusicalTime::frac(1, 4)) - proportional_x(MusicalTime::ZERO);
        assert!(((xs[1] - xs[0]).abs() - expect).abs() < 1e-3);
    }

    #[test]
    fn middle_c_gets_one_ledger_line() {
        let n = Note::single(NoteId(7), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 4));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![n]), MusicalDuration::quarters(1), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(sl.ledgers.len(), 1);
        assert_eq!(sl.ledgers[0].y, 5.0);
        // a hit rect was produced for picking
        assert_eq!(sl.hit_rects.len(), 1);
        assert_eq!(sl.hit_rects[0].note, NoteId(7));
    }

    #[test]
    fn two_voices_use_fixed_stem_directions() {
        let mut voices = IndexMap::new();
        voices.insert(
            VoiceId(0),
            Voice {
                index: 0,
                elements: vec![Element::Note(Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::G, 0, 5)))],
            },
        );
        voices.insert(
            VoiceId(1),
            Voice {
                index: 1,
                elements: vec![Element::Note(Note::single(NoteId(2), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 4)))],
            },
        );
        let staff = Staff { clef: Clef::Treble, voices, ..Default::default() };
        let sl = layout_staff(&staff, MusicalDuration::quarters(1), &MeterMap::default(), &FontMetrics::default());
        let v0 = sl.stems.iter().find(|s| s.voice == 0).unwrap();
        let v1 = sl.stems.iter().find(|s| s.voice == 1).unwrap();
        assert!(v0.y1 < v0.y0, "voice 0 stems up regardless of pitch");
        assert!(v1.y1 > v1.y0, "voice 1 stems down regardless of pitch");
    }

    #[test]
    fn hidden_voice_is_omitted_from_layout() {
        use crate::clip::{Part, PartKind};
        use crate::ids::PartId;
        let mut voices = IndexMap::new();
        voices.insert(
            VoiceId(0),
            Voice { index: 0, elements: vec![Element::Note(Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::G, 0, 5)))] },
        );
        voices.insert(
            VoiceId(1),
            Voice { index: 1, elements: vec![Element::Note(Note::single(NoteId(2), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 4)))] },
        );
        let staff = Staff { clef: Clef::Treble, voices, ..Default::default() };
        let mut parts = IndexMap::new();
        parts.insert(PartId(1), Part { name: "a".into(), kind: PartKind::Pitched, voice_count: 2, staff });
        let clip = Clip {
            name: "t".into(),
            meter_map: MeterMap::default(),
            length: MusicalDuration::quarters(1),
            parts,
            default_binding: vec![],
        };

        // Nothing hidden: both notes have hit rects.
        let all = layout_clip(&clip, &FontMetrics::default(), 1.0, &HashSet::new());
        let notes = |l: &Layout| -> Vec<u64> { l.staves[0].staff.hit_rects.iter().map(|h| h.note.0).collect() };
        assert_eq!({ let mut v = notes(&all); v.sort(); v }, vec![1, 2]);

        // Hiding voice 1 of part 1 drops only NoteId(2); voice 0's note stays.
        let hidden: HashSet<(PartId, u8)> = [(PartId(1), 1)].into_iter().collect();
        let some = layout_clip(&clip, &FontMetrics::default(), 1.0, &hidden);
        assert_eq!(notes(&some), vec![1]);
        // The hidden index scoped to a different part leaves this staff intact.
        let other: HashSet<(PartId, u8)> = [(PartId(2), 1)].into_iter().collect();
        let untouched = layout_clip(&clip, &FontMetrics::default(), 1.0, &other);
        assert_eq!({ let mut v = notes(&untouched); v.sort(); v }, vec![1, 2]);
    }

    fn is_flag(g: Glyph) -> bool {
        matches!(g, Glyph::Flag8thUp | Glyph::Flag8thDown | Glyph::Flag16thUp | Glyph::Flag16thDown)
    }

    #[test]
    fn two_eighths_in_a_beat_are_beamed() {
        let a = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::frac(1, 2), p(Step::C, 0, 5));
        let b = Note::single(NoteId(2), MusicalTime::frac(1, 2), MusicalDuration::frac(1, 2), p(Step::D, 0, 5));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![a, b]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(sl.beams.len(), 1, "one primary beam");
        assert_eq!(sl.stems.len(), 2);
        assert_eq!(sl.glyphs.iter().filter(|g| is_flag(g.glyph)).count(), 0, "no flags when beamed");
    }

    #[test]
    fn lone_eighth_keeps_its_flag() {
        // an eighth then a quarter in the next beat: not beamable together
        let a = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::frac(1, 2), p(Step::C, 0, 5));
        let b = Note::single(NoteId(2), MusicalTime::quarters(1), MusicalDuration::quarters(1), p(Step::D, 0, 5));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![a, b]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(sl.beams.len(), 0);
        assert_eq!(sl.glyphs.iter().filter(|g| is_flag(g.glyph)).count(), 1);
    }

    #[test]
    fn four_sixteenths_get_two_beams() {
        let notes: Vec<Note> = (0..4)
            .map(|i| Note::single(NoteId(i as u64 + 1), MusicalTime::frac(i, 4), MusicalDuration::frac(1, 4), p(Step::C, 0, 5)))
            .collect();
        let sl = layout_staff(&staff_one_voice(Clef::Treble, notes), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(sl.beams.len(), 2, "primary + secondary beam for sixteenths");
        assert_eq!(sl.stems.len(), 4);
        assert_eq!(sl.glyphs.iter().filter(|g| is_flag(g.glyph)).count(), 0);
    }

    #[test]
    fn mixed_run_gets_a_partial_beamlet() {
        // eighth + sixteenth in one beat: primary beam over both + a short
        // beamlet on the sixteenth (so 2 beams, the second much shorter).
        let a = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::frac(1, 2), p(Step::C, 0, 5));
        let b = Note::single(NoteId(2), MusicalTime::frac(1, 2), MusicalDuration::frac(1, 4), p(Step::D, 0, 5));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![a, b]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(sl.beams.len(), 2);
        let mut widths: Vec<f32> = sl.beams.iter().map(|b| (b.x1 - b.x0).abs()).collect();
        widths.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!((widths[0] - BEAMLET).abs() < 1e-3, "second beam is a beamlet stub");
        assert!(widths[1] > widths[0], "primary beam spans the run");
    }

    #[test]
    fn tie_arc_between_tied_notes() {
        let mut a = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 5));
        a.tie_to_next = true;
        let b = Note::single(NoteId(2), MusicalTime::quarters(1), MusicalDuration::quarters(1), p(Step::C, 0, 5));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![a, b]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(sl.ties.len(), 1);
    }

    #[test]
    fn renders_time_signature() {
        let meter = MeterMap { points: vec![crate::clip::MeterPoint { pos: MusicalTime::ZERO, numerator: 3, denominator: 4 }] };
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![]), MusicalDuration::quarters(3), &meter, &FontMetrics::default());
        assert!(sl.glyphs.iter().any(|g| g.glyph == Glyph::TimeSig3));
        assert!(sl.glyphs.iter().any(|g| g.glyph == Glyph::TimeSig4));
    }

    #[test]
    fn compound_meter_beams_by_dotted_quarter() {
        // 6/8: six eighths group as 3 + 3 (two beam groups), not by quarter.
        let meter = MeterMap { points: vec![crate::clip::MeterPoint { pos: MusicalTime::ZERO, numerator: 6, denominator: 8 }] };
        let notes: Vec<Note> = (0..6)
            .map(|i| Note::single(NoteId(i as u64 + 1), MusicalTime::frac(i, 2), MusicalDuration::frac(1, 2), p(Step::C, 0, 5)))
            .collect();
        let sl = layout_staff(&staff_one_voice(Clef::Treble, notes), MusicalDuration::quarters(3), &meter, &FontMetrics::default());
        assert_eq!(sl.beams.len(), 2, "two groups of three eighths");
    }

    #[test]
    fn empty_voice_is_a_whole_rest_per_measure() {
        // empty voice over two 4/4 measures -> two whole rests
        let staff = staff_one_voice(Clef::Treble, vec![]);
        let sl = layout_staff(&staff, MusicalDuration::quarters(8), &MeterMap::default(), &FontMetrics::default());
        let wholes = sl.rests.iter().filter(|g| g.glyph == Glyph::RestWhole).count();
        assert_eq!(wholes, 2);
    }

    #[test]
    fn gap_decomposes_into_aligned_rests() {
        // a quarter note on beat 1 leaves beats 2,3,4 empty in 4/4 ->
        // a half rest (beats 3-4) + quarter rest (beat 2), aligned.
        let n = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 5));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![n]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        let quarters = sl.rests.iter().filter(|g| g.glyph == Glyph::RestQuarter).count();
        let halves = sl.rests.iter().filter(|g| g.glyph == Glyph::RestHalf).count();
        assert_eq!(quarters, 1, "one quarter rest on beat 2");
        assert_eq!(halves, 1, "one half rest on beats 3-4");
    }

    #[test]
    fn tuplet_rests_for_non_dyadic_gaps() {
        use crate::timing::MusicalDuration as D;
        use crate::timing::MusicalTime as T;

        // A voice with two 1/3-duration notes at onsets 0 and 2/3 (length 1 quarter):
        // the derived rests contain exactly one rest at onset 1/3 with glyph Rest8th.
        let n1 = Note::single(NoteId(1), T::quarters(0), D::frac(1, 3), p(Step::C, 0, 5));
        let n2 = Note::single(NoteId(2), T::frac(2, 3), D::frac(1, 3), p(Step::C, 0, 5));
        let staff = staff_one_voice(Clef::Treble, vec![n1, n2]);
        let sl = layout_staff(&staff, D::quarters(1), &MeterMap::default(), &FontMetrics::default());

        assert_eq!(sl.rests.len(), 1);
        assert_eq!(sl.rests[0].glyph, Glyph::Rest8th);

        // Calculate expected x:
        let spacing = Spacing {
            gutter: NOTES_START + key_sig_width(staff.clef, staff.default_key) + initial_ts_extra(&MeterMap::default()),
            inserts: boundary_inserts(std::iter::once(&staff), &MeterMap::default(), D::quarters(1)),
            quarter_width: QUARTER_WIDTH,
        };
        let expected_x = spacing.x(T::frac(1, 3));
        assert!((sl.rests[0].x - expected_x).abs() < 1e-3);

        // A voice whose single gap is 1/5 long at a 1/5-multiple onset: a Rest16th.
        // Let's place it at onset 1/5, gap size 1/5:
        // note 1: onset 0, duration 1/5
        // note 2: onset 2/5, duration 3/5
        let n3 = Note::single(NoteId(3), T::quarters(0), D::frac(1, 5), p(Step::C, 0, 5));
        let n4 = Note::single(NoteId(4), T::frac(2, 5), D::frac(3, 5), p(Step::C, 0, 5));
        let staff2 = staff_one_voice(Clef::Treble, vec![n3, n4]);
        let sl2 = layout_staff(&staff2, D::quarters(1), &MeterMap::default(), &FontMetrics::default());

        assert_eq!(sl2.rests.len(), 1);
        assert_eq!(sl2.rests[0].glyph, Glyph::Rest16th);

        let spacing2 = Spacing {
            gutter: NOTES_START + key_sig_width(staff2.clef, staff2.default_key) + initial_ts_extra(&MeterMap::default()),
            inserts: boundary_inserts(std::iter::once(&staff2), &MeterMap::default(), D::quarters(1)),
            quarter_width: QUARTER_WIDTH,
        };
        let expected_x2 = spacing2.x(T::frac(1, 5));
        assert!((sl2.rests[0].x - expected_x2).abs() < 1e-3);
    }

    #[test]
    fn barlines_at_measure_boundaries() {
        let staff = staff_one_voice(Clef::Treble, vec![]);
        let sl = layout_staff(&staff, MusicalDuration::quarters(8), &MeterMap::default(), &FontMetrics::default());
        // measure start at 4 (skipping 0) + final barline at 8 = 2 barlines
        assert_eq!(sl.barlines.len(), 2);
    }

    fn staff_keyed(clef: Clef, fifths: i8, notes: Vec<Note>) -> Staff {
        let mut s = staff_one_voice(clef, notes);
        s.default_key = KeySignature { fifths };
        s
    }

    fn is_accidental(g: Glyph) -> bool {
        matches!(
            g,
            Glyph::AccidentalSharp
                | Glyph::AccidentalFlat
                | Glyph::AccidentalNatural
                | Glyph::AccidentalDoubleSharp
                | Glyph::AccidentalDoubleFlat
        )
    }

    /// Accidental glyphs attached to notes (voice-owned), excluding the
    /// voice-less key-signature furniture.
    fn note_accidentals(sl: &StaffLayout) -> Vec<Glyph> {
        sl.glyphs.iter().filter(|g| g.voice.is_some() && is_accidental(g.glyph)).map(|g| g.glyph).collect()
    }

    #[test]
    fn tenor_clef_c4_on_fourth_line_from_bottom() {
        assert_eq!(pitch_y(Clef::Tenor, p(Step::C, 0, 4)), 1.0);
        assert_eq!(pitch_y(Clef::Alto, p(Step::C, 0, 4)), 2.0);
    }

    #[test]
    fn in_key_sharp_shows_no_accidental() {
        // F#5 in G major: the key covers it.
        let n = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::F, 1, 5));
        let sl = layout_staff(&staff_keyed(Clef::Treble, 1, vec![n]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(note_accidentals(&sl), vec![]);
    }

    #[test]
    fn out_of_key_natural_shows_natural_glyph() {
        // F natural in G major needs an explicit natural.
        let n = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::F, 0, 5));
        let sl = layout_staff(&staff_keyed(Clef::Treble, 1, vec![n]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(note_accidentals(&sl), vec![Glyph::AccidentalNatural]);
    }

    #[test]
    fn accidental_holds_within_measure_and_restates_after_barline() {
        // C major: F#4 at beat 0 and beat 1 (same bar) then F#4 in bar 2.
        let notes = vec![
            Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::F, 1, 4)),
            Note::single(NoteId(2), MusicalTime::quarters(1), MusicalDuration::quarters(1), p(Step::F, 1, 4)),
            Note::single(NoteId(3), MusicalTime::quarters(4), MusicalDuration::quarters(1), p(Step::F, 1, 4)),
        ];
        let sl = layout_staff(&staff_one_voice(Clef::Treble, notes), MusicalDuration::quarters(8), &MeterMap::default(), &FontMetrics::default());
        // one sharp in bar 1 (held for the repeat), restated in bar 2
        assert_eq!(note_accidentals(&sl), vec![Glyph::AccidentalSharp, Glyph::AccidentalSharp]);
    }

    #[test]
    fn accidental_state_is_octave_specific() {
        // F#4 then F#5 in the same bar: different octaves each need the sharp.
        let notes = vec![
            Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::F, 1, 4)),
            Note::single(NoteId(2), MusicalTime::quarters(1), MusicalDuration::quarters(1), p(Step::F, 1, 5)),
        ];
        let sl = layout_staff(&staff_one_voice(Clef::Treble, notes), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(note_accidentals(&sl).len(), 2);
    }

    #[test]
    fn two_voices_share_measure_accidental_state() {
        let mut voices = IndexMap::new();
        voices.insert(
            VoiceId(0),
            Voice {
                index: 0,
                elements: vec![Element::Note(Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::F, 1, 4)))],
            },
        );
        voices.insert(
            VoiceId(1),
            Voice {
                index: 1,
                elements: vec![Element::Note(Note::single(NoteId(2), MusicalTime::quarters(1), MusicalDuration::quarters(1), p(Step::F, 1, 4)))],
            },
        );
        let staff = Staff { clef: Clef::Treble, voices, ..Default::default() };
        let sl = layout_staff(&staff, MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(note_accidentals(&sl).len(), 1, "second voice inherits the bar's F#");
    }

    #[test]
    fn key_signature_glyph_positions_treble_and_bass() {
        // D major (2 sharps) on treble: F# then C# at standard positions.
        let sl = layout_staff(&staff_keyed(Clef::Treble, 2, vec![]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        let sig: Vec<&GlyphInstance> = sl.glyphs.iter().filter(|g| g.voice.is_none() && is_accidental(g.glyph)).collect();
        assert_eq!(sig.len(), 2);
        assert!(sig.iter().all(|g| g.glyph == Glyph::AccidentalSharp));
        assert_eq!((sig[0].x, sig[0].y), (3.3, 0.0));
        assert_eq!((sig[1].x, sig[1].y), (3.3 + 1.0, 1.5));

        // Eb major (3 flats) on bass: Bb, Eb, Ab one staff position below treble.
        let sl = layout_staff(&staff_keyed(Clef::Bass, -3, vec![]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        let sig: Vec<&GlyphInstance> = sl.glyphs.iter().filter(|g| g.voice.is_none() && is_accidental(g.glyph)).collect();
        assert_eq!(sig.len(), 3);
        assert!(sig.iter().all(|g| g.glyph == Glyph::AccidentalFlat));
        let ys: Vec<f32> = sig.iter().map(|g| g.y).collect();
        assert_eq!(ys, vec![3.0, 1.5, 3.5]);
    }

    #[test]
    fn percussion_staff_draws_no_key_signature() {
        let sl = layout_staff(&staff_keyed(Clef::Percussion, 3, vec![]), MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());
        assert!(!sl.glyphs.iter().any(|g| g.voice.is_none() && is_accidental(g.glyph)));
    }

    #[test]
    fn gutter_grows_with_widest_key_signature() {
        use crate::clip::{Part, PartKind};
        use crate::ids::PartId;
        let mut parts = IndexMap::new();
        parts.insert(
            PartId(1),
            Part { name: "a".into(), kind: PartKind::Pitched, voice_count: 1, staff: staff_one_voice(Clef::Treble, vec![]) },
        );
        parts.insert(
            PartId(2),
            Part { name: "b".into(), kind: PartKind::Pitched, voice_count: 1, staff: staff_keyed(Clef::Bass, -4, vec![]) },
        );
        let clip = Clip {
            name: "t".into(),
            meter_map: MeterMap::default(),
            length: MusicalDuration::quarters(4),
            parts,
            default_binding: vec![],
        };
        let l = layout_clip(&clip, &FontMetrics::default(), 1.0, &HashSet::new());
        // 4 flats: gutter = 6.0 + 4*KEY_ACC_W + pad
        assert_eq!(l.spacing.gutter, 6.0 + 4.0 * KEY_ACC_W + KEY_SIG_PAD);
        // the initial time signature stays aligned across both staves
        let ts_x = |sl: &StaffLayout| {
            sl.glyphs.iter().find(|g| g.glyph == Glyph::TimeSig4).map(|g| g.x).unwrap()
        };
        assert_eq!(ts_x(&l.staves[0].staff), ts_x(&l.staves[1].staff));
        // and both staves' first barline shares the shifted gutter
        assert_eq!(l.staves[0].staff.barlines, l.staves[1].staff.barlines);
        assert_eq!(l.staves[0].staff.barlines[0], l.spacing.x(MusicalTime::quarters(4)));
    }

    fn with_events(mut staff: Staff, events: Vec<crate::staff::StaffEvent>) -> Staff {
        staff.events = events;
        staff
    }

    fn ev(q: i64, kind: crate::staff::StaffEventKind) -> crate::staff::StaffEvent {
        crate::staff::StaffEvent { onset: MusicalTime::quarters(q), kind }
    }

    #[test]
    fn meter_change_gets_room_and_sits_after_the_barline() {
        use crate::clip::MeterPoint;
        let meter = MeterMap {
            points: vec![
                MeterPoint { pos: MusicalTime::ZERO, numerator: 4, denominator: 4 },
                MeterPoint { pos: MusicalTime::quarters(4), numerator: 3, denominator: 4 },
            ],
        };
        let n = Note::single(NoteId(1), MusicalTime::quarters(4), MusicalDuration::quarters(1), p(Step::C, 0, 5));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![n]), MusicalDuration::quarters(7), &meter, &FontMetrics::default());

        // TimeSig3 appears only at the change; it sits after the bar-2 barline
        // and before the note at the change's onset.
        let ts3 = sl.glyphs.iter().find(|g| g.glyph == Glyph::TimeSig3).expect("mid-staff TS drawn");
        let barline = sl.barlines[0];
        let head = sl.glyphs.iter().find(|g| g.glyph == Glyph::NoteheadBlack).unwrap();
        assert!(ts3.x > barline, "TS after the barline: {} > {}", ts3.x, barline);
        assert!(ts3.x < head.x, "TS before the measure's notes");
        // the note at the boundary is shifted right by the insert width
        assert_eq!(head.x, 6.0 + 4.0 * 6.0 + (INSERT_LEAD + ts_width(3, 4) + INSERT_TRAIL));
    }

    #[test]
    fn wide_initial_time_signature_clears_first_note() {
        use crate::clip::MeterPoint;
        // 12/8: a two-digit numerator must widen the gutter, not run into the
        // first note.
        let meter = MeterMap {
            points: vec![MeterPoint { pos: MusicalTime::ZERO, numerator: 12, denominator: 8 }],
        };
        let n = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 5));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![n]), MusicalDuration::quarters(6), &meter, &FontMetrics::default());

        let ts_right = sl
            .glyphs
            .iter()
            .filter(|g| matches!(g.glyph, Glyph::TimeSig1 | Glyph::TimeSig2 | Glyph::TimeSig8))
            .map(|g| g.x + TS_DIGIT_W)
            .fold(0.0f32, f32::max);
        let head = sl.glyphs.iter().find(|g| g.glyph == Glyph::NoteheadBlack).unwrap();
        assert!(ts_right <= head.x, "TS right edge {ts_right} clears the note at {}", head.x);
        // the gutter grew by exactly the extra digit column
        assert_eq!(head.x, NOTES_START + ts_width(12, 8) - TS_DIGIT_W);
    }

    #[test]
    fn clef_change_flips_subsequent_note_positions() {
        use crate::staff::StaffEventKind;
        // C4 in bar 1 (treble: below the staff), C4 in bar 2 after a bass clef
        // change (above the staff).
        let notes = vec![
            Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 4)),
            Note::single(NoteId(2), MusicalTime::quarters(4), MusicalDuration::quarters(1), p(Step::C, 0, 4)),
        ];
        let staff = with_events(
            staff_one_voice(Clef::Treble, notes),
            vec![ev(4, StaffEventKind::ClefChange(Clef::Bass))],
        );
        let sl = layout_staff(&staff, MusicalDuration::quarters(8), &MeterMap::default(), &FontMetrics::default());
        let mut heads: Vec<&GlyphInstance> = sl.glyphs.iter().filter(|g| g.glyph == Glyph::NoteheadBlack).collect();
        heads.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
        assert_eq!(heads[0].y, 5.0, "treble middle C");
        assert_eq!(heads[1].y, -1.0, "bass middle C after the change");
        // the cue clef is drawn in the gap, after the barline
        let cue = sl.glyphs.iter().find(|g| g.glyph == Glyph::FClefChange).expect("cue clef drawn");
        assert!(cue.x > sl.barlines[0] && cue.x < heads[1].x);
    }

    #[test]
    fn key_change_updates_accidentals_from_its_bar() {
        use crate::staff::StaffEventKind;
        // C major, key change to G major at bar 2: F#5 in bar 1 needs a sharp,
        // F#5 in bar 2 is in key; the new signature is drawn in the gap.
        let notes = vec![
            Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::F, 1, 5)),
            Note::single(NoteId(2), MusicalTime::quarters(4), MusicalDuration::quarters(1), p(Step::F, 1, 5)),
        ];
        let staff = with_events(
            staff_one_voice(Clef::Treble, notes),
            vec![ev(4, StaffEventKind::KeyChange(KeySignature { fifths: 1 }))],
        );
        let sl = layout_staff(&staff, MusicalDuration::quarters(8), &MeterMap::default(), &FontMetrics::default());
        assert_eq!(note_accidentals(&sl), vec![Glyph::AccidentalSharp], "only the bar-1 F# gets a glyph");
        // one furniture sharp (the mid-staff signature), drawn inside the gap:
        // after the barline, before the bar-2 note
        let sig: Vec<&GlyphInstance> = sl.glyphs.iter().filter(|g| g.voice.is_none() && is_accidental(g.glyph)).collect();
        assert_eq!(sig.len(), 1);
        let bar2_head_x = sl.glyphs.iter().filter(|g| g.glyph == Glyph::NoteheadBlack).map(|g| g.x).fold(f32::NEG_INFINITY, f32::max);
        assert!(sig[0].x > sl.barlines[0] && sig[0].x < bar2_head_x);
    }

    #[test]
    fn click_mapping_round_trips_across_an_insert() {
        use crate::clip::MeterPoint;
        let meter = MeterMap {
            points: vec![
                MeterPoint { pos: MusicalTime::ZERO, numerator: 4, denominator: 4 },
                MeterPoint { pos: MusicalTime::quarters(4), numerator: 3, denominator: 4 },
            ],
        };
        let notes = vec![
            Note::single(NoteId(1), MusicalTime::quarters(2), MusicalDuration::quarters(1), p(Step::C, 0, 5)),
            Note::single(NoteId(2), MusicalTime::quarters(5), MusicalDuration::quarters(1), p(Step::C, 0, 5)),
        ];
        let staff = staff_one_voice(Clef::Treble, notes);
        let length = MusicalDuration::quarters(7);
        let sp = Spacing {
            gutter: NOTES_START,
            inserts: boundary_inserts(std::iter::once(&staff), &meter, length),
            quarter_width: QUARTER_WIDTH,
        };
        let sl = layout_staff(&staff, length, &meter, &FontMetrics::default());
        // hit-rect x agrees with the spacing on both sides of the insert, and
        // the inverse mapping lands back on each note's onset
        assert_eq!(sp.inserts.len(), 1, "one insert at the meter change");
        for (h, q) in sl.hit_rects.iter().zip([2.0f64, 5.0]) {
            assert_eq!(h.x, sp.x(MusicalTime::frac((q * 4.0) as i64, 4)));
            assert!((sp.quarters_at_x(h.x) - q).abs() < 1e-4);
        }
    }

    #[test]
    fn fixed_spacing_matches_proportional_grid() {
        let sp = Spacing::fixed();
        for q in [0i64, 1, 3, 7, 16] {
            let t = MusicalTime::quarters(q);
            assert_eq!(sp.x(t), proportional_x(t));
            let back = sp.quarters_at_x(sp.x(t));
            assert!((back - t.as_quarters_f64()).abs() < 1e-4);
        }
    }

    #[test]
    fn spacing_inserts_shift_and_clamp() {
        let sp = Spacing {
            gutter: 6.0,
            inserts: vec![(MusicalTime::quarters(4), 3.0), (MusicalTime::quarters(8), 2.0)],
            quarter_width: QUARTER_WIDTH,
        };
        // before the first boundary: unshifted
        assert_eq!(sp.x(MusicalTime::quarters(2)), 6.0 + 2.0 * QUARTER_WIDTH);
        // at/after boundary 1: shifted by its width
        assert_eq!(sp.x(MusicalTime::quarters(4)), 6.0 + 4.0 * QUARTER_WIDTH + 3.0);
        // after both boundaries: cumulative shift
        assert_eq!(sp.x(MusicalTime::quarters(9)), 6.0 + 9.0 * QUARTER_WIDTH + 5.0);
        // inverse round-trips through both regions
        for q in [0.0f64, 3.5, 4.0, 6.0, 8.0, 10.25] {
            let t = MusicalTime::frac((q * 4.0) as i64, 4);
            let back = sp.quarters_at_x(sp.x(t));
            assert!((back - q).abs() < 1e-4, "round-trip at {q}: got {back}");
        }
        // x inside the inserted gap clamps to the boundary onset
        let gap_x = 6.0 + 4.0 * QUARTER_WIDTH + 1.5;
        assert!((sp.quarters_at_x(gap_x) - 4.0).abs() < 1e-6);
    }

    #[test]
    fn custom_spacing_density() {
        // (a) a Spacing with quarter_width: 12.0 places x(quarters(1)) a gutter-relative 12.0 apart (not 6.0)
        // and quarters_at_x inverts it exactly
        let sp = Spacing {
            gutter: 10.0,
            inserts: Vec::new(),
            quarter_width: 12.0,
        };
        assert_eq!(sp.x(MusicalTime::quarters(1)), 10.0 + 12.0);
        let back = sp.quarters_at_x(sp.x(MusicalTime::quarters(1)));
        assert!((back - 1.0).abs() < 1e-6);

        // (b) layout_clip(&clip, m, 2.0) yields note x-positions stretched vs layout_clip(&clip, m, 1.0),
        // with unchanged notehead glyphs.
        use crate::clip::{Clip, Part, PartKind};
        use crate::ids::PartId;

        let note = Note::single(NoteId(1), MusicalTime::quarters(1), MusicalDuration::quarters(1), p(Step::C, 0, 5));
        let staff = staff_one_voice(Clef::Treble, vec![note]);
        let mut parts = IndexMap::new();
        parts.insert(
            PartId(1),
            Part { name: "a".into(), kind: PartKind::Pitched, voice_count: 1, staff },
        );
        let clip = Clip {
            name: "t".into(),
            meter_map: MeterMap::default(),
            length: MusicalDuration::quarters(4),
            parts,
            default_binding: vec![],
        };

        let m = FontMetrics::default();
        let l1 = layout_clip(&clip, &m, 1.0, &HashSet::new());
        let l2 = layout_clip(&clip, &m, 2.0, &HashSet::new());

        // Compare note positions. Let's find notehead glyphs.
        let noteheads1: Vec<&GlyphInstance> = l1.staves[0].staff.glyphs.iter()
            .filter(|g| g.glyph == Glyph::NoteheadBlack)
            .collect();
        let noteheads2: Vec<&GlyphInstance> = l2.staves[0].staff.glyphs.iter()
            .filter(|g| g.glyph == Glyph::NoteheadBlack)
            .collect();

        assert_eq!(noteheads1.len(), 1);
        assert_eq!(noteheads2.len(), 1);

        // Stretch vs default: notehead 2 is further right than notehead 1
        // (its distance from the gutter should be twice as large)
        let dx1 = noteheads1[0].x - l1.spacing.gutter;
        let dx2 = noteheads2[0].x - l2.spacing.gutter;

        assert!((dx2 - dx1 * 2.0).abs() < 1e-4);

        // Glyph choice remains identical
        assert_eq!(noteheads1[0].glyph, noteheads2[0].glyph);
    }

    #[test]
    fn leland_json_covers_glyphs_we_use() {
        // Asset committed in Phase 0; resolve relative to the workspace.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/Leland.json");
        let json = std::fs::read_to_string(path).expect("Leland.json present");
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let bboxes = v.get("glyphBBoxes").expect("glyphBBoxes");
        for g in [
            Glyph::GClef, Glyph::FClef, Glyph::CClef, Glyph::PercussionClef, Glyph::NoteheadWhole, Glyph::NoteheadHalf,
            Glyph::NoteheadBlack, Glyph::NoteheadXBlack, Glyph::NoteheadCircleX, Glyph::NoteheadDiamondBlack,
            Glyph::NoteheadDiamondHalf, Glyph::NoteheadDiamondWhole, Glyph::AccidentalSharp, Glyph::AccidentalFlat, Glyph::AccidentalNatural,
            Glyph::RestQuarter, Glyph::Rest8th, Glyph::Flag8thUp, Glyph::AugmentationDot,
            Glyph::GClefChange, Glyph::FClefChange, Glyph::CClefChange,
            Glyph::DynamicP, Glyph::DynamicF, Glyph::DynamicMf,
            Glyph::ArticAccentAbove, Glyph::ArticStaccatoBelow, Glyph::FermataAbove,
        ] {
            assert!(bboxes.get(g.smufl_name()).is_some(), "Leland missing glyph {}", g.smufl_name());
        }
        // and the real metrics parse into something sane
        let m = FontMetrics::from_smufl_json(&json);
        assert!(m.notehead_black_w > 0.5 && m.notehead_black_w < 2.0);
        assert!(m.staff_line_thickness > 0.0);
    }

    #[test]
    fn dynamics_are_laid_out_below_staff() {
        use crate::note::{Dynamic, Marking};
        // G4 sits inside the staff with an up-stem: nothing hangs below, so the
        // dynamic lands in the default band at DYNAMIC_Y.
        let mut note1 = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::G, 0, 4));
        note1.markings.push(Marking::Dynamic(Dynamic::P));
        let note2 = Note::single(NoteId(2), MusicalTime::quarters(4), MusicalDuration::quarters(1), p(Step::C, 0, 4));
        let staff = staff_one_voice(Clef::Treble, vec![note1, note2]);
        let sl = layout_staff(&staff, MusicalDuration::quarters(8), &MeterMap::default(), &FontMetrics::default());

        // Find Glyph::DynamicP and verify it has the note's x, voice: Some(_), and y: DYNAMIC_Y (6.0)
        let dynamic_p = sl.glyphs.iter().find(|g| g.glyph == Glyph::DynamicP).expect("dynamic P glyph");
        assert_eq!(dynamic_p.y, 6.0);
        assert_eq!(dynamic_p.voice, Some(0)); // voice index is 0 for first voice

        // Assert there is no other dynamic glyph
        let dynamic_glyphs: Vec<&GlyphInstance> = sl.glyphs.iter().filter(|g| matches!(g.glyph,
            Glyph::DynamicPppp | Glyph::DynamicPpp | Glyph::DynamicPp | Glyph::DynamicP |
            Glyph::DynamicMp | Glyph::DynamicMf | Glyph::DynamicF | Glyph::DynamicFf |
            Glyph::DynamicFff | Glyph::DynamicFfff
        )).collect();
        assert_eq!(dynamic_glyphs.len(), 1);
    }

    #[test]
    fn dynamics_dodge_low_noteheads_and_down_stems() {
        use crate::note::{Dynamic, Marking};
        // C4 hangs below the treble staff (y=5, up-stem): the glyph clears the
        // notehead's bottom edge (5.5) instead of sitting at DYNAMIC_Y.
        let mut low = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 4));
        low.markings.push(Marking::Dynamic(Dynamic::P));
        // B4 (y=2) takes a down-stem reaching y=5.5: the glyph clears the stem.
        let mut stemmed = Note::single(NoteId(2), MusicalTime::quarters(4), MusicalDuration::quarters(1), p(Step::B, 0, 4));
        stemmed.markings.push(Marking::Dynamic(Dynamic::F));
        let staff = staff_one_voice(Clef::Treble, vec![low, stemmed]);
        let sl = layout_staff(&staff, MusicalDuration::quarters(8), &MeterMap::default(), &FontMetrics::default());

        let p_glyph = sl.glyphs.iter().find(|g| g.glyph == Glyph::DynamicP).unwrap();
        assert_eq!(p_glyph.y, 5.5 + DYNAMIC_CLEAR);
        let f_glyph = sl.glyphs.iter().find(|g| g.glyph == Glyph::DynamicF).unwrap();
        assert_eq!(f_glyph.y, 2.0 + STEM_LENGTH + DYNAMIC_CLEAR);
    }

    #[test]
    fn articulations_flip_side_with_stem_direction() {
        use crate::note::Marking;

        // Note 1: C4 (midi 60) -> pitch_y is 5.0. Stem is up. Markings should go Below.
        let mut note_up = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 4));
        note_up.markings.push(Marking::Staccato);
        note_up.markings.push(Marking::Accent);

        // Note 2: G5 (midi 79) -> pitch_y is 0.5. Stem is down. Markings should go Above.
        let mut note_down = Note::single(NoteId(2), MusicalTime::quarters(4), MusicalDuration::quarters(1), p(Step::G, 0, 5));
        note_down.markings.push(Marking::Staccato);
        note_down.markings.push(Marking::Accent);

        // Note 3: C4 (midi 60) with Fermata. Regardless of stem direction (up), Fermata is always Above.
        let mut note_fermata = Note::single(NoteId(3), MusicalTime::quarters(8), MusicalDuration::quarters(1), p(Step::C, 0, 4));
        note_fermata.markings.push(Marking::Fermata);

        let staff = staff_one_voice(Clef::Treble, vec![note_up, note_down, note_fermata]);
        let sl = layout_staff(&staff, MusicalDuration::quarters(12), &MeterMap::default(), &FontMetrics::default());

        // Note 1 markings check: staccato below (first, closest to staff at y=4.75 or bottom+0.75=5.75, so y=5.75)
        // accent below (next, at y = 5.75 + 0.75 = 6.5)
        let staccato_below = sl.glyphs.iter().find(|g| g.glyph == Glyph::ArticStaccatoBelow).expect("staccato below");
        let accent_below = sl.glyphs.iter().find(|g| g.glyph == Glyph::ArticAccentBelow).expect("accent below");
        assert_eq!(staccato_below.y, 5.75);
        assert_eq!(accent_below.y, 6.5);

        // Note 2 markings check: staccato above (closest to staff at y=min(-0.75, top-0.75)=min(-0.75, -1.25)=-1.25)
        // accent above (next, at y = -1.25 - 0.75 = -2.0)
        let staccato_above = sl.glyphs.iter().find(|g| g.glyph == Glyph::ArticStaccatoAbove).expect("staccato above");
        let accent_above = sl.glyphs.iter().find(|g| g.glyph == Glyph::ArticAccentAbove).expect("accent above");
        assert_eq!(staccato_above.y, -1.25);
        assert_eq!(accent_above.y, -2.0);

        // Note 3 markings check: fermata always above the staff (at y <= -1.5)
        let fermata_above = sl.glyphs.iter().find(|g| g.glyph == Glyph::FermataAbove).expect("fermata above");
        // top is 5.0, top - 0.75 = 4.25. min(-1.5, 4.25) = -1.5. So y should be -1.5.
        assert_eq!(fermata_above.y, -1.5);
    }

    #[test]
    fn dynamics_drop_below_articulation_marks() {
        use crate::note::{Dynamic, Marking};
        // G4 (y=3, up-stem) puts its accent below at 4.75; the dynamic on the
        // same note clears the mark stack instead of overlapping it.
        let mut n = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::G, 0, 4));
        n.markings.push(Marking::Accent);
        n.markings.push(Marking::Dynamic(Dynamic::P));
        let staff = staff_one_voice(Clef::Treble, vec![n]);
        let sl = layout_staff(&staff, MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());

        let accent = sl.glyphs.iter().find(|g| g.glyph == Glyph::ArticAccentBelow).unwrap();
        let dynamic = sl.glyphs.iter().find(|g| g.glyph == Glyph::DynamicP).unwrap();
        assert_eq!(accent.y, 4.75);
        // accent baseline + ~1.0 glyph descent + clearance
        assert_eq!(dynamic.y, 4.75 + 1.0 + DYNAMIC_CLEAR);
    }

    #[test]
    fn technique_text_snaps_dedupes_and_clamps() {
        use crate::staff::StaffEventKind;
        let staff = with_events(
            staff_one_voice(Clef::Treble, vec![]),
            vec![
                ev(0, StaffEventKind::TechniqueText("solo".into())),
                // off-boundary: snaps forward to bar 2 (quarters 4) ...
                ev(2, StaffEventKind::TechniqueText("pizz.".into())),
                // ... where this one then wins (last text at a bar)
                ev(4, StaffEventKind::TechniqueText("arco".into())),
                // past the clip: dropped
                ev(12, StaffEventKind::TechniqueText("ignored".into())),
            ],
        );
        let sl = layout_staff(&staff, MusicalDuration::quarters(8), &MeterMap::default(), &FontMetrics::default());

        assert_eq!(sl.texts.len(), 2);
        assert_eq!(sl.texts[0].text, "solo");
        assert_eq!(sl.texts[0].x, 6.0);
        assert_eq!(sl.texts[0].y, TECH_TEXT_Y);
        assert_eq!(sl.texts[0].voice, None);
        assert_eq!(sl.texts[1].text, "arco");
        assert_eq!(sl.texts[1].x, 6.0 + 4.0 * QUARTER_WIDTH);
        assert_eq!(sl.texts[1].voice, None);
    }

    #[test]
    fn cents_not_in_core_layout() {
        // Cents annotations are displayed by the app as `Note::cents_label`
        // boxes; core layout must not emit any `¢` text labels for them.
        let n1 = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), Pitch { step: Step::C, alter: 0, octave: 4, cents: Some(37) });
        let n4 = Note::single(NoteId(4), MusicalTime::quarters(3), MusicalDuration::quarters(1), Pitch { step: Step::F, alter: 0, octave: 4, cents: Some(-12) });

        let staff = staff_one_voice(Clef::Treble, vec![n1, n4]);
        let sl = layout_staff(&staff, MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());

        assert!(!sl.texts.iter().any(|t| t.text.ends_with('¢')));
    }

    #[test]
    fn trill_glyph_above_staff_both_stems() {
        use crate::note::Marking;

        // Note 1: C4 (midi 60) -> pitch_y is 5.0. Stem is up. Trill should go Above.
        let mut note_up = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 4));
        note_up.markings.push(Marking::Trill);

        // Note 2: G5 (midi 79) -> pitch_y is 0.5. Stem is down. Trill should go Above.
        let mut note_down = Note::single(NoteId(2), MusicalTime::quarters(4), MusicalDuration::quarters(1), p(Step::G, 0, 5));
        note_down.markings.push(Marking::Trill);

        let staff = staff_one_voice(Clef::Treble, vec![note_up, note_down]);
        let sl = layout_staff(&staff, MusicalDuration::quarters(8), &MeterMap::default(), &FontMetrics::default());

        // Find trill glyphs.
        let trill_up = sl.glyphs.iter().find(|g| g.glyph == Glyph::OrnamentTrill && g.x < 10.0).expect("trill up");
        let trill_down = sl.glyphs.iter().find(|g| g.glyph == Glyph::OrnamentTrill && g.x > 10.0).expect("trill down");
        assert_eq!(trill_up.y, -0.75);
        assert_eq!(trill_down.y, -1.25);
    }

    #[test]
    fn glissando_layout_lines() {
        use indexmap::IndexMap;
        let mut n1 = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), p(Step::C, 0, 4));
        n1.gliss_to_next = true;
        let n2 = Note::single(NoteId(2), MusicalTime::quarters(1), MusicalDuration::quarters(1), p(Step::D, 0, 4));

        let mut n3 = Note::single(NoteId(3), MusicalTime::quarters(2), MusicalDuration::quarters(1), p(Step::E, 0, 4));
        n3.gliss_to_next = true;

        let n4 = Note::single(NoteId(4), MusicalTime::quarters(4), MusicalDuration::quarters(1), p(Step::F, 0, 4));

        let elements = vec![
            Element::Note(n1),
            Element::Note(n2),
            Element::Note(n3),
            Element::Rest(crate::note::Rest {
                onset: MusicalTime::quarters(3),
                duration: MusicalDuration::quarters(1),
            }),
            Element::Note(n4),
        ];

        let mut voices = IndexMap::new();
        voices.insert(
            crate::ids::VoiceId(0),
            crate::staff::Voice { index: 0, elements },
        );
        let staff = Staff { voices, clef: Clef::Treble, default_key: KeySignature { fifths: 0 }, events: vec![] };

        let sl = layout_staff(&staff, MusicalDuration::quarters(5), &MeterMap::default(), &FontMetrics::default());

        assert_eq!(sl.glisses.len(), 1);
        let gl = &sl.glisses[0];

        assert!((gl.x0 - 7.48).abs() < 1e-4);
        assert!((gl.y0 - 5.0).abs() < 1e-4);
        assert!((gl.x1 - 11.7).abs() < 1e-4);
        assert!((gl.y1 - 4.5).abs() < 1e-4);
    }

    #[test]
    fn test_three_triplets_one_beat() {
        let a = Note::single(NoteId(1), MusicalTime::frac(0, 3), MusicalDuration::frac(1, 3), p(Step::C, 0, 4));
        let b = Note::single(NoteId(2), MusicalTime::frac(1, 3), MusicalDuration::frac(1, 3), p(Step::D, 0, 4));
        let c = Note::single(NoteId(3), MusicalTime::frac(2, 3), MusicalDuration::frac(1, 3), p(Step::E, 0, 4));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![a, b, c]), MusicalDuration::quarters(1), &MeterMap::default(), &FontMetrics::default());

        assert_eq!(sl.tuplets.len(), 1);
        let m = &sl.tuplets[0];
        assert_eq!(m.n, 3);
        assert_eq!(m.bracket, false);
        assert_eq!(sl.beams.len(), 1);
        let b_line = &sl.beams[0];
        assert_eq!(sl.stems.len(), 3);
        assert!((b_line.x0 - sl.stems[0].x).abs() < 0.01);
        assert!((b_line.x1 - sl.stems[2].x).abs() < 0.01);
    }

    #[test]
    fn test_three_quarter_triplets() {
        let a = Note::single(NoteId(1), MusicalTime::frac(0, 3), MusicalDuration::frac(2, 3), p(Step::C, 0, 4));
        let b = Note::single(NoteId(2), MusicalTime::frac(2, 3), MusicalDuration::frac(2, 3), p(Step::D, 0, 4));
        let c = Note::single(NoteId(3), MusicalTime::frac(4, 3), MusicalDuration::frac(2, 3), p(Step::E, 0, 4));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![a, b, c]), MusicalDuration::quarters(2), &MeterMap::default(), &FontMetrics::default());

        assert_eq!(sl.tuplets.len(), 1);
        let m = &sl.tuplets[0];
        assert_eq!(m.n, 3);
        assert_eq!(m.bracket, true);
        assert_eq!(sl.beams.len(), 0);
    }

    #[test]
    fn test_mixed_straight_and_triplets() {
        let a = Note::single(NoteId(1), MusicalTime::frac(0, 2), MusicalDuration::frac(1, 2), p(Step::C, 0, 4));
        let b = Note::single(NoteId(2), MusicalTime::frac(1, 2), MusicalDuration::frac(1, 2), p(Step::D, 0, 4));
        let c = Note::single(NoteId(3), MusicalTime::frac(1, 1), MusicalDuration::frac(1, 3), p(Step::E, 0, 4));
        let d = Note::single(NoteId(4), MusicalTime::frac(4, 3), MusicalDuration::frac(1, 3), p(Step::F, 0, 4));
        let e = Note::single(NoteId(5), MusicalTime::frac(5, 3), MusicalDuration::frac(1, 3), p(Step::G, 0, 4));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![a, b, c, d, e]), MusicalDuration::quarters(2), &MeterMap::default(), &FontMetrics::default());

        assert_eq!(sl.beams.len(), 2);
        assert_eq!(sl.tuplets.len(), 1);
        assert_eq!(sl.tuplets[0].n, 3);
        let noteheads: Vec<f32> = sl.glyphs.iter().filter(|g| g.glyph == Glyph::NoteheadBlack).map(|g| g.x).collect();
        assert_eq!(noteheads.len(), 5);
        let m = &sl.tuplets[0];
        assert!((m.x0 - noteheads[2]).abs() < 0.01);
    }

    #[test]
    fn test_triplet_with_rest() {
        let a = Note::single(NoteId(1), MusicalTime::frac(0, 3), MusicalDuration::frac(1, 3), p(Step::C, 0, 4));
        let c = Note::single(NoteId(2), MusicalTime::frac(2, 3), MusicalDuration::frac(1, 3), p(Step::E, 0, 4));
        let sl = layout_staff(&staff_one_voice(Clef::Treble, vec![a, c]), MusicalDuration::quarters(1), &MeterMap::default(), &FontMetrics::default());

        assert_eq!(sl.tuplets.len(), 1);
        let m = &sl.tuplets[0];
        assert_eq!(m.n, 3);

        let noteheads: Vec<f32> = sl.glyphs.iter().filter(|g| g.glyph == Glyph::NoteheadBlack).map(|g| g.x).collect();
        assert_eq!(noteheads.len(), 2);
        assert!((m.x0 - noteheads[0]).abs() < 0.01);
        assert!((m.x1 - (noteheads[1] + FontMetrics::default().notehead_black_w)).abs() < 0.01);
    }

    #[test]
    fn percussion_notes_use_drum_rows_and_heads() {
        use crate::pitch::spell_midi;
        use crate::staff::KeySignature;

        let key_sig = KeySignature::default();

        // 1. Snare (38) quarter note at onset 0
        // Snare y is 1.5, normal head -> NoteheadBlack (since quarter note)
        let snare = Note::single(NoteId(1), MusicalTime::quarters(0), MusicalDuration::quarters(1), spell_midi(38, key_sig));

        // 2. Closed Hi-Hat (42) quarter note at onset 1
        // Hi-hat y is -0.5, X head -> NoteheadXBlack
        // Closed hi-hat MIDI key 42 has a sharp if spelled as F#2, but no accidental should be emitted
        let closed_hh = Note::single(NoteId(2), MusicalTime::quarters(1), MusicalDuration::quarters(1), spell_midi(42, key_sig));

        // 3. Open Hi-Hat (46) quarter note at onset 2
        // Open hi-hat y is -0.5, CircleX head -> NoteheadCircleX
        let open_hh = Note::single(NoteId(3), MusicalTime::quarters(2), MusicalDuration::quarters(1), spell_midi(46, key_sig));

        // 4. Ride Bell (53) half note at onset 3
        // Ride bell y is 0.0, Diamond head -> NoteheadDiamondHalf (since half note)
        let ride_bell = Note::single(NoteId(4), MusicalTime::quarters(3), MusicalDuration::quarters(2), spell_midi(53, key_sig));

        // 5. Pedal Hi-Hat or half-note hi-hat (42) at onset 5
        // Hi-hat (42) half note -> NoteheadDiamondHalf (since X head + half note falls back to diamond)
        let half_hh = Note::single(NoteId(5), MusicalTime::quarters(5), MusicalDuration::quarters(2), spell_midi(42, key_sig));

        let staff = staff_one_voice(Clef::Percussion, vec![snare, closed_hh, open_hh, ride_bell, half_hh]);
        let sl = layout_staff(&staff, MusicalDuration::quarters(7), &MeterMap::default(), &FontMetrics::default());

        // Check glyphs
        // Snare
        let g_snare = sl.glyphs.iter().find(|g| g.voice == Some(0) && (g.x - proportional_x(MusicalTime::quarters(0))).abs() < 0.01).unwrap();
        assert_eq!(g_snare.glyph, Glyph::NoteheadBlack);
        assert_eq!(g_snare.y, 1.5);

        // Closed Hi-Hat
        let g_chh = sl.glyphs.iter().find(|g| g.voice == Some(0) && (g.x - proportional_x(MusicalTime::quarters(1))).abs() < 0.01).unwrap();
        assert_eq!(g_chh.glyph, Glyph::NoteheadXBlack);
        assert_eq!(g_chh.y, -0.5);

        // No accidentals should be emitted for any notes (note_accidentals should be empty)
        assert!(note_accidentals(&sl).is_empty());

        // Open Hi-Hat
        let g_ohh = sl.glyphs.iter().find(|g| g.voice == Some(0) && (g.x - proportional_x(MusicalTime::quarters(2))).abs() < 0.01).unwrap();
        assert_eq!(g_ohh.glyph, Glyph::NoteheadCircleX);
        assert_eq!(g_ohh.y, -0.5);

        // Ride Bell (half note)
        let g_bell = sl.glyphs.iter().find(|g| g.voice == Some(0) && (g.x - proportional_x(MusicalTime::quarters(3))).abs() < 0.01).unwrap();
        assert_eq!(g_bell.glyph, Glyph::NoteheadDiamondHalf);
        assert_eq!(g_bell.y, 0.0);

        // Half-note Hi-Hat
        let g_half_hh = sl.glyphs.iter().find(|g| g.voice == Some(0) && (g.x - proportional_x(MusicalTime::quarters(5))).abs() < 0.01).unwrap();
        assert_eq!(g_half_hh.glyph, Glyph::NoteheadDiamondHalf);
        assert_eq!(g_half_hh.y, -0.5);
    }

    #[test]
    fn two_voice_percussion_stems_split_up_down() {
        use crate::pitch::spell_midi;
        use crate::staff::KeySignature;

        let key_sig = KeySignature::default();
        let mut voices = IndexMap::new();

        // Voice 0 (hands / snare v0, key 38)
        voices.insert(
            VoiceId(0),
            Voice {
                index: 0,
                elements: vec![Element::Note(Note::single(
                    NoteId(1),
                    MusicalTime::quarters(0),
                    MusicalDuration::quarters(1),
                    spell_midi(38, key_sig),
                ))],
            },
        );

        // Voice 1 (feet / bass drum v1, key 36)
        voices.insert(
            VoiceId(1),
            Voice {
                index: 1,
                elements: vec![Element::Note(Note::single(
                    NoteId(2),
                    MusicalTime::quarters(0),
                    MusicalDuration::quarters(1),
                    spell_midi(36, key_sig),
                ))],
            },
        );

        let staff = Staff {
            clef: Clef::Percussion,
            voices,
            ..Default::default()
        };

        let sl = layout_staff(&staff, MusicalDuration::quarters(4), &MeterMap::default(), &FontMetrics::default());

        assert_eq!(sl.stems.len(), 2);
        let v0 = sl.stems.iter().find(|s| s.voice == 0).unwrap();
        let v1 = sl.stems.iter().find(|s| s.voice == 1).unwrap();

        // Voice 0 stem up (y1 < y0)
        assert!(v0.y1 < v0.y0, "voice 0 stem rises (up-stem)");
        // Voice 1 stem down (y1 > y0)
        assert!(v1.y1 > v1.y0, "voice 1 stem falls (down-stem)");
    }
}
