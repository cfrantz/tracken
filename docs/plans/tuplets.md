# Tracken: tuplets — inferred from rational durations

> **Fresh-session note.** Self-contained plan (file:line refs verified 2026-07-04,
> branch `phase-4-instruments`, after the ornaments plan landed at 78255cb).
> Commit this document first as `docs/plans/tuplets.md`.

## Context

Tuplets from `feature_ideas.md`. **User decisions (settled — do not re-ask):**
1. **Option A — no schema change.** Notes keep only their exact rational durations
   (as today); tuplet structure is *inferred* at layout time. No new fields on
   `Note`/`Rest`, no span objects, no file-format change. Old files stay valid.
2. **Generic n:m from the start.** The factoring/grouping machinery handles any odd
   tuplet number (3, 5, 7, 9, …), not just triplets. Entry UI offers 3/5/7 plus a
   custom picker.

The core was built for this: durations are exact `Rational64` quarters
(timing.rs:13-17), Ppq 960 divides triplets exactly (timing.rs:25), and playback,
MIDI, occupancy, serialization, and proportional spacing already handle non-dyadic
durations. **All work is in `classify`/layout rendering and entry UX.** A duration
of 1/3 plays correctly today; it just renders as a bare black notehead via the
`classify` fallback (layout.rs:861).

## Current state (verified)

- `classify(dur) -> (Glyph, flags, dots, stemmed)` (layout.rs:840-862) matches
  dyadic bases × dot multipliers {1, 3/2, 7/4}; anything else hits the fallback
  (black notehead, 0 flags, stemmed). `rest_glyph` (layout.rs:864) routes through it.
- Beaming (layout.rs:611-640): `StemCand { voice, onset, x, nw, top, bottom, flags }`
  (layout.rs:223-231); consecutive cands with `flags >= 1` in the same voice and the
  same `beam_beat` index beam together via `emit_beam_group` (layout.rs:1004).
  Nothing stops a straight eighth from beaming with triplet eighths today (both would
  need flags ≥ 1; triplets currently get flags = 0 from the fallback, so the bug is
  latent until classify is fixed).
- Rests: `voice_rests` → `decompose_gap` (splits at barlines) → `decompose_segment`
  (layout.rs:948-974), which greedily emits dyadic durs {2, 1, 1/2, 1/4} aligned via
  `is_multiple`, else `unwrap_or(rem)` — a 1/3 gap emits one wrong-glyph rest.
- `StaffLayout` (layout.rs:244-263) is the layout→renderer contract; drawing loops in
  notation.rs (~line 110-140) iterate `beams`/`ties`/`glisses`/`texts` — a new
  `tuplets` vec follows the same pattern (model: `GlissLine`, added in 78255cb).
- SMuFL: `Glyph::ALL` is a **fixed-size array `[Glyph; 56]`** (smufl.rs:79) — adding
  variants must update the length, the array, `codepoint()`, and `smufl_name()`.
  Leland.json has `tuplet0`…`tuplet9` (SMuFL U+E880-E889). Numeral-only display
  (just *n*, no colon form) — standard engraving for these ratios.
- App entry state: `duration` + `dots` combine in `effective_duration()`
  (app.rs:537-544); toolbar dur buttons + dot cycle button (app.rs:629-648); number
  keys 1-5 set duration, `.` cycles dots (app.rs:1148-1162); `T` is taken (tie,
  app.rs:1185); **`,` (comma) is free**. Cursor advance after entry uses
  `effective_duration()` (app.rs:1245), so entering n tuplet members returns the
  cursor to the beat with no extra work.
- Grid: `self.grid` drives cursor stepping (app.rs:1928-1933) and various snapping
  (`as_quarters_f64` at app.rs:1085, 1785, 2210-2248); toolbar offers 1/4, 1/8, 1/16
  (app.rs:653-657). With a dyadic grid the cursor can never reach a 1/3 onset.
