//! SMuFL glyph vocabulary: the semantic glyphs the layout engine emits, with
//! their standard codepoints and canonical names (used both by the renderer and
//! to validate font coverage against `Leland.json`).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    GClef,
    FClef,
    CClef,
    PercussionClef,

    NoteheadWhole,
    NoteheadHalf,
    NoteheadBlack,

    AccidentalSharp,
    AccidentalFlat,
    AccidentalNatural,
    AccidentalDoubleSharp,
    AccidentalDoubleFlat,

    RestWhole,
    RestHalf,
    RestQuarter,
    Rest8th,
    Rest16th,

    Flag8thUp,
    Flag8thDown,
    Flag16thUp,
    Flag16thDown,

    AugmentationDot,
}

impl Glyph {
    /// Every glyph the layout engine can emit (for building a font atlas range).
    pub const ALL: [Glyph; 22] = [
        Glyph::GClef,
        Glyph::FClef,
        Glyph::CClef,
        Glyph::PercussionClef,
        Glyph::NoteheadWhole,
        Glyph::NoteheadHalf,
        Glyph::NoteheadBlack,
        Glyph::AccidentalSharp,
        Glyph::AccidentalFlat,
        Glyph::AccidentalNatural,
        Glyph::AccidentalDoubleSharp,
        Glyph::AccidentalDoubleFlat,
        Glyph::RestWhole,
        Glyph::RestHalf,
        Glyph::RestQuarter,
        Glyph::Rest8th,
        Glyph::Rest16th,
        Glyph::Flag8thUp,
        Glyph::Flag8thDown,
        Glyph::Flag16thUp,
        Glyph::Flag16thDown,
        Glyph::AugmentationDot,
    ];

    /// Standard SMuFL codepoint (in the Private Use Area).
    pub fn codepoint(self) -> char {
        use Glyph::*;
        match self {
            GClef => '\u{E050}',
            FClef => '\u{E062}',
            CClef => '\u{E05C}',
            PercussionClef => '\u{E069}',
            NoteheadWhole => '\u{E0A2}',
            NoteheadHalf => '\u{E0A3}',
            NoteheadBlack => '\u{E0A4}',
            AccidentalSharp => '\u{E262}',
            AccidentalFlat => '\u{E260}',
            AccidentalNatural => '\u{E261}',
            AccidentalDoubleSharp => '\u{E263}',
            AccidentalDoubleFlat => '\u{E264}',
            RestWhole => '\u{E4E3}',
            RestHalf => '\u{E4E4}',
            RestQuarter => '\u{E4E5}',
            Rest8th => '\u{E4E6}',
            Rest16th => '\u{E4E7}',
            Flag8thUp => '\u{E240}',
            Flag8thDown => '\u{E241}',
            Flag16thUp => '\u{E242}',
            Flag16thDown => '\u{E243}',
            AugmentationDot => '\u{E1E7}',
        }
    }

    /// Canonical SMuFL glyph name (the key used in font metadata like `Leland.json`).
    pub fn smufl_name(self) -> &'static str {
        use Glyph::*;
        match self {
            GClef => "gClef",
            FClef => "fClef",
            CClef => "cClef",
            PercussionClef => "unpitchedPercussionClef1",
            NoteheadWhole => "noteheadWhole",
            NoteheadHalf => "noteheadHalf",
            NoteheadBlack => "noteheadBlack",
            AccidentalSharp => "accidentalSharp",
            AccidentalFlat => "accidentalFlat",
            AccidentalNatural => "accidentalNatural",
            AccidentalDoubleSharp => "accidentalDoubleSharp",
            AccidentalDoubleFlat => "accidentalDoubleFlat",
            RestWhole => "restWhole",
            RestHalf => "restHalf",
            RestQuarter => "restQuarter",
            Rest8th => "rest8th",
            Rest16th => "rest16th",
            Flag8thUp => "flag8thUp",
            Flag8thDown => "flag8thDown",
            Flag16thUp => "flag16thUp",
            Flag16thDown => "flag16thDown",
            AugmentationDot => "augmentationDot",
        }
    }
}
