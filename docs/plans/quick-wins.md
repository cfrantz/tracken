# Tracken: quick wins — clip tabs on open, dotted notes, per-note cents

> **Fresh-session note.** Self-contained plan (file:line refs verified 2026-07-03,
> branch `phase-4-instruments`, after the markings plan landed in full). Commit this
> document first as `docs/plans/quick-wins.md`.

## Context

Three small features from `feature_ideas.md`, chosen because the model/compiler already
carries most of the weight. **Deferred by the user (do not implement here):** text
events (pending a detailed design), tuplets (needs its own design pass), trills/gliss
(next plan: "ornaments" — will include configurable pitch-bend range via RPN, which
also lifts the ±200¢ ceiling accepted below).

**Decisions (settled — do not re-ask):**
1. Opening a file opens **all** clips as tabs, in file (IndexMap) order; the first
   clip stays the selected one.
2. Dot state is **app-side entry state** (`dots: u8`, 0/1/2), not a new duration
   picker: effective duration = base × {1, 3/2, 7/4}. The `.` key and one toolbar
   button cycle 0 → 1 → 2 → 0. Changing dots re-applies duration to the selection,
   same as picking a base duration does today.
3. Per-note cents v1 clamps to **±200** (the current `bend_of` hard-codes a ±2-semitone
   bend range; the ornaments plan will make the range configurable). Playback needs
   **no changes** — `compile::bend_of` already emits pitch bend from `Pitch.cents`.
4. One commit per phase; `cargo test --workspace` green + warning-free build each.

## Current state (verified)

- `App::load_comp` (app.rs:486): `self.open_clips = vec![self.clip]` — only the first
  clip gets a tab.
- Durations: `MusicalDuration` is rational; `classify()` (layout.rs:792) already
  renders 1 and 2 dots (`dot_mults` 3/2, 7/4) — dotted rendering needs zero layout
  work. Entry surfaces: toolbar buttons (app.rs:615-627, `selected_button` compares
  `self.duration == dur`), number-row keys Alpha1-5 (app.rs:1103-1113), both calling
  `set_duration(dur)` (app.rs:1524) which sets `self.duration` AND re-durates the
  selection in one transaction. Note entry + cursor advance use `self.duration`
  (app.rs:1196, 1446, 1460, 1473).
- `Pitch.cents: Option<i16>` exists, serialized; `lower_note` already emits
  `PerfMsg::PitchBend` via `bend_of(cents)` (compile.rs:96, clamped ±8191 ≈ ±200¢).
- `TextLabel { x, y, text }` + `StaffLayout.texts` render prose in the UI font
  (markings Phase 3); currently always staff-furniture colored.
- Note context menu `notectx` (app.rs `canvas`) with the `pending_popup` deferral
  mechanism for popups (see `custom_meter_popup` / `tech_text_popup`).

## Phase 1 — Open all clip tabs + dotted-note entry (app-only)

1. `load_comp`: `self.open_clips = self.comp.clips.keys().copied().collect()`; keep
   `self.clip`/selection = first clip as today (`pending_tab` untouched).
2. `App` gains `dots: u8` (init 0) and
   `fn effective_duration(&self) -> MusicalDuration` (base × {1, 3/2, 7/4}).
3. Split `set_duration` into: `set_duration(base)` (stores base) and `set_dots(dots)`,
   both funneling into one `apply_duration()` that re-durates the selection with the
   effective duration (one transaction, `ensure_clip_length`, `recompute` — keep the
   existing body). Entry call sites (note entry app.rs:1446/1460/1473 and the cursor
   advance at 1196) switch from `self.duration` to `self.effective_duration()`.
   `self.grid` is unrelated — do not touch it.
4. Toolbar: after the five duration buttons, one `selected_button` labeled `"·"` when
   dots==1, `"··"` when dots==2, `"·"` unselected when 0; clicking cycles 0→1→2→0.
   Keyboard: `Key::Period` (same guard style as the Alpha keys) cycles the same way.
   The base-duration buttons keep comparing `self.duration == dur` (base, undotted).
5. Commit: `Open all clip tabs on load + dotted-note entry`.

## Phase 2 — Per-note cents (microtonal offsets)

1. `TextLabel` gains `pub voice: Option<u8>` (None = staff-furniture color; the
   technique-text emission passes None). `notation.rs` colors each text via
   `palette.color(t.voice)` instead of the fixed furniture color.
2. layout.rs: const `CENTS_TEXT_Y: f32 = -3.0`. In the note loop of
   `layout_staff_in`, a note whose **first pitch with `cents: Some(c)`, c != 0**
   emits a `TextLabel` at the notehead x, y `CENTS_TEXT_Y`, `voice: Some(v.index)`,
   text `format!("{c:+}¢")` (e.g. `+37¢`, `-12¢`). One label per note (chords: that
   first carrying pitch only — accepted v1 simplification).
3. app.rs: `notectx` gains "Pitch offset..." below the marking toggles → clears/seeds
   an `App::cents_buf: i32` from the first target note's first pitch (0 when none)
   and defers `pending_popup = Some("cents_note")`. The popup (declared at canvas
   scope, consuming `pending_popup` like `custom_meter_popup`): `input_int` bound to
   `cents_buf`, "Set" applies `cents_buf.clamp(-200, 200)` to **every pitch of every
   target note** (0 → `None`, else `Some`), via SetNote in one History transaction +
   `recompute()`; a "Clear" button applies `None` the same way.
4. Tests (layout.rs): a note with `cents: Some(37)` emits a `+37¢` label at its x
   with `voice: Some(0)`; `cents: None` and `Some(0)` emit nothing; technique text
   still emits `voice: None`.
5. Commit: `Per-note cents: entry popup + score labels`.

## Verification

Per phase: `cargo test --workspace`, zero warnings. GUI checks (user): all tabs appear
on open; dot button/`.` key produce dotted rhythms and re-durate selections; cents
popup round-trips and the label renders (confirm the `¢` glyph exists in the UI font
atlas — if it shows as tofu, fall back to `c`); a cents-marked note audibly bends
during playback; `mary.tracken` still opens.