- Hint line to update: app.rs:336.

## Design: the factoring rule

For a duration `p/q` in lowest terms, let `n` = the odd part of `q` (i.e.
`q = 2^k · n`). If `n == 1` the duration is dyadic — no tuplet. Otherwise the
duration is an *n*-tuplet member with companion `m` = the largest power of two < n
(3:2, 5:4, 7:4, 9:8, …), and its **notated base** is `dur · n/m` (e.g.
1/3 · 3/2 = 1/2 → eighth; 1/5 · 5/4 = 1/4 → sixteenth). Base then goes through the
existing dyadic classify logic (including dots); an unclassifiable base keeps the
current fallback. Known, accepted ambiguity of Option A: values that collapse to
dyadic (e.g. a "dotted triplet quarter" = 1/2) render as their plain form, and 1/6
reads as sixteenth-triplet rather than sextuplet-eighth.

**Grouping rule (layout-time inference):** per voice, walk notes *and* derived rests
in onset order; start a group at the first element whose factoring yields some `n`;
extend while consecutive elements share that `n` and are gapless; close the group as
soon as the accumulated span is a dyadic rational (the de-tupled unit is complete) or
the run breaks. Every group gets a numeral; incomplete groups still get one (better
than nothing, and playback is unaffected).

## Phase 1 — Core factoring + classify de-tupleting

1. layout.rs: `pub fn tuplet_factor(dur: Rational64) -> Option<(u32, u32)>`
   implementing the factoring rule above (returns `(n, m)`).
2. `classify`: factor first; if `Some((n, m))`, classify `dur * n/m` through the
   existing base×dots table; fallback unchanged. (Signature unchanged — callers
   needing the ratio call `tuplet_factor` themselves.)
3. Tests: `tuplet_factor` on 1/3→(3,2), 2/3→(3,2), 1/5→(5,4), 1/7→(7,4), 1/6→(3,2),
   1/2→None, 3/8→None; `classify(1/3)` = black head, 1 flag; `classify(2/3)` =
   black head, 0 flags, stemmed (triplet quarter); `classify(1/5)` = 2 flags;
   dotted tuplet `1/2·3/2·2/3 = 1/2` classifies as plain eighth (document the
   ambiguity in the test).
4. Commit: `Tuplets: rational duration factoring in classify`.

## Phase 2 — Tuplet rests

1. `decompose_segment` (layout.rs:948): when the greedy dyadic search fails (current
   `unwrap_or(rem)` path), factor the remainder/onset: if the onset `t` or remaining
   span has odd denominator part `n`, try the dur table scaled by `m/n`
   (tuplet-member durations), aligning with `is_multiple` against the scaled durs.
   Keep the guard; keep `unwrap_or(rem)` as final fallback. `rest_glyph` needs no
   change (routes through the fixed classify).
2. Tests: voice with notes at 0 and 2/3 (each 1/3 long) → one triplet-eighth rest at
   1/3 with `Rest8th`; a bare 1/5 gap → `Rest16th`; full-measure and dyadic gap
   behavior unchanged (existing tests must stay green).
3. Commit: `Tuplets: rests for non-dyadic gaps`.

## Phase 3 — Numerals, brackets, and beam hygiene

