//! SMuFL glyph vocabulary: the semantic glyphs the layout engine emits, with
//! their standard codepoints and canonical names (used both by the renderer and
//! to validate font coverage against `Leland.json`).

use crate::note::Dynamic;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    GClef,
    FClef,
    CClef,
    PercussionClef,

    /// Cue-size clefs for mid-staff clef changes.
    GClefChange,
    FClefChange,
    CClefChange,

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

    TimeSig0,
    TimeSig1,
    TimeSig2,
    TimeSig3,
    TimeSig4,
    TimeSig5,
    TimeSig6,
    TimeSig7,
    TimeSig8,
    TimeSig9,

    DynamicPppp,
    DynamicPpp,
    DynamicPp,
    DynamicP,
    DynamicMp,
    DynamicMf,
    DynamicF,
    DynamicFf,
    DynamicFff,
    DynamicFfff,
}

impl Glyph {
    /// Every glyph the layout engine can emit (for building a font atlas range).
    pub const ALL: [Glyph; 45] = [
        Glyph::GClef,
        Glyph::FClef,
        Glyph::CClef,
        Glyph::PercussionClef,
        Glyph::GClefChange,
        Glyph::FClefChange,
        Glyph::CClefChange,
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
        Glyph::TimeSig0,
        Glyph::TimeSig1,
        Glyph::TimeSig2,
        Glyph::TimeSig3,
        Glyph::TimeSig4,
        Glyph::TimeSig5,
        Glyph::TimeSig6,
        Glyph::TimeSig7,
        Glyph::TimeSig8,
        Glyph::TimeSig9,
        Glyph::DynamicPppp,
        Glyph::DynamicPpp,
        Glyph::DynamicPp,
        Glyph::DynamicP,
        Glyph::DynamicMp,
        Glyph::DynamicMf,
        Glyph::DynamicF,
        Glyph::DynamicFf,
        Glyph::DynamicFff,
        Glyph::DynamicFfff,
    ];

    /// The time-signature digit glyph for `d` (0-9).
    pub fn time_sig_digit(d: u8) -> Glyph {
        match d {
            0 => Glyph::TimeSig0,
            1 => Glyph::TimeSig1,
            2 => Glyph::TimeSig2,
            3 => Glyph::TimeSig3,
            4 => Glyph::TimeSig4,
            5 => Glyph::TimeSig5,
            6 => Glyph::TimeSig6,
            7 => Glyph::TimeSig7,
            8 => Glyph::TimeSig8,
            _ => Glyph::TimeSig9,
        }
    }

    /// The dynamic marking glyph for `d`.
    pub fn dynamic(d: Dynamic) -> Glyph {
        match d {
            Dynamic::Pppp => Glyph::DynamicPppp,
            Dynamic::Ppp => Glyph::DynamicPpp,
            Dynamic::Pp => Glyph::DynamicPp,
            Dynamic::P => Glyph::DynamicP,
            Dynamic::Mp => Glyph::DynamicMp,
            Dynamic::Mf => Glyph::DynamicMf,
            Dynamic::F => Glyph::DynamicF,
            Dynamic::Ff => Glyph::DynamicFf,
            Dynamic::Fff => Glyph::DynamicFff,
            Dynamic::Ffff => Glyph::DynamicFfff,
        }
    }

    /// Standard SMuFL codepoint (in the Private Use Area).
    pub fn codepoint(self) -> char {
        use Glyph::*;
        match self {
            GClef => '\u{E050}',
            FClef => '\u{E062}',
            CClef => '\u{E05C}',
            PercussionClef => '\u{E069}',
            GClefChange => '\u{E07A}',
            CClefChange => '\u{E07B}',
            FClefChange => '\u{E07C}',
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
            TimeSig0 => '\u{E080}',
            TimeSig1 => '\u{E081}',
            TimeSig2 => '\u{E082}',
            TimeSig3 => '\u{E083}',
            TimeSig4 => '\u{E084}',
            TimeSig5 => '\u{E085}',
            TimeSig6 => '\u{E086}',
            TimeSig7 => '\u{E087}',
            TimeSig8 => '\u{E088}',
            TimeSig9 => '\u{E089}',
            DynamicPppp => '\u{E529}',
            DynamicPpp => '\u{E52A}',
            DynamicPp => '\u{E52B}',
            DynamicP => '\u{E520}',
            DynamicMp => '\u{E52C}',
            DynamicMf => '\u{E52D}',
            DynamicF => '\u{E522}',
            DynamicFf => '\u{E52F}',
            DynamicFff => '\u{E530}',
            DynamicFfff => '\u{E531}',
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
            GClefChange => "gClefChange",
            CClefChange => "cClefChange",
            FClefChange => "fClefChange",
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
            TimeSig0 => "timeSig0",
            TimeSig1 => "timeSig1",
            TimeSig2 => "timeSig2",
            TimeSig3 => "timeSig3",
            TimeSig4 => "timeSig4",
            TimeSig5 => "timeSig5",
            TimeSig6 => "timeSig6",
            TimeSig7 => "timeSig7",
            TimeSig8 => "timeSig8",
            TimeSig9 => "timeSig9",
            DynamicPppp => "dynamicPPPP",
            DynamicPpp => "dynamicPPP",
            DynamicPp => "dynamicPP",
            DynamicP => "dynamicPiano",
            DynamicMp => "dynamicMP",
            DynamicMf => "dynamicMF",
            DynamicF => "dynamicForte",
            DynamicFf => "dynamicFF",
            DynamicFff => "dynamicFFF",
            DynamicFfff => "dynamicFFFF",
        }
    }
}
