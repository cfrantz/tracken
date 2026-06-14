# Editor behavior — working discussion

A design discussion for refining the notation editor before deciding next steps.
Claude's proposals are below; respond inline under each **Your response** block (and
add your own topics in §6). Once we converge, the decisions get folded into
`DESIGN.md` and drive the implementation.

---

## 0. What the editor does today (Phase 3c) and the rough edges

- **Always-on input**: any piano key inserts immediately. The QWERTY is also our
  command surface, so this overloads as we add commands.
- **Separate cursor + selection**: a yellow insertion cursor *and* a clicked-note
  selection are two different things. Most editors unify them.
- **Advance-after-each-note**: every key inserts one note and advances the cursor.
  So there is **no way to enter a chord / simultaneity** — the thing VPGs are about.
- **No rests**: gaps render as empty space, not rest glyphs.
- **No note editing**: can't retune, re-duration, or re-spell a placed note; only
  insert/delete.
- **Snap grid == note duration**: clicking snaps to the current duration, conflating
  two concepts the README treats separately ("snap-to-grid").

---

## 1. Modal vs. modeless input (foundational)

- **Modeless / tracker-style (Claude recommends):** a persistent **edit cursor**
  (onset + staff + voice) always exists. Note keys always enter at the cursor;
  arrows move it. Matches the tracker DNA; commands live on modifiers/dedicated
  keys to avoid collisions with bare letters.
- **Modal / MuseScore-style:** an explicit "note input mode" (toggle `N`/Enter);
  outside it, letters are free for commands.

**Rationale:** modeless is truer to the tracker identity and avoids a hidden mode,
at the cost of discipline keeping commands off bare letters.

**Your response:**

Lets go for a modification of  the modeless style: we can use the lower
row of the keyboard as the piano (Z=C, S=C#, X=D, etc) and use the modifier
keys (shift and alt) for octave-up and octave-down.  This leaves the
QWERTY and number rows for commands or palette selections and keeps combos
like Ctrl+C or Ctrl+V open for their common usages (e.g. copy/paste for example).

---

## 2. Chord / simultaneity entry (where the VPG concept lives)

- **Hold-to-chord (Claude recommends):** the first key-down of a group inserts at
  the cursor; any key pressed *while another is still held* stacks at the **same
  onset**; when all keys release, the cursor advances by the duration. On a
  **Single** staff this builds a chord in the active voice; on a **VPG** staff the
  held keys auto-distribute across voices (`occupancy::assign`), with rejection
  feedback past the member count. Reuses the note-on/off-on-hold audition; "play
  the chord in" literally works; best fit for VPG = simultaneity-across-voices.
- **Explicit add-interval:** MuseScore-style — enter a note, then modifier+key adds
  intervals to the current chord without advancing.
- **Tracker-cell style:** advance only on an explicit step (Space/Right); each key
  at the current position fills the next free voice. Very deliberate / chip-tracker.

**Open sub-question:** advance on *all-keys-released*, or only on an explicit step?
(Released-based is fluid but can mis-group during fast playing.)

**Your response:**
Hold-to-chord with all-keys-released advancing.


---

## 3. Rests: auto-derived vs. explicit

- **Auto-derived (Claude recommends):** model stays note-only (gaps implicit, as the
  absolute-onset voice model already allows); the **layout engine derives rests** to
  fill gaps within each measure from the meter. "Entering a rest" = advancing the
  cursor over empty time. Keeps editing fluid and the model clean. (Real layout
  addition: gap -> rest decomposition per meter.)
- **Explicit rests:** a rest key inserts a stored `Rest`. More manual; exact control
  over placement/spelling.

**Your response:**
Auto-derived.  There should be an option to display or hide the rest symols in the notation.

---

## 4. Note editing & navigation (the missing verbs)

Assuming a unified cursor/selection, proposed verbs:

- **Up/Down**: transpose the selected note (diatonic step; modifier = chromatic).
- **Left/Right**: navigate note-to-note when a note is selected; move the cursor by
  the **grid** when in empty space.
- **Set duration on selection**: choosing a duration retroactively applies to the
  selected note.
- **Accidental toggle / enharmonic re-spell**, **tie**, **delete** (delete exists).
- A dedicated **snap-grid** setting (1/4 ... 1/32), decoupled from entered duration.

**Your response:**
Accept all.


---

## 5. Claude's overall recommendation

A **modeless editor with one cursor, hold-to-chord entry (the VPG showcase),
auto-rests, and a standard set of note-editing verbs**. #1 and #2 shape the rest.

Two questions Claude most wants answered:
1. Modal vs. modeless?
2. Which chord-entry model — and does "play the chord in by holding keys" match how
   you picture composing for VPGs?

**Your response:**
1. Modeless, but with the modifications to the keyboard discussed earlier.
2. chord-entry as answered earlier.


---

## 6. Your own topics / exposition

(Add anything not covered above: cursor visualization, multi-staff editing, tuplets,
keybinding philosophy, MIDI-controller input, mouse-vs-keyboard balance, etc.)

1. We need the notation widget to display additional symbols besides musical notes:
   - Bar lines
   - Time signatures
   - Clef changes
   - Dynamics and hairpins
   - Note-to-note symbols: Ties, slurs, slides, gliss
   - Other staff symbols ("8 v.a.", "8 v.b.", etc).
2. There should be an option to display a background grid in a light-grey (but themeable) color.
3. How do we handle entering tuplets?
4. How will selection, copy and paste work?
5. I'd like to be able to drag selections to transpose or move them in time.
6. At some point we need to implement simple beaming.


