# Assets

User-provided resources. These are **not** committed (see `.gitignore` for the SoundFont);
place them here locally. Paths the code currently expects:

| File                | Purpose                                  | Used by                          |
|---------------------|------------------------------------------|----------------------------------|
| `assets/Leland.otf` | SMuFL music-notation font (glyphs)       | `spike_imgui`, notation renderer |
| `assets/*.sf2`      | SoundFont for `rustysynth` playback      | `spike_tone`, audio engine       |
| Font Awesome 5 (free) | UI toolbar / command icons (v5)        | app shell (later)                |

## Where to get them

- **Leland** — the SMuFL font shipped with MuseScore (SIL OFL). Drop `Leland.otf` here.
  Its `glyphnames`/metadata JSON drives the semantic-name → codepoint mapping (Phase 3).
- **SoundFont** — any General MIDI `.sf2` (e.g. a free GM soundfont). Any filename ending
  in `.sf2`; the spike picks the first it finds.
- **Font Awesome 5 Free** — for UI icons. Wire-up comes with the app shell; note the
  preference for v5 over newer releases.

## Spikes

- `cargo run -p tracken-engine --example spike_tone` — plays a chord and reports whether
  `rustysynth.render()` allocates on the audio thread (RT-safety check).
- `cargo run -p tracken-app --example spike_imgui` — opens an imgui window and draws a
  staff with SMuFL glyphs from Leland.