1. `StemCand` gains `tuplet: Option<(u32, u32)>` (filled where cands are built, from
   `tuplet_factor` of the element's duration). The beam-run loop (layout.rs:626-633)
   additionally requires `cands[j].tuplet == cands[i].tuplet` so straight eighths
   never share a beam with tuplet members and different ratios never mix.
2. New output: `pub struct TupletMark { pub x0: f32, pub x1: f32, pub y: f32,
   pub n: u32, pub bracket: bool, pub voice: u8 }`; `StaffLayout` gains
   `pub tuplets: Vec<TupletMark>`.
3. Grouping pass (after beams exist, before dynamics): per voice, merge notes and
   derived rests into one onset-ordered timeline and apply the grouping rule from
   the Design section. For each group: `x0`/`x1` from the members' extents,
   `y` above everything in the span (clear the staff top, stems, and beams —
   same dodge style as the artic pass), `bracket = false` iff one `BeamLine`
   spans the whole group (numeral rides the beam), else `true`.
4. smufl.rs: add `Tuplet0`…`Tuplet9` variants, `Glyph::ALL` → `[Glyph; 66]`,
   codepoints U+E880-E889, names `tuplet0`…`tuplet9`, plus
   `Glyph::tuplet_digit(d: u8)` mirroring `time_sig_digit` (layout emits digit
   glyphs for multi-digit n like 11).
5. notation.rs `draw_layout`: draw `tuplets` — numeral glyph(s) centered at the
   mark's midpoint; when `bracket`, horizontal line segments from x0 and x1 toward
   the numeral with a gap around it, plus short downward end-hooks (same polyline
   primitives as gliss/beam drawing).
6. Tests (layout): three 1/3-notes in one beat → one mark, n=3, no bracket, beamed
   together; three 2/3-quarter-triplet notes → one mark with bracket, no beams;
   eighth + two triplet-eighths in one beat → two separate beam groups; group with
   an interior tuplet rest still spans the full unit.
7. Commit: `Tuplets: numerals, brackets, and beam grouping`.

## Phase 4 — Entry UX

1. App state: `tuplet: Option<(u32, u32)>` (None = off), default None. New
   `set_tuplet` mirroring `set_dots` (including the apply-to-selection behavior via
   `apply_duration`, app.rs:1644). `effective_duration()` multiplies by `m/n` when
   set (composes with dots: base × dot-mult × m/n).
2. Toolbar (after the dot button): three cycle-style `selected_button`s "3" "5" "7"
   (click toggles that ratio on/off; ratios are (3,2), (5,4), (7,4)) plus an "n:m"
   button opening a small popup with an integer input for n (m derived as largest
   power of two < n). **Popup id must be scoped/unique** (imgui popup-id rule).
3. Keyboard: `,` (comma) cycles off → 3 → 5 → 7 → off (next to `.` for dots).
   Update the hint line (app.rs:336): `. = dots  |  , = tuplet`.
4. Grid: add `fn effective_grid(&self) -> MusicalDuration` = `grid × m/n` when a
   tuplet is active, else `grid`. Use it for the **notation cursor** paths only:
   cursor step (app.rs:1928-1933) and the notation-editor click/snap paths; leave
   arranger snapping (the `as_quarters_f64` uses around app.rs:2210-2248) on the
   plain grid.
5. Manual check (no input injection available; narrow-window note in memory): enter
   three triplet eighths with `,`+notes; confirm numeral, beam, cursor back on beat;
   quarter triplets show a bracket; playback timing audibly even.
6. Commit: `Tuplets: entry state, toolbar ratios, tuplet grid`.

## Delegation notes (agy/gemini)

Phases 1-2 are pure-core, test-driven — ideal `agy` delegations. Phase 3 is
delegable with the geometry spelled out above; Phase 4 touches imgui. Per the
established workflow: git worktree + branch per phase, `AGENT_BRIEF.md` in the
worktree, `agy --dangerously-skip-permissions --print-timeout 45m --print "<short
prompt pointing at the brief>"` in a herdr pane, review the diff, commit manually.
Brief must include: do NOT commit; do NOT rustfmt/reformat untouched code;
`Glyph::ALL` is a fixed-size array (update its length); imgui popup-id scoping;
History begin/commit discipline; `cargo test --workspace` green with zero warnings.
Do not wait on a sentinel echoed in the command line; wait on the agy pid.

## Non-goals (this plan)

- Nested tuplets, ratios with explicit m display ("7:5"), tuplets spanning barlines.
- Any change to playback/compile/MIDI (already exact) or the file format.
- Per-note tuplet hints (the Option-B escape hatch stays open for later).
