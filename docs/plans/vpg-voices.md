# Tracken: VPG staves self-heal their voices at entry

> **Fresh-session note.** Self-contained plan (file:line refs verified 2026-07-03,
> branch `phase-4-instruments`, after the quick-wins plan). Single phase. Commit this
> document first as `docs/plans/vpg-voices.md`.

## Context

VPG entry is designed as auto-distribution: on a part bound to a VPG-backed track, the
user never selects a voice — each held pitch is routed by `occupancy::assign()` to the
lowest free member voice. But every part-creation path (`add_part` editor.rs:507,
`new_clip` app.rs:551, `minimal_project` app.rs:2442) builds exactly one staff voice
(`Voice::new(0)`, `voice_count: 1`), and nothing ever adds more. So on a fresh VPG
part, `assign()` picks index 1 for the second simultaneous note (a missing voice reads
as free — `unwrap_or(&[])`, occupancy.rs:85), and then
`self.voice_id_for_index(vidx)?` (app.rs:1544) finds no such voice and the `?`
**silently drops the note**. Only the hand-built demo project has multi-voice parts.

**Decisions (settled — do not re-ask):**
1. Fix at entry time: the staff **self-heals** — when VPG assignment picks a voice
   index the staff lacks, create that voice on the spot, undoably, inside the already-
   open entry transaction. No bind-time syncing, no new voice-management UI.
2. `Part.voice_count` is currently consumed nowhere (constructor sites only) — leave
   it untouched; do not try to keep it in sync.
3. New core commands `AddVoice` / `RemoveVoice` (the pair is needed because inverses
   must be commands). `RemoveVoice` is only ever produced as an inverse for now.

## Current state (verified)

- Chord entry: `handle_keys` opens the transaction (`history.begin("input")`,
  app.rs:1186), `add_chord_note` (app.rs:1522) executes InsertNote/SetNote inside it,
  commit at app.rs:1229. **`add_chord_note` always runs inside an open transaction —
  the fix must use plain `history.execute`, never `begin`.**
- `add_chord_note` VPG branch: `assign(staff, members, onset, dur)` →
  `VoiceAssignment::Assign(vi)` (0..member_count); rejection already sets
  `self.status`. Then `let vid = self.voice_id_for_index(vidx)?;` — the failing line.
- `Staff.voices: IndexMap<VoiceId, Voice>`; `Voice { index: u8, elements }` with
  `Voice::new(index)`; iteration order = insertion order (layout/compile iterate
  `values()`); `Voice` is Clone.
- Command conventions (command.rs): `apply` returns the inverse boxed;
  `part_staff(comp, clip, part)` helper resolves `&mut Staff`; see the
  `AddStaffEvent`/`RemoveStaffEvent` pair for the add/remove-with-exact-restore shape
  and its round-trip test.

## Phase 1 (only) — AddVoice/RemoveVoice + entry self-heal

1. **command.rs**: `AddVoice { clip: ClipId, part: PartId, id: VoiceId, value: Voice }`
   — appends into `staff.voices`; inverse `RemoveVoice { clip, part, id }`.
   `RemoveVoice` must use `shift_remove` (not `swap_remove`) so undo/redo preserves
   voice order exactly; its inverse is `AddVoice` carrying the removed `Voice` —
   note this restores the voice at the END of the map, which is correct only because
   `AddVoice` always appends; assert order in the test via a redo/undo round trip
   (model on `staff_event_add_remove_preserves_order_on_undo`).
2. **app.rs `add_chord_note`**: replace the failing line with:
   ```rust
   let vid = match self.voice_id_for_index(vidx) {
       Some(v) => v,
       // A VPG member voice the staff doesn't have yet: create it in the
       // open entry transaction (handle_keys began it).
       None if is_vpg => {
           let id: VoiceId = self.comp.ids.fresh();
           self.history.execute(
               &mut self.comp,
               Box::new(AddVoice { clip: self.clip, part, id, value: Voice::new(vidx) }),
           );
           id
       }
       None => return None,
   };
   ```
   plus the import. (The Single-staff `None` arm is unreachable in practice; keep it
   as a guard.)
3. **Tests** (command.rs): `add_voice_round_trips` — apply AddVoice to a one-voice
   staff, check the voice exists with the right index; undo restores the exact
   original `voices` map (ids and order); redo re-adds. A second test:
   removing (via the inverse) a voice that carries notes and undoing restores its
   elements intact.
4. Commit: `VPG staves self-heal missing member voices at entry`.

## Verification

`cargo test --workspace` green, zero-warning build. GUI check (user): on a track set
to VPG with N>1 members, bind a part, hold a chord — notes distribute across member
voices with per-member colors, V-buttons grow as voices appear, undo removes both the
notes and any voices created by that entry, and over-filling all members still shows
the "VPG full" status.
