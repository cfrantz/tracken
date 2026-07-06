# Features

## ~~Clip Tabs~~ (done)
Display all clip tabs when opening a file.

## ~~Dotted notes~~ (done)
Add a widget or method for entering dotted notes.

## ~~Tuplets~~ (done)
Add a widget or method for entering tuplets (e.g. triplets).

## ~~Slides and gliss~~ (done)
Add the ability to notate slides and glissando.

## ~~Trills~~ (done)
Add the ability to create trills.

## ~~Pitch bend events~~ (done)
Add the ability to add pitch-bend events.  Allow adjusting the pitch of
a note by cents to allow for microtonal music.

## ~~See notation during playback~~ (done)
Optionally show music notation while playing back the entire arrangement.
Perhaps achieve by activating the relevant clip tab and showing the
playhead in that clip.

## ~~Text Events~~ (done)
Allow placement of arbitrary "text events" into the score.  Text events
don't affect playback in any way, but can be inserted into the score for
keeping notes or for interpretation of the saved data by other programs.

A text event is a box that can hold an arbitrary text string and has many configurable properties.
- The box may be positioned arbitrarily.
- The text font size can be adjusted.
- The box has a background color (with alpha).
- The box has an outline color (with alpha).
- The box outline has a line thickness (default 1.0).
- The box can have a line segment from the box to the location of the event in the score.
- The line segment can be articulated with 2 or more joints; the endpoints of the line and the joints can be adjusted with the mouse.
- The line segment has a color and thickness.  It defaults to the color and thickness of the box outline.

(done — positionable/styleable `TextEvent` boxes with configurable font size, background/
outline colors + alpha, outline thickness, and a multi-jointed leader line (draggable
endpoints/joints) to the event's score location; docs/plans/text-events.md,
docs/plans/leader-joints.md. Playback-inert; serves as the basis for the annotations below.)

Text events will be used as the basis for adding other arbitrary events/annotations into the score.
- ~~After completing text events, we'll refactor pitch bend events to use a text event to display/control its annotation.~~ (done — a note's cents offset is now a positionable/styleable `cents_label` TextEvent box; docs/plans/pitch-bend-textevent.md)

### ~~Midi program change events~~ (done)
We'll use the text-event infrastructure to allow tracks (or voices in VPGs) to change their midi instrument at a particular time in the score.

(done — score-placed program-change boxes (`StaffEventKind::ProgramChange`) with a
SoundFont-preset picker and optional target voice; applied at compile time from the
latest change at/before each note's onset; docs/plans/program-change.md)

### ~~Midi effects controls~~ (done)
We'll use the text-event infrastructure to allow management of continuous controllers and set values for common controllers like reverb and chorus. (done — score-placed `RawMidi`/`ControlChange` boxes with a named-CC picker + value slider; docs/plans/cc-effects.md)

## ~~More ui & color improvements~~ (done)
- ~~Allow selecting color of tracks that don't have VPGs~~ (done)
- ~~Background color of the track headers (should default to a darkened version of the track's color, or gray for tracks with VPGs. menu-item to open color picker for override).~~ (done)
- ~~Make the voice buttons (V0, V1, ...) have the color of their voice.  Brighten when selected.~~ (done)
- ~~Make the duration buttons (whole, half, etc) display an icon of their note rather than a word.  Difficult with the Leland font because of how it sizes and scales.  Probably have to create images of the items and scale them appropriately into the buttons.~~ (done — pre-composed Leland note-glyph images)
- ~~Add 32nd notes as a duration.~~ (done)
- ~~Add 64th notes as a duration.~~ (done — added flag32nd/64th glyphs)
- ~~Collapse the tuplets buttons into a single button or combo-box widget.~~ (done — Tuplet combo)

## Track header improvements
- Allow vertical drag on the seam between two tracks or at track boundaries to set the track's vertical size.  Helpful for tracks with notes/items well above or below the staff.

## ~~Hide voices~~ (done)
When a part has multiple voices (such as a VPG) and the notation gets dense, allow
hiding voices to declutter.

(done — right-click a voice button (V0, V1, …) to toggle "Hide voice"/"Show voice" for
that voice of the active part; hidden buttons render darkened. Display-only filter:
`layout_clip` takes a hidden `(part, voice)` set and omits those voices from both the
drawn glyphs and the accidental plan, while playback (compile) is unaffected. Hiding the
active voice moves note entry to the lowest still-visible voice.)

## Zoom
- ~~Allow a horizontal spacing slider in the arranger similar to the one in the track editor.~~ (done)
- Allow an overall zoom in the track editor to scale the entire layout.

## Tempo map
Allow changing tempo.
- What is the best approach?  Tempo events in fragments or tempo events set on the arranger.

## Other music-notation symbols
- Hairpins between dynamic markers.  Allow a section to swell from mezzo forte to fortissimo.
- Octave symbols 8va, 8vb, 15ma, 15mb.
- Should we retrofit dynamics into displaying like text events?  Would allow arbitrary positioning when things are crowded, but would make handling hairpins more difficult.

## ~~Enharmonic spellings~~ (done)
In musescore, I can have control over how out-of-key notes are spelled (either with a sharp or flat) by moving a note up or down.  Lets investigate and disucss how this should work.

(done — pitch is already a spelled `Step`+`alter`+`octave`, so a `respell` command
cycles a selected note's spelling in place (same sounding pitch), preferring
single-accidental toggles like C#↔Db and only using double accidentals for D/G/A
naturals. Surfaced as a note right-click "Respell (enharmonic)" item and the `'` key;
percussion is skipped. docs/plans/enharmonic.md)

## Arranger Timeline
What does the ruler on the timeline represent (measures?).
- How should the ruler be affected by parts that change time signature?
- Should we show smaller divisions within the ruler at appropriate zoom levels?

## Global MIDI properties
How should we apply effects or other controller-change events that are meant to be a default setting for a track or voice? (e.g. chorus or reverb that would apply to all fragments placed into a track).

## ~~Transposing instruments~~ (done)
Allow an instrument to sound a fixed number of semitones away from how it is written
in notation (e.g. a bass that sounds an octave below its notation).

(done — `Instrument.transpose` (semitones, serde-default 0) folded into the placement
transpose at compile time in `lower_part`, so playback shifts but notation stays as
written; edited via a "Transpose" field in the Instruments panel.)

# ~~Percussion Tracks~~ (done)
How should we add percussion tracks?
- Most of the framework is present for rendering; need to select appropriate percussion symbols.  
- The midi mapping from notes to particular percussion sounds can be somewhat odd.  Musescore presents a gui with buttons and drum names to assist.

(done — fixed GM drum map with per-drum staff rows and x/circle-x/diamond noteheads,
drum palette + home-row entry, channel-9 drum-kit tracks through the existing compile
path, row-stepping transpose/drag; docs/plans/percussion.md)

# MIDI input
It'd be nice to allow note input from a MIDI controller.

# Live input
After we have input with a midi controller, it might be appropriate to support live input.
- Add a metronome / click track?
- Quantization (optional) to correct errors?
