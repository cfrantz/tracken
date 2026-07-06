
# Tracken: Enharmonic respelling (respell a note in place, same pitch/sound)

> Self-contained plan (file:line refs verified 2026-07-05, branch
> `phase-4-instruments`, at commit 829bd8f). Commit this doc first as
> `docs/plans/enharmonic.md`.

## Goal

Let the user change how a selected note is **spelled** — e.g. `C#4 → Db4` — without
changing its pitch, its sounding MIDI, or its vertical position's audio. This is
MuseScore's "respell" (its `J` key): an in-place enharmonic cycle. Surfaced as a
right-click menu item on notes and an optional keybinding.

The data model already stores spelling, so this is a **UI/command feature only** — no
representation work.

**Settled decisions (cite, don't re-litigate):**
- Respell **cycles** through the enharmonic equivalents of the note's pitch, ordered
  `(|alter|, step_index)` so the simplest spelling comes first. It uses only
  single-accidental/natural spellings (`|alter| ≤ 1`) when at least two exist — so it's
  a clean toggle for accidentals (`C#↔Db`) and for most naturals a toggle with their
  single-accidental neighbor (`C↔B#`, `E↔Fb`, `B↔Cb`, `F↔E#`). Double accidentals are
  used **only when needed**: the `D`/`G`/`A` naturals have no single-accidental
  equivalent, so they fall back to `|alter| ≤ 2` (`D ↔ C## ↔ Ebb`). This keeps the
  common case a two-press round trip rather than a surprising 3-cycle through `B##`.
- Respell **all pitches** in the selection/target (chords included). Selection is
  note-level; there is no per-pitch targeting and we don't add one.
- **Percussion notes are skipped** — their `Pitch` is a MIDI-key carrier, percussion
  staves draw no accidentals, and respelling is meaningless there.
- **Chromatic arrow-transpose is left as-is** (it re-spells via `spell_midi`/key and
  will discard a manual respell). Respell is the explicit override; a later transpose
  overriding it is acceptable and matches how transpose already behaves.
- Keybinding uses a **non-home-row key** (see Known constraints): `J` is taken by note
  entry, so we can't mirror MuseScore's binding.

**Verified facts (settled — cite, don't re-derive):**
- `Pitch { step: Step, alter: i8, octave: i8, cents: Option<i16> }`
  (tracken-core/src/pitch.rs:47-54). `midi()` (:62) = `(octave+1)*12 + step.semitone()
  + alter`; `diatonic()` (:68) drives y and is accidental-independent. So `C#4` and
  `Db4` are distinct stored values with the same `midi()` and same sound.
- Rendering already honors stored spelling: `accidental_plan` (layout.rs:1427-1470)
  walks notes per staff in onset order with per-measure `(step, octave)` state seeded
  from the key, emitting `accidental_glyph(p.alter)` only where `p.alter` differs from
  the effective alteration. Courtesy naturals and key awareness already work. **No
  layout changes needed** — a respelled note re-renders correctly for free.
- `spell_midi(midi, key)` (pitch.rs:75-109) is the only place spelling is *chosen*
  (coarse: sharp table unless `fifths < 0`). Respell is the manual escape hatch for the
  cases it gets "wrong."
- `transpose_selected` (app.rs:2280-2305) is the template for a selection-wide,
  undo-grouped, per-pitch pitch edit: `targets()` → `locate_note` → mutate
  `note.pitches` → `SetNote` command → `recompute()`, with an `is_perc` branch.
- Note right-click menu is the `notectx` popup (app.rs:1360-1442). Non-percussion-only
  items (Gliss, "Pitch offset…") already live in an `if !is_percussion` block
  (app.rs:1406-1422) — the natural home for a "Respell" item.
- Keyboard handling for edits is in the key-press block around app.rs:1629-1633
  (`is_key_pressed_no_repeat(Key::UpArrow)` → `transpose_selected`). Home-row letters
  `Z S X D C V G B H N J M` are all piano keys (app.rs:76-89), incl. `J`.

## Current state (verified)

- Pitch is fully spelled; respelling has no representation gap.
- There is **no command** to change a pitch's spelling in place. Diatonic drag
  (`transpose_diatonic`, app.rs:4256-4269) keeps `alter` and changes step; chromatic
  transpose re-spells via key. Neither lets the user say "same pitch, spell it the
  other way."
- The `notectx` popup offers Dynamic / articulations / Gliss / Pitch offset — no
  spelling control.

## Phase 1 — core helper: `respell` + `enharmonic_spellings` *(delegable to gemini)*

Add to `tracken-core/src/pitch.rs` and re-export from `lib.rs` (alongside `spell_midi`,
lib.rs:46).

```rust
/// The enharmonic spellings of `midi` to cycle through, octave-adjusted so each
/// has `midi() == midi`, ordered (|alter|, step index) — simplest first. Uses only
/// single-accidental/natural spellings (|alter| <= 1) when at least two exist, so
/// respell is a clean toggle for accidentals; the D/G/A naturals have no such
/// neighbor, so they fall back to |alter| <= 2 (e.g. D <-> C## <-> Ebb).
fn enharmonic_spellings(midi: i32) -> Vec<Pitch> {
    let collect = |max_alter: i32| {
        let mut out = Vec::new();
        for step in [Step::C, Step::D, Step::E, Step::F, Step::G, Step::A, Step::B] {
            // octave whose natural for `step` sits nearest `midi`
            let octave = ((midi - step.semitone()) as f32 / 12.0).round() as i32 - 1;
            let natural = (octave + 1) * 12 + step.semitone();
            let alter = midi - natural;
            if alter.abs() <= max_alter {
                out.push(Pitch::new(step, alter as i8, octave as i8));
            }
        }
        out.sort_by_key(|p| (p.alter.unsigned_abs(), p.step.index()));
        out
    };
    let simple = collect(1);
    if simple.len() >= 2 { simple } else { collect(2) }
}

/// Next enharmonic spelling of `p` (same `midi()`, cents preserved), cycling.
/// A pitch outside the cycle set (e.g. a triple accidental) normalizes to the
/// simplest spelling.
pub fn respell(p: Pitch) -> Pitch {
    let opts = enharmonic_spellings(p.midi());
    let next = match opts
        .iter()
        .position(|q| q.step == p.step && q.alter == p.alter && q.octave == p.octave)
    {
        Some(i) => opts[(i + 1) % opts.len()],
        None => opts[0],
    };
    Pitch { cents: p.cents, ..next }
}
```

Unit tests (pattern: pitch.rs:133-181):
- `respell(C#4)` yields `Db4` and `respell(Db4)` yields `C#4` — a clean two-way toggle,
  no `B##` in the cycle; `midi() == 61` throughout.
- `respell(C4)` yields `B#3` and back — toggle with the single-accidental neighbor, no
  `Dbb`; `midi() == 60`.
- `respell(D4)` → `C##4` → `Ebb4` → `D4` — the double-accidental fallback for a natural
  with no single-accidental neighbor; `midi() == 62`.
- Octave boundary: `respell(B4)` → `Cb5`, `respell(E4)` → `Fb4` (midi preserved).
- `cents` is carried through unchanged.

**Status: DONE** (commit pending). Implemented in pitch.rs, re-exported from lib.rs:46,
5 unit tests added; `cargo test -p tracken-core` = 119 passed.

## Phase 2 — app command + surfaces  *(DONE)*

Implemented: `respell_selected` (app.rs, after `transpose_selected`), the
"Respell (enharmonic)" item in the `notectx` popup's non-percussion block, and the
`'` (`Key::Apostrophe`) keybinding + toolbar help entry. `J` was unavailable (piano
key), so the binding is the apostrophe. `cargo build`/`clippy` clean, workspace tests
119 passed. GUI click/keypress not driven end-to-end (no input-injection path for the
imgui GUI); `respell_selected` mirrors the trusted `transpose_selected` and the novel
`respell` logic is unit-tested in core.

`tracken-app/src/app.rs`. Mirror `transpose_selected` (app.rs:2280).

```rust
/// Cycle the enharmonic spelling of every pitch in the selection in place.
fn respell_selected(&mut self) {
    let targets = self.targets();
    if targets.is_empty() { return; }
    self.history.begin("respell");
    for nid in targets {
        if let Some((part, vid, _, mut note)) = self.locate_note(nid) {
            if self.part_is_percussion(part) { continue; }
            for p in note.pitches.iter_mut() {
                *p = tracken_core::respell(*p);
            }
            self.history.execute(&mut self.comp,
                Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }));
        }
    }
    self.history.commit();
    self.recompute();
}
```

Surfaces:
1. **Menu item** in the `notectx` popup, inside the `if !is_percussion` block near
   "Pitch offset…" (app.rs:1406-1422):
   ```rust
   if ui.menu_item("Respell (enharmonic)") { self.respell_selected(); }
   ```
   (Percussion targets already fall outside this block, matching the skip.)
2. **Keybinding** in the key-press block (near app.rs:1629): a free non-home-row key,
   e.g.
   ```rust
   if ui.is_key_pressed_no_repeat(Key::Apostrophe) { self.respell_selected(); }
   ```
   Confirm the exact `imgui::Key` variant compiles; `Apostrophe`/`Backslash`/`Slash`
   are all non-conflicting candidates. Add to the toolbar help string (app.rs:497) if a
   binding ships.

## Known constraints

- **`J` is unavailable.** MuseScore respells with `J`, but Tracken's home row is a piano
  keyboard and `J` = semitone 10 (A#/Bb) on note entry (app.rs:88). Every letter is a
  piano key, so the binding must be a non-letter. The right-click menu item is the
  primary, always-available surface; the keybinding is a convenience.
- Respell has no effect on a note already at every option (it just cycles); on a note
  whose spelling somehow falls outside `|alter| ≤ 2` it normalizes to the simplest
  spelling. Both are harmless.

## Non-goals

- Making `spell_midi` truly per-key contextual (proper chromatic spelling on entry).
  Respell is the manual override that makes coarse auto-spelling acceptable.
- Making chromatic arrow-transpose spelling-aware / preserve a manual respell.
- Per-pitch targeting within a chord (respell hits all pitches).
- A "toward sharps / toward flats" directional pair — a single cycle command is enough.

## Completes

feature_ideas.md "Enharmonic spellings" (lines 76-77). On completion, mark it done
there with a one-line summary pointing at this doc, matching the other entries.

## Verification

- `cargo test -p tracken-core` (new `respell` tests pass; existing `spell_midi` /
  `diatonic_upper` tests unaffected).
- Manual: enter an out-of-key note (e.g. `C#` in a flat key), select it, respell via
  menu and via the keybinding → notehead stays on the same line/space region, accidental
  flips (`C#`↔`Db`), playback pitch is unchanged; a chord respells all notes; undo/redo
  restores the prior spelling in one step; a percussion note offers no Respell item and
  the keybinding is a no-op on it.
