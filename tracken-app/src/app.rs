//! Application state and the modeless notation editor (Phase 3d).
//!
//! A persistent edit cursor (onset + active part + active voice); the home row is
//! a one-octave piano (Shift/Alt = octave up/down); the number row sets durations.
//! Notes are entered hold-to-chord: keys held together stack at one onset and the
//! cursor advances when all release — on a Single staff they form a chord in the
//! active voice, on a VPG they auto-distribute across member voices. Editing verbs
//! (transpose, navigate, set-duration, delete) and undo/redo round it out.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use imgui::Key;
use indexmap::IndexMap;
use tracken_core::command::{
    sorted_index, AddClip, AddPlacement, InsertNote, RemoveClip, RemoveNote, RemovePlacement,
    SetBindingTrack, SetBindingTranspose, SetClipLength, SetNote,
    SetPlacementStart, SetClef, SetKey, SetMeterMap, AddStaffEvent, RemoveStaffEvent, SetStaffEvent, AddVoice,
};
use tracken_core::layout::{layout_clip, measure_starts, Layout};
use tracken_core::occupancy::{assign, VoiceAssignment};
use tracken_core::*;
use tracken_engine::{soundfont_presets, Engine, PresetInfo};

use crate::docking::{Dock, DockNodeFlags};
use crate::font_awesome_5 as fa;
use crate::notation::{draw_layout, RenderOpts, VoicePalette};

/// Major-key tonic name for a signature of `fifths` (−7..=7).
fn key_name(fifths: i8) -> &'static str {
    match fifths {
        -7 => "Cb",
        -6 => "Gb",
        -5 => "Db",
        -4 => "Ab",
        -3 => "Eb",
        -2 => "Bb",
        -1 => "F",
        0 => "C",
        1 => "G",
        2 => "D",
        3 => "A",
        4 => "E",
        5 => "B",
        6 => "F#",
        7 => "C#",
        _ => "?",
    }
}

/// Key-picker entries: label + fifths, all 15 signatures flat-to-sharp.
fn key_choices() -> impl Iterator<Item = (String, i8)> {
    (-7i8..=7).map(|fifths| {
        let label = match fifths.signum() {
            -1 => format!("{} ({}b)", key_name(fifths), -fifths),
            1 => format!("{} ({}#)", key_name(fifths), fifths),
            _ => format!("{} (0)", key_name(fifths)),
        };
        (label, fifths)
    })
}

/// Meter presets offered before "Custom…" in every meter picker.
const METER_PRESETS: [(u8, u8); 7] = [(4, 4), (3, 4), (2, 4), (2, 2), (6, 8), (9, 8), (12, 8)];

/// Track-roster + instrument-editor panels (child module so it can reach the
/// private `App` fields).
#[path = "roster.rs"]
mod roster;

/// Fragment tab bar + gutter/notation editor body (child module so it can
/// reach the private `App` fields).
#[path = "editor.rs"]
mod editor;

/// Home-row piano: (key, semitone offset from the base octave's C).
const HOME_ROW: [(Key, i32); 12] = [
    (Key::Z, 0),
    (Key::S, 1),
    (Key::X, 2),
    (Key::D, 3),
    (Key::C, 4),
    (Key::V, 5),
    (Key::G, 6),
    (Key::B, 7),
    (Key::H, 8),
    (Key::N, 9),
    (Key::J, 10),
    (Key::M, 11),
];

const DRUM_KEYS: [(Key, u8); 12] = [
    (Key::Z, 36),
    (Key::X, 38),
    (Key::C, 42),
    (Key::V, 46),
    (Key::B, 44),
    (Key::N, 45),
    (Key::M, 48),
    (Key::S, 37),
    (Key::D, 50),
    (Key::G, 49),
    (Key::H, 51),
    (Key::J, 53),
];

struct AuditionNote {
    channel: u8,
    key: u8,
    bank: u16,
    program: u8,
}

/// A copied note, with onset relative to the selection start, for paste.
#[derive(Clone)]
struct ClipNote {
    rel: MusicalTime,
    voice_index: u8,
    note: Note,
}

/// Canvas drag state (screen-relative coords).
#[derive(Clone, Copy)]
enum Interaction {
    Idle,
    Marquee { start: [f32; 2], cur: [f32; 2] },
    DragNotes { start: [f32; 2], cur: [f32; 2] },
    /// A text event's box being dragged; `orig_*` are its offsets at press.
    DragText { id: TextEventId, start: [f32; 2], cur: [f32; 2], orig_dx: f32, orig_dy: f32 },
    /// A leader vertex being dragged; `orig` is its offset at press.
    DragLeaderPoint { id: TextEventId, index: usize, start: [f32; 2], cur: [f32; 2], orig: [f32; 2] },
}

/// Where a `TextEvent` lives in the model — the two overlay-editable owners.
/// Both are keyed on the event's `TextEventId`; the owner only drives how a
/// mutation is committed (a staff event vs. the note's `cents_label`).
#[derive(Clone, Copy)]
enum TeOwner {
    Staff { part: PartId, at: usize },
    Note { part: PartId, voice: VoiceId, note: NoteId },
    /// A program-change staff event's embedded label (event index `at`).
    ProgramChange { part: PartId, at: usize },
    /// A control-change (RawMidi) staff event's embedded label (event index `at`).
    RawMidi { part: PartId, at: usize },
}

impl TeOwner {
    /// The `(part, staff-event index)` for owners whose `onset` is their own and
    /// can be retimed — every staff-event annotation (text events, program
    /// changes, future CC/effects). `None` for note-owned boxes, whose time is
    /// the note's.
    fn staff_location(&self) -> Option<(PartId, usize)> {
        match *self {
            TeOwner::Staff { part, at }
            | TeOwner::ProgramChange { part, at }
            | TeOwner::RawMidi { part, at } => Some((part, at)),
            TeOwner::Note { .. } => None,
        }
    }
}

/// The embedded annotation box of a staff-event kind, mutably. The single point
/// where staff-event-based annotations opt into the shared retime / box-drag
/// machinery — a new kind adds one arm here.
fn staff_event_label_mut(kind: &mut StaffEventKind) -> Option<&mut TextEvent> {
    match kind {
        StaffEventKind::Text(te) => Some(te),
        StaffEventKind::ProgramChange { label, .. } => Some(label),
        StaffEventKind::RawMidi { label, .. } => Some(label),
        _ => None,
    }
}

/// Common MIDI continuous controllers offered in the CC picker, in the order
/// they appear in the combo. The first entry (Reverb) is the creation default.
const CC_NAMES: &[(u8, &str)] = &[
    (91, "Reverb"),
    (93, "Chorus"),
    (7, "Volume"),
    (11, "Expression"),
    (10, "Pan"),
    (1, "Modulation"),
    (64, "Sustain"),
    (74, "Cutoff"),
    (71, "Resonance"),
    (94, "Detune"),
    (95, "Phaser"),
];

/// Friendly name for a controller number, if it is a commonly-named one.
fn cc_name(controller: u8) -> Option<&'static str> {
    CC_NAMES.iter().find(|(n, _)| *n == controller).map(|(_, name)| *name)
}

/// Derived box text for a control-change annotation, e.g. `"Reverb: 64"` or
/// `"CC74: 30"` for an unnamed controller.
fn cc_label(controller: u8, value: u8) -> String {
    match cc_name(controller) {
        Some(name) => format!("{name}: {value}"),
        None => format!("CC{controller}: {value}"),
    }
}

/// A text event collected for the overlay: an owned snapshot with everything
/// needed to place, hit-test, draw, and route edits for it — whether it is a
/// free staff text event or a note's derived cents annotation.
struct TeInstance {
    te: TextEvent,
    /// Displayed string. Equals `te.text` for staff events; derived from the
    /// note's cents for `cents_label` boxes (whose `te.text` is empty).
    display: String,
    /// True for cents boxes: text is derived and not panel-editable.
    derived_text: bool,
    onset: MusicalTime,
    /// Index into `self.layout.staves` (the owning part's staff).
    staff_index: usize,
    owner: TeOwner,
}

/// A placement segment being dragged in the arranger (horizontal = time, vertical
/// = remap the grabbed part to another track lane).
#[derive(Clone, Copy)]
struct ArrDrag {
    id: PlacementId,
    part: PartId,
    orig_start: MusicalTime,
    press: [f32; 2],
    cur: [f32; 2],
}

/// What the (single) engine is currently playing.
#[derive(Clone, Copy, PartialEq)]
enum PlayScope {
    Composition,
    Fragment,
}

const ARR_GUTTER: f32 = 96.0; // track-name column width
const ARR_LANE_H: f32 = 30.0; // arranger lane height
const ARR_BEAT_PX: f32 = 14.0; // pixels per quarter note
const ARR_RULER_H: f32 = 18.0;

pub struct App {
    comp: Composition,
    history: History,
    clip: ClipId,
    /// Fragments open as editor tabs, in tab order.
    open_clips: Vec<ClipId>,
    /// Tab to force-select next frame (programmatic clip selection).
    pending_tab: Option<ClipId>,
    layout: Layout,
    metrics: FontMetrics,
    leland: imgui::FontId,
    space: f32,
    h_spacing: f32,
    arr_h_spacing: f32,
    palette: VoicePalette,
    engine: Option<Engine>,
    /// Fallback .sf2 when the composition names no backend (also File > New's).
    default_soundfont: PathBuf,
    /// Presets of the loaded SoundFont, for the instrument editor's picker.
    presets: Vec<PresetInfo>,
    duration_textures: HashMap<String, imgui::TextureId>,

    // editor state
    cursor: MusicalTime,
    active_part: PartId,
    active_voice: u8,
    /// `(part, voice index)` pairs hidden from the notation (display only —
    /// playback still includes them). Toggled from the voice buttons.
    hidden_voices: HashSet<(PartId, u8)>,
    duration: MusicalDuration,
    dots: u8,
    tuplet: Option<(u32, u32)>,
    grid: MusicalDuration,
    base_octave: i8,
    show_rests: bool,
    show_grid: bool,
    selection: Vec<NoteId>,
    clipboard: Vec<ClipNote>,
    interaction: Interaction,
    press_note: Option<NoteId>,
    selected_text_event: Option<TextEventId>,
    /// Panel edit buffer for the selected text event, kept across frames so
    /// in-progress typing/slider drags aren't lost to a per-frame reload.
    te_edit: Option<(TextEventId, TextEvent)>,
    /// Persistent (controller, value) buffer for a selected CC annotation's
    /// inspector, so the Value slider survives per-frame reloads mid-drag
    /// (imgui would otherwise reset it to the committed value each frame).
    te_cc: Option<(TextEventId, u8, u8)>,
    right_click_pos: Option<[f32; 2]>,
    arr_selection: Option<PlacementId>,
    arr_drag: Option<ArrDrag>,
    /// Whether the Arranger window was focused last frame (Delete-key routing).
    arr_focused: bool,
    sel_track: Option<TrackId>,
    /// In-progress VPG member color while its picker popup is open: `(track,
    /// member index, rgb)`. Kept across frames so a live drag doesn't snap back.
    color_edit: Option<(TrackId, usize, [f32; 3])>,
    sel_inst: Option<InstrumentId>,
    rename_buf: String,
    path: Option<PathBuf>,
    play_scope: PlayScope,
    follow_playback: bool,
    playhead_content_x: Option<f32>,
    /// Arranger playhead x in child-content space (scroll-independent), set
    /// while the playhead is drawn; drives the arranger page-flip.
    arr_playhead_x: Option<f32>,

    // chord-in-progress state
    held: HashMap<i32, (u8, u8)>, // semitone offset -> (channel, midi key) sounding
    chord_onset: Option<MusicalTime>,
    chord_single_note: Option<NoteId>,
    chord_any: bool,
    active_drum: u8,

    // custom-meter popup state; `pending_popup` defers `open_popup` to the
    // window scope where the popup is declared (imgui popup ids are hashed
    // against the current window's id stack, so opening from inside a nested
    // menu would never match).
    custom_meter_num: i32,
    custom_meter_den: i32,
    technique_buf: String,
    cents_buf: i32,
    tuplet_num_buf: i32,
    pending_popup: Option<String>,

    status: String,
}

impl App {
    pub fn new(
        leland: imgui::FontId,
        space: f32,
        metrics: FontMetrics,
        soundfont: &Path,
        duration_textures: HashMap<String, imgui::TextureId>,
    ) -> Self {
        let comp = minimal_project(soundfont);
        let clip = *comp.clips.keys().next().unwrap();
        let active_part = *comp.clips[&clip].parts.keys().next().unwrap();
        let rename_buf = comp.clips[&clip].name.clone();
        let layout = layout_clip(&comp.clips[&clip], &metrics, 1.0, &HashSet::new());

        let mut app = App {
            comp,
            duration_textures,
            history: History::default(),
            clip,
            open_clips: vec![clip],
            pending_tab: None,
            layout,
            metrics,
            leland,
            space,
            h_spacing: 1.0,
            arr_h_spacing: 1.0,
            palette: VoicePalette::default_palette(),
            engine: None,
            default_soundfont: soundfont.to_path_buf(),
            presets: Vec::new(),
            cursor: MusicalTime::ZERO,
            active_part,
            active_voice: 0,
            hidden_voices: HashSet::new(),
            duration: MusicalDuration::quarters(1),
            dots: 0,
            tuplet: None,
            grid: MusicalDuration::quarters(1),
            base_octave: 4,
            show_rests: true,
            show_grid: true,
            selection: Vec::new(),
            clipboard: Vec::new(),
            interaction: Interaction::Idle,
            press_note: None,
            selected_text_event: None,
            te_edit: None,
            te_cc: None,
            right_click_pos: None,
            arr_selection: None,
            arr_drag: None,
            arr_focused: false,
            sel_track: None, // load_comp/rebuild below default these
            color_edit: None,
            sel_inst: None,
            rename_buf,
            path: None,
            play_scope: PlayScope::Composition,
            follow_playback: false,
            playhead_content_x: None,
            arr_playhead_x: None,
            held: HashMap::new(),
            chord_onset: None,
            chord_single_note: None,
            chord_any: false,
            active_drum: 38,
            custom_meter_num: 4,
            custom_meter_den: 4,
            technique_buf: String::new(),
            cents_buf: 0,
            tuplet_num_buf: 3,
            pending_popup: None,
            status: String::new(),
        };
        app.sel_track = app.comp.tracks.keys().next().copied();
        app.sel_inst = app.comp.instruments.keys().next().copied();
        app.rebuild_engine();
        app
    }

    /// The .sf2 the composition's backend names, else the app default.
    fn soundfont_path(&self) -> PathBuf {
        self.comp
            .backends
            .values()
            .map(|b| match &b.kind {
                BackendKind::SoundFont { path } => path.clone(),
            })
            .next()
            .unwrap_or_else(|| self.default_soundfont.clone())
    }

    fn part_is_percussion(&self, part: PartId) -> bool {
        self.comp
            .clips
            .get(&self.clip)
            .and_then(|c| c.parts.get(&part))
            .map_or(false, |p| p.kind == PartKind::Percussion)
    }

    fn active_part_is_percussion(&self) -> bool {
        self.part_is_percussion(self.active_part)
    }

    /// (Re)create the audio engine from the composition's SoundFont and refresh
    /// the preset list. Called at startup, on file open/new, and when the
    /// SoundFont changes.
    fn rebuild_engine(&mut self) {
        let path = self.soundfont_path();
        self.engine = None; // release the audio device before reopening it
        let perf = match self.play_scope {
            PlayScope::Composition => compile(&self.comp),
            PlayScope::Fragment => compile_clip(&self.comp, self.clip),
        };
        match Engine::new(perf, &path) {
            Ok(e) => {
                self.engine = Some(e);
                self.status = format!("audio ready ({})", path.display());
            }
            Err(e) => self.status = format!("audio unavailable: {e}"),
        }
        self.presets = soundfont_presets(&path).unwrap_or_default();
    }

    pub fn frame(&mut self, ui: &imgui::Ui) {
        self.validate_ui_state();
        self.handle_keys(ui);
        self.follow_playback_logic();

        ui.main_menu_bar(|| {
            ui.menu("File", || {
                if ui.menu_item("New") {
                    self.file_new();
                }
                if ui.menu_item("New Demo") {
                    let sf = self.default_soundfont.clone();
                    self.load_comp(build_demo(&sf));
                    self.path = None;
                }
                if ui.menu_item("Open...") {
                    self.file_open();
                }
                if ui.menu_item("Save") {
                    self.file_save();
                }
                if ui.menu_item("Save As...") {
                    self.file_save_as();
                }
                ui.separator();
                if ui.menu_item("Set SoundFont...") {
                    self.pick_soundfont();
                }
            });
        });

        self.dockspace(ui);

        ui.window("Tracken").build(|| {
            self.fragment_tabs(ui);
            if self.open_clips.is_empty() {
                ui.text_disabled("no fragment open — use + to create or reopen one");
                return;
            }
            self.transport_row(ui);
            ui.separator();
            self.toolbar(ui);
            ui.separator();
            self.editor_body(ui);
            ui.text_disabled(&self.status);
            ui.text_disabled("home row = piano  |  Shift/Alt = octave  |  1-5 = duration  |  . = dots  |  , = tuplet  |  arrows = move/transpose  |  ' = respell  |  Ctrl+Z/Y = undo");
        });

        // The closure below only runs while the Arranger is visible; default to
        // unfocused so a hidden (dock-tabbed-away) arranger can't keep
        // capturing the Delete key.
        self.arr_focused = false;
        ui.window("Arranger")
            .build(|| {
                self.arr_focused = ui.is_window_focused_with_flags(
                    imgui::WindowFocusedFlags::ROOT_AND_CHILD_WINDOWS,
                );
                // Composition transport: play the whole arrangement.
                let playing = self.engine.as_ref().is_some_and(|e| e.is_playing());
                match transport_cluster(ui, "comp", "composition", playing) {
                    TransportAction::PlayPause if playing => self.pause(),
                    TransportAction::PlayPause => self.play_composition(),
                    TransportAction::Stop => self.pause(),
                    TransportAction::ToStart => self.rewind_to_start(),
                    TransportAction::Back => self.transport_skip(-1.0),
                    TransportAction::Forward => self.transport_skip(1.0),
                    TransportAction::None => {}
                }
                ui.same_line();
                if selected_button(ui, format!("{}", fa::ICON_LOCATION_ARROW), self.follow_playback) {
                    self.follow_playback = !self.follow_playback;
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text("Follow playback in the clip editor");
                }
                if let Some(e) = &self.engine {
                    let active = self.play_scope == PlayScope::Composition && e.is_playing();
                    ui.same_line();
                    ui.text(format!(
                        "{:.2}s {}",
                        e.playhead_seconds(),
                        if active { fa::ICON_PLAY } else { fa::ICON_STOP }
                    ));
                }
                ui.same_line();
                ui.text("Spacing:");
                ui.same_line();
                ui.set_next_item_width(100.0);
                ui.slider("##arr_hspace", 0.5, 3.0, &mut self.arr_h_spacing);
                ui.same_line();
                ui.text_disabled("drag: x=time, y=remap track  |  right-click: transpose/delete");
                ui.separator();
                // Scroll region so an arrangement wider (or taller) than the
                // window stays reachable; the transport row above stays fixed.
                ui.child_window("arr_scroll")
                    .size([0.0, 0.0])
                    .horizontal_scrollbar(true)
                    .build(|| {
                        self.arranger_canvas(ui);
                        // Page-flip the arranger with the playhead during
                        // playback (always — unlike the clip editor, this is
                        // not gated on the follow toggle). Same 90%/10%
                        // thresholds as the clip editor.
                        if let Some(x) = self.arr_playhead_x {
                            if self.engine.as_ref().is_some_and(|e| e.is_playing()) {
                                let vis = ui.window_size()[0];
                                let sx = ui.scroll_x();
                                if x > sx + 0.9 * vis || x < sx {
                                    ui.set_scroll_x((x - 0.1 * vis).max(0.0));
                                }
                            }
                        }
                    });
            });

        self.tracks_panel(ui);
        self.instruments_panel(ui);
        self.text_event_panel(ui);
    }

    /// Fullscreen pass-through dockspace all the app windows dock into. The
    /// arrangement persists via imgui.ini; the default layout is built only
    /// when the dockspace node doesn't exist yet (first run / deleted ini).
    fn dockspace(&mut self, ui: &imgui::Ui) {
        let (pos, size) = crate::docking::main_viewport_work_rect();
        let _pad = ui.push_style_var(imgui::StyleVar::WindowPadding([0.0, 0.0]));
        let _round = ui.push_style_var(imgui::StyleVar::WindowRounding(0.0));
        let _border = ui.push_style_var(imgui::StyleVar::WindowBorderSize(0.0));
        ui.window("##dockhost")
            .position(pos, imgui::Condition::Always)
            .size(size, imgui::Condition::Always)
            .flags(
                imgui::WindowFlags::NO_TITLE_BAR
                    | imgui::WindowFlags::NO_COLLAPSE
                    | imgui::WindowFlags::NO_RESIZE
                    | imgui::WindowFlags::NO_MOVE
                    | imgui::WindowFlags::NO_BRING_TO_FRONT_ON_FOCUS
                    | imgui::WindowFlags::NO_NAV_FOCUS
                    | imgui::WindowFlags::NO_BACKGROUND
                    | imgui::WindowFlags::NO_DOCKING,
            )
            .build(|| {
                // Bumping the id rebuilds the default layout once for inis from
                // older builds: "2" retired the pre-Clips-removal layout, "3"
                // adds the docked Text Event panel.
                let ds = ui.new_id_str("TrackenDockSpace3");
                if !Dock.dock_builder_has_node(ds) {
                    build_default_layout(ds, size);
                }
                Dock.dock_space(ds, [0.0, 0.0], DockNodeFlags::PASS_THRU_CENTRAL_NODE);
            });
    }

    // ---- file (save / load) ----

    fn file_save(&mut self) {
        match self.path.clone() {
            Some(p) => self.save_to(&p),
            None => self.file_save_as(),
        }
    }

    fn file_save_as(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Tracken", &["tracken", "json"])
            .set_file_name("untitled.tracken")
            .save_file()
        {
            self.save_to(&path);
        }
    }

    fn save_to(&mut self, path: &Path) {
        match self.comp.to_json() {
            Ok(json) => match std::fs::write(path, json) {
                Ok(()) => {
                    self.path = Some(path.to_path_buf());
                    self.status = format!("saved {}", path.display());
                }
                Err(e) => self.status = format!("save error: {e}"),
            },
            Err(e) => self.status = format!("serialize error: {e}"),
        }
    }

    fn file_open(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("Tracken", &["tracken", "json"]).pick_file() else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(s) => match Composition::from_json(&s) {
                Ok(comp) => {
                    self.load_comp(comp);
                    self.path = Some(path);
                    self.status = "opened".into();
                }
                Err(e) => self.status = format!("parse error: {e}"),
            },
            Err(e) => self.status = format!("read error: {e}"),
        }
    }

    fn file_new(&mut self) {
        let sf = self.default_soundfont.clone();
        self.load_comp(minimal_project(&sf));
        self.path = None;
    }

    fn load_comp(&mut self, comp: Composition) {
        if let Some(e) = &self.engine {
            e.stop();
        }
        self.comp = comp;
        self.history = History::default();
        self.selection.clear();
        self.arr_selection = None;
        self.arr_drag = None;
        self.sel_track = self.comp.tracks.keys().next().copied();
        self.sel_inst = self.comp.instruments.keys().next().copied();
        self.cursor = MusicalTime::ZERO;
        self.active_voice = 0;
        if let Some(cid) = self.comp.clips.keys().next().copied() {
            self.clip = cid;
            if let Some(c) = self.comp.clips.get(&cid) {
                self.rename_buf = c.name.clone();
                if let Some(p) = c.parts.keys().next().copied() {
                    self.active_part = p;
                }
            }
        }
        if let Some(clip) = self.comp.clips.get(&self.clip) {
            self.layout = layout_clip(clip, &self.metrics, self.h_spacing, &self.hidden_voices);
        }
        self.open_clips = self.comp.clips.keys().copied().collect();
        // Every clip gets a tab, but the first stays selected (AUTO_SELECT_NEW_TABS
        // would otherwise land on the last one).
        self.pending_tab = Some(self.clip);
        // The opened file may name a different SoundFont.
        self.rebuild_engine();
    }

    fn select_clip(&mut self, id: ClipId) {
        self.clip = id;
        if !self.open_clips.contains(&id) {
            self.open_clips.push(id);
        }
        self.pending_tab = Some(id);
        if let Some(c) = self.comp.clips.get(&id) {
            self.rename_buf = c.name.clone();
            if let Some(first) = c.parts.keys().next().copied() {
                self.active_part = first;
            }
        }
        self.active_voice = 0;
        self.cursor = MusicalTime::ZERO;
        self.selection.clear();
        // Refresh the layout, but only swap the engine performance in
        // Fragment scope (the fragment tracks the open clip). The composition
        // performance doesn't depend on the viewed clip, and swapping it
        // mid-playback cuts every sounding note (follow-mode switches tabs
        // while the arrangement plays).
        if let Some(clip) = self.comp.clips.get(&self.clip) {
            self.layout = layout_clip(clip, &self.metrics, self.h_spacing, &self.hidden_voices);
        }
        if self.play_scope == PlayScope::Fragment {
            if let Some(e) = &self.engine {
                e.set_performance(compile_clip(&self.comp, self.clip));
            }
        }
    }

    fn follow_playback_logic(&mut self) {
        if self.follow_playback && self.play_scope == PlayScope::Composition {
            if let Some(e) = &self.engine {
                if e.is_playing() {
                    let bpm = self.comp.tempo_map.points.first().map(|p| p.bpm).unwrap_or(120.0);
                    let t_q = e.playhead_seconds() * bpm / 60.0;
                    let t = MusicalTime::frac((t_q * 5040.0).round() as i64, 5040);
                    let active = self.comp.arrangement.placements_at(&self.comp.clips, t);

                    let has_current = active.iter().any(|&(pid, _)| self.comp.arrangement.placements[&pid].clip == self.clip);
                    if !has_current && !active.is_empty() {
                        let best = active.iter().min_by_key(|&&(pid, _)| {
                            let placement = &self.comp.arrangement.placements[&pid];
                            let min_track_idx = placement.bindings.iter()
                                .filter_map(|binding| self.comp.tracks.get_index_of(&binding.track))
                                .min()
                                .unwrap_or(usize::MAX);
                            (min_track_idx, placement.start)
                        });
                        if let Some(&(pid, _)) = best {
                            let clip_id = self.comp.arrangement.placements[&pid].clip;
                            self.select_clip(clip_id);
                        }
                    }
                }
            }
        }
    }

    /// Repair UI references after undo/redo or deletions: prune closed/deleted
    /// tabs and re-point the active clip/part when they no longer exist.
    fn validate_ui_state(&mut self) {
        self.open_clips.retain(|id| self.comp.clips.contains_key(id));
        if !self.comp.clips.contains_key(&self.clip) {
            let fallback =
                self.open_clips.first().copied().or_else(|| self.comp.clips.keys().next().copied());
            if let Some(id) = fallback {
                self.select_clip(id);
            }
        }
        if let Some(c) = self.comp.clips.get(&self.clip) {
            if !c.parts.contains_key(&self.active_part) {
                if let Some(p) = c.parts.keys().next().copied() {
                    self.active_part = p;
                    self.active_voice = 0;
                }
            }
        }
    }

    fn effective_duration(&self) -> MusicalDuration {
        let mult = match self.dots {
            1 => MusicalDuration::frac(3, 2),
            2 => MusicalDuration::frac(7, 4),
            _ => MusicalDuration::frac(1, 1),
        };
        let base_dot = MusicalDuration(self.duration.0 * mult.0);
        if let Some((n, m)) = self.tuplet {
            MusicalDuration::frac(*base_dot.0.numer() * m as i64, *base_dot.0.denom() * n as i64)
        } else {
            base_dot
        }
    }

    fn new_clip(&mut self) {
        let track = self.comp.tracks.keys().next().copied();
        let part: PartId = self.comp.ids.fresh();
        let voice: VoiceId = self.comp.ids.fresh();
        let mut voices = IndexMap::new();
        voices.insert(voice, Voice::new(0));
        let staff = Staff { clef: Clef::Treble, voices, ..Default::default() };
        let mut parts = IndexMap::new();
        parts.insert(part, Part { name: "Part 1".into(), kind: PartKind::Pitched, voice_count: 1, staff });
        let default_binding = track.map(|t| vec![DefaultBind { part, track: t }]).unwrap_or_default();
        let n = self.comp.clips.len() + 1;
        let clip = Clip {
            name: format!("Clip {n}"),
            meter_map: MeterMap::default(),
            length: MusicalDuration::quarters(4),
            parts,
            default_binding,
        };
        let id: ClipId = self.comp.ids.fresh();
        let at = self.comp.clips.len();
        self.history.execute(&mut self.comp, Box::new(AddClip { id, at, value: clip }));
        self.select_clip(id);
    }

    fn delete_clip(&mut self, id: ClipId) {
        if self.comp.clips.len() <= 1 {
            self.status = "can't delete the last clip".into();
            return;
        }
        let placements: Vec<PlacementId> = self
            .comp
            .arrangement
            .placements
            .iter()
            .filter(|(_, p)| p.clip == id)
            .map(|(pid, _)| *pid)
            .collect();
        self.history.begin("delete clip");
        for pid in placements {
            self.history.execute(&mut self.comp, Box::new(RemovePlacement { id: pid }));
        }
        self.history.execute(&mut self.comp, Box::new(RemoveClip { id }));
        self.history.commit();
        if self.clip == id {
            if let Some(first) = self.comp.clips.keys().next().copied() {
                self.select_clip(first);
            }
        }
        // Placements were removed, so the composition performance changed;
        // select_clip deliberately no longer refreshes it.
        self.recompute();
    }

    fn transport_row(&mut self, ui: &imgui::Ui) {
        // Fragment transport: audition the open clip in isolation.
        let playing = self.engine.as_ref().is_some_and(|e| e.is_playing());
        match transport_cluster(ui, "frag", "fragment", playing) {
            TransportAction::PlayPause if playing => self.pause(),
            TransportAction::PlayPause => self.play_fragment(),
            TransportAction::Stop => self.pause(),
            TransportAction::ToStart => self.rewind_to_start(),
            TransportAction::Back => self.transport_skip(-1.0),
            TransportAction::Forward => self.transport_skip(1.0),
            TransportAction::None => {}
        }
        if let Some(e) = &self.engine {
            let active = self.play_scope == PlayScope::Fragment && e.is_playing();
            ui.same_line();
            ui.text(format!(
                "{:.2}s {}",
                e.playhead_seconds(),
                if active { fa::ICON_PLAY } else { fa::ICON_STOP }
            ));
        }
        ui.same_line();
        if ui.button("Undo") {
            self.undo();
        }
        ui.same_line();
        if ui.button("Redo") {
            self.redo();
        }
    }

    fn toolbar(&mut self, ui: &imgui::Ui) {
        ui.text("Dur:");
        for (label, dur) in [
            ("whole", MusicalDuration::quarters(4)),
            ("half", MusicalDuration::quarters(2)),
            ("quarter", MusicalDuration::quarters(1)),
            ("eighth", MusicalDuration::frac(1, 2)),
            ("16th", MusicalDuration::frac(1, 4)),
            ("32nd", MusicalDuration::frac(1, 8)),
            ("64th", MusicalDuration::frac(1, 16)),
        ] {
            ui.same_line();
            let clicked = if let Some(&tex_id) = self.duration_textures.get(label) {
                selected_image_button(ui, format!("##dur_{label}"), tex_id, [20.0, 20.0], self.duration == dur)
            } else {
                selected_button(ui, label, self.duration == dur)
            };
            if clicked {
                self.set_duration(dur);
            }
        }

        ui.same_line();
        let dot_label = if self.dots == 2 { "··" } else { "·" };
        if selected_button(ui, dot_label, self.dots > 0) {
            self.set_dots((self.dots + 1) % 3);
        }

        ui.same_line();
        ui.text("Tuplet:");
        ui.same_line();
        let tup_preview = match self.tuplet {
            None => "None".to_string(),
            Some((n, m)) => format!("{n}:{m}"),
        };
        ui.set_next_item_width(ui.calc_text_size("Custom…")[0] + ui.frame_height() * 2.0);
        if let Some(_c) = ui.begin_combo("##tupsel", &tup_preview) {
            if ui.selectable_config("None").selected(self.tuplet.is_none()).build() {
                self.set_tuplet(None);
            }
            for (n, m) in [(3u32, 2u32), (5, 4), (7, 4)] {
                if ui.selectable_config(format!("{n}:{m}")).selected(self.tuplet == Some((n, m))).build() {
                    self.set_tuplet(Some((n, m)));
                }
            }
            if ui.selectable_config("Custom…").build() {
                self.pending_popup = Some("custom_tuplet".into());
            }
        }

        if self.pending_popup.as_deref() == Some("custom_tuplet") {
            self.pending_popup = None;
            ui.open_popup("custom_tuplet");
        }
        ui.popup("custom_tuplet", || {
            ui.text("Custom Tuplet:");
            ui.input_int("n", &mut self.tuplet_num_buf).build();
            self.tuplet_num_buf = self.tuplet_num_buf.clamp(2, 15);

            let n = self.tuplet_num_buf as u32;
            let mut m = 1;
            while m < n {
                m *= 2;
            }
            m /= 2;

            ui.text(format!("Ratio: {}:{}", n, m));

            if ui.button("OK") {
                self.set_tuplet(Some((n, m)));
                ui.close_current_popup();
            }
            ui.same_line();
            if ui.button("Cancel") {
                ui.close_current_popup();
            }
        });

        ui.same_line();
        ui.text("  Grid:");
        ui.same_line();
        let grid_options = [
            ("1/4", MusicalDuration::quarters(1)),
            ("1/8", MusicalDuration::frac(1, 2)),
            ("1/16", MusicalDuration::frac(1, 4)),
            ("1/32", MusicalDuration::frac(1, 8)),
            ("1/64", MusicalDuration::frac(1, 16)),
        ];
        // "No grid" hides the grid lines; a division shows them and sets the
        // snap step (self.grid keeps driving cursor/arranger snapping).
        let preview = if self.show_grid {
            grid_options.iter().find(|(_, g)| *g == self.grid).map_or("custom", |(l, _)| l)
        } else {
            "No grid"
        };
        ui.set_next_item_width(ui.calc_text_size("No grid")[0] + ui.frame_height() * 2.0);
        if let Some(_c) = ui.begin_combo("##gridsel", preview) {
            if ui.selectable_config("No grid").selected(!self.show_grid).build() {
                self.show_grid = false;
            }
            for (label, g) in grid_options {
                if ui.selectable_config(label).selected(self.show_grid && self.grid == g).build() {
                    self.grid = g;
                    self.show_grid = true;
                }
            }
        }

        ui.same_line();
        ui.text("Spacing:");
        ui.same_line();
        ui.set_next_item_width(100.0);
        if ui.slider("##hspace", 0.5, 3.0, &mut self.h_spacing) {
            self.recompute();
        }

        // Active voice selector (voices of the active part). Left-click selects;
        // right-click toggles hiding the voice from the notation.
        ui.text("Voice:");
        for idx in self.voice_indices() {
            ui.same_line();
            let col = self.voice_color(idx);
            let hidden = self.hidden_voices.contains(&(self.active_part, idx));
            if voice_button(ui, format!("V{idx}"), col, self.active_voice == idx, hidden) {
                self.active_voice = idx;
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(if hidden { "hidden — right-click to show" } else { "right-click to hide" });
            }
            let popup_id = format!("voicectx{idx}");
            if ui.is_item_clicked_with_button(imgui::MouseButton::Right) {
                ui.open_popup(&popup_id);
            }
            ui.popup(&popup_id, || {
                if ui.menu_item(if hidden { "Show voice" } else { "Hide voice" }) {
                    self.toggle_voice_hidden(idx);
                }
            });
        }
        if !self.active_part_is_percussion() {
            ui.same_line();
            ui.text(format!("  Oct {}", self.base_octave));
            ui.same_line();
            if ui.button("-") {
                self.base_octave = (self.base_octave - 1).max(0);
            }
            ui.same_line();
            if ui.button("+") {
                self.base_octave = (self.base_octave + 1).min(8);
            }
        }
        ui.same_line();
        if ui.button("Tie") {
            self.toggle_tie();
        }
        ui.same_line();
        ui.text("Art:");
        ui.same_line();
        self.articulation_selector(ui);
        ui.same_line();
        ui.checkbox("Rests", &mut self.show_rests);

        let key_str = format!("{} maj", key_name(self.key_at(self.active_part, self.cursor).fifths));
        let (num, den) = self.comp.clips.get(&self.clip)
            .map(|c| c.meter_map.meter_at(self.cursor.0))
            .unwrap_or((4, 4));

        ui.same_line();
        ui.text(" Key:");
        ui.same_line();
        if ui.button(format!("{key_str}##tbkey")) {
            ui.open_popup("tb_key_popup");
        }

        ui.same_line();
        ui.text(" Meter:");
        ui.same_line();
        if ui.button(format!("{num}/{den}##tbmeter")) {
            ui.open_popup("tb_meter_popup");
        }

        ui.popup("tb_key_popup", || {
            let is_percussion = self
                .comp
                .clips
                .get(&self.clip)
                .and_then(|c| c.parts.get(&self.active_part))
                .map_or(true, |p| p.staff.clef == Clef::Percussion);
            if is_percussion {
                ui.text("Key signature disabled on percussion staff");
                return;
            }
            let bar = self.cursor_bar();
            for (label, fifths) in key_choices() {
                if ui.menu_item(label) {
                    self.set_key_at(self.active_part, bar, KeySignature { fifths });
                    ui.close_current_popup();
                }
            }
        });

        ui.popup("tb_meter_popup", || {
            let bar = self.cursor_bar();
            for (n, d) in METER_PRESETS {
                if ui.menu_item(format!("{n}/{d}")) {
                    self.set_meter_at(self.clip, bar, n, d);
                    ui.close_current_popup();
                }
            }
            if ui.menu_item("Custom...") {
                self.pending_popup = Some("custom_meter_tb".into());
            }
        });
        self.custom_meter_popup(ui, "custom_meter_tb", self.clip, self.cursor_bar());

        ui.same_line();
        ui.text_disabled(format!("cursor {:.2}q", self.cursor.as_quarters_f64()));

        if self.active_part_is_percussion() {
            ui.separator();
            ui.text("Drums:");
            let labels = [
                "Kick", "Snare", "Stick", "CHH", "PHH", "OHH", "TomL", "TomM", "TomH", "Crash",
                "Ride", "Bell", "China", "Cow", "Clap", "Tamb",
            ];
            // Wrap buttons that would run past the window edge (the palette is
            // wider than a narrow portrait window).
            let visible_x2 = ui.window_pos()[0] + ui.window_content_region_max()[0];
            let style = ui.clone_style();
            for (i, &key) in tracken_core::drums::CURATED.iter().enumerate() {
                let label = labels.get(i).copied().unwrap_or("");
                let bw = ui.calc_text_size(label)[0] + 2.0 * style.frame_padding[0];
                if i == 0 || ui.item_rect_max()[0] + style.item_spacing[0] + bw < visible_x2 {
                    ui.same_line();
                }
                let clicked = selected_button(ui, format!("{label}##drum{key}"), self.active_drum == key);
                if let Some(drum_def) = tracken_core::drums::drum(key as i32) {
                    if ui.is_item_hovered() {
                        ui.tooltip_text(drum_def.name);
                    }
                }
                if clicked {
                    self.active_drum = key;
                    self.history.begin("input");
                    self.selection.clear();
                    let audition = self.add_drum_note(self.cursor, key);
                    if self.history.in_transaction() {
                        self.ensure_clip_length();
                        self.history.commit();
                    }
                    if let Some(a) = audition {
                        self.cursor = self.cursor + self.effective_duration();
                        self.recompute();
                        if let Some(e) = &mut self.engine {
                            e.send_live(a.channel, PerfMsg::Program { bank: a.bank, program: a.program });
                            e.send_live(a.channel, PerfMsg::NoteOn { key: a.key, velocity: 90 });
                            e.send_live(a.channel, PerfMsg::NoteOff { key: a.key });
                        }
                    }
                }
            }
        }
    }

    /// Instrument bound to the active part (via the clip's default binding).
    fn active_instrument(&self) -> Option<&Instrument> {
        let clip = self.comp.clips.get(&self.clip)?;
        let track = clip.default_binding.iter().find(|db| db.part == self.active_part)?.track;
        self.comp.instruments.get(&self.comp.tracks.get(&track)?.instrument)
    }

    /// Combo that applies an articulation override (or the default) to the
    /// selected notes, as one undo step.
    fn articulation_selector(&mut self, ui: &imgui::Ui) {
        let Some(inst) = self.active_instrument() else {
            ui.text_disabled("(no instrument)");
            return;
        };
        let arts: Vec<(ArticulationId, String)> =
            inst.articulations.iter().map(|(id, a)| (*id, a.name.clone())).collect();
        // show the first targeted note's articulation
        let cur = self.targets().first().and_then(|nid| self.locate_note(*nid)).map(|(_, _, _, n)| n.articulation);
        let label = match cur {
            None => "-".to_string(),
            Some(None) => "(default)".to_string(),
            Some(Some(aid)) => arts
                .iter()
                .find(|(id, _)| *id == aid)
                .map(|(_, n)| n.clone())
                .unwrap_or_else(|| "?".to_string()),
        };
        ui.set_next_item_width(100.0);
        if let Some(_cb) = ui.begin_combo("##artsel", &label) {
            if ui.selectable("(default)") {
                self.apply_articulation(None);
            }
            for (aid, name) in arts {
                if ui.selectable(format!("{name}##art{}", aid.0)) {
                    self.apply_articulation(Some(aid));
                }
            }
        }
    }

    fn apply_articulation(&mut self, art: Option<ArticulationId>) {
        let targets = self.targets();
        if targets.is_empty() {
            self.status = "no note selected".into();
            return;
        }
        self.history.begin("set articulation");
        for nid in targets {
            if let Some((part, vid, _, mut note)) = self.locate_note(nid) {
                note.articulation = art;
                self.history.execute(
                    &mut self.comp,
                    Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }),
                );
            }
        }
        self.history.commit();
        self.recompute();
    }

    /// Vertical headroom above the first staff (px): room for above-staff
    /// text (cents labels sit at -3 staff spaces) and tuplet numerals over
    /// high notes (baseline ~-1.25 plus glyph ascent) plus a margin. The
    /// gutter rows in editor.rs align to staves through this same value.
    pub(super) fn canvas_pad_y(&self) -> f32 {
        6.0 * self.space
    }

    fn canvas(&mut self, ui: &imgui::Ui) {
        self.playhead_content_x = None;
        let space = self.space;
        let cp = ui.cursor_screen_pos();
        let origin = [cp[0] + 12.0, cp[1] + self.canvas_pad_y()];
        let opts = RenderOpts {
            show_rests: self.show_rests,
            show_grid: self.show_grid,
            grid_div: self.grid,
            grid_color: [0.50, 0.50, 0.56, 0.18],
        };
        let palettes = self.part_palettes();
        draw_layout(ui, self.leland, space, &self.layout, origin, &palettes, &self.metrics, &opts);
        self.draw_overlays(ui, origin);
        self.draw_text_events(ui, origin);

        let height_spaces = self.layout.staves.last().map(|s| s.y_offset + 4.0).unwrap_or(8.0) + 6.0;
        let size = [self.layout.width * space + 24.0, height_spaces * space + self.canvas_pad_y()];
        ui.invisible_button("canvas", size);

        let shift = ui.io().key_shift;
        let mp = ui.io().mouse_pos;
        let rel = [mp[0] - origin[0], mp[1] - origin[1]];

        if ui.is_item_activated() {
            // A press on the selected event's leader handle (drag) or a
            // double-click on a vertex/segment (remove/add) takes top priority.
            if self.try_leader_press(ui, rel) {
                // consumed
            } else if let Some(hit_id) = self.text_event_at(ui, rel) {
                self.selected_text_event = Some(hit_id);
                self.selection.clear();
                self.press_note = None;
                let (odx, ody) = self.text_event_box_offset(hit_id).unwrap_or((0.0, 0.0));
                self.interaction =
                    Interaction::DragText { id: hit_id, start: rel, cur: rel, orig_dx: odx, orig_dy: ody };
            } else {
                self.press_note = self.note_at(rel);
                self.interaction = match self.press_note {
                    Some(nid) => {
                        // grabbing an unselected note selects it (so the drag/preview acts on it)
                        if !shift && !self.selection.contains(&nid) {
                            self.selection = vec![nid];
                            self.select_note_onset(nid);
                        }
                        Interaction::DragNotes { start: rel, cur: rel }
                    }
                    None => Interaction::Marquee { start: rel, cur: rel },
                };
            }
        }
        if ui.is_item_clicked_with_button(imgui::MouseButton::Right) {
            if let Some(nid) = self.note_at(rel) {
                if !self.selection.contains(&nid) {
                    self.selection = vec![nid];
                    self.select_note_onset(nid);
                }
                ui.open_popup("notectx");
            } else {
                self.right_click_pos = Some(rel);
                ui.open_popup("canvasctx");
            }
        }
        if ui.is_item_active() {
            match &mut self.interaction {
                Interaction::Marquee { cur, .. }
                | Interaction::DragNotes { cur, .. }
                | Interaction::DragText { cur, .. }
                | Interaction::DragLeaderPoint { cur, .. } => *cur = rel,
                Interaction::Idle => {}
            }
        }
        if ui.is_item_deactivated() {
            match self.interaction {
                Interaction::Marquee { start, cur } => {
                    if drag_moved(start, cur) {
                        self.marquee_select(start, cur, shift);
                    } else {
                        // empty-space click: clear selection and drop the cursor
                        if !shift {
                            self.selection.clear();
                        }
                        self.set_cursor_from_x(rel[0]);
                        self.seek_fragment_to_cursor();
                        self.selected_text_event = None;
                    }
                }
                Interaction::DragText { id, start, cur, orig_dx, orig_dy } => {
                    if drag_moved(start, cur) {
                        // The box is a purely visual label offset; retiming is done
                        // by dragging the leader endpoint (or the inspector Time).
                        let ndx = orig_dx + (cur[0] - start[0]) / self.space;
                        let ndy = orig_dy + (cur[1] - start[1]) / self.space;
                        self.commit_text_event_offset(id, ndx, ndy);
                    }
                    // no move = a plain click; selection was set on press
                }
                Interaction::DragLeaderPoint { id, index, start, cur, orig } => {
                    if drag_moved(start, cur) {
                        let ndx = orig[0] + (cur[0] - start[0]) / self.space;
                        let ndy = orig[1] + (cur[1] - start[1]) / self.space;
                        let mut pts = self.leader_points_of(id);
                        // Dragging the endpoint (last vertex) of a retimeable
                        // annotation retimes it (onset snaps to the grid under the
                        // dropped tip). Intermediate joints — and any leader on a
                        // non-retimeable cents box — just move the vertex.
                        let is_endpoint = index + 1 == pts.len();
                        if is_endpoint && self.text_event_onset(id).is_some() {
                            self.retime_by_endpoint(id, index, ndx, ndy);
                        } else if index < pts.len() {
                            pts[index] = [ndx, ndy];
                            self.commit_leader_points(id, pts);
                        }
                    }
                }
                Interaction::DragNotes { start, cur } => {
                    if drag_moved(start, cur) {
                        if let Some(nid) = self.press_note {
                            if !self.selection.contains(&nid) {
                                self.selection = vec![nid];
                            }
                        }
                        // each half staff-space of vertical drag = one diatonic step
                        let steps = (-(cur[1] - start[1]) / (0.5 * self.space)).round() as i32;
                        let dq = self.layout.spacing.quarters_at_x(cur[0] / self.space)
                            - self.layout.spacing.quarters_at_x(start[0] / self.space);
                        self.apply_drag(steps, dq);
                    } else if let Some(nid) = self.press_note {
                        // a click (no drag): shift toggles, plain selects (already done on press)
                        if shift {
                            match self.selection.iter().position(|n| *n == nid) {
                                Some(i) => {
                                    self.selection.remove(i);
                                }
                                None => self.selection.push(nid),
                            }
                        }
                    }
                }
                Interaction::Idle => {}
            }
            self.interaction = Interaction::Idle;
            self.press_note = None;
        }

        // drag previews
        if ui.is_item_active() {
            let dl = ui.get_window_draw_list();
            match self.interaction {
                Interaction::Marquee { start, cur } => {
                    let a = [origin[0] + start[0].min(cur[0]), origin[1] + start[1].min(cur[1])];
                    let b = [origin[0] + start[0].max(cur[0]), origin[1] + start[1].max(cur[1])];
                    dl.add_rect(a, b, [0.40, 0.60, 1.0, 0.15]).filled(true).build();
                    dl.add_rect(a, b, [0.50, 0.70, 1.0, 0.80]).build();
                }
                Interaction::DragNotes { start, cur } => {
                    let (dx, dy) = (cur[0] - start[0], cur[1] - start[1]);
                    for ps in &self.layout.staves {
                        let oy = origin[1] + ps.y_offset * space;
                        for h in ps.staff.hit_rects.iter().filter(|h| self.selection.contains(&h.note)) {
                            let a = [origin[0] + h.x * space + dx, oy + h.y * space + dy];
                            let b = [origin[0] + (h.x + h.w) * space + dx, oy + (h.y + h.h) * space + dy];
                            dl.add_rect(a, b, [0.95, 0.95, 0.35, 0.8]).build();
                        }
                    }
                }
                // The dragged box / leader vertex are previewed by
                // draw_text_events reading the live drag offsets.
                Interaction::DragText { .. } | Interaction::DragLeaderPoint { .. } => {}
                Interaction::Idle => {}
            }
        }

        ui.popup("notectx", || {
            ui.menu("Dynamic", || {
                for (label, d) in [
                    ("pppp", Dynamic::Pppp),
                    ("ppp", Dynamic::Ppp),
                    ("pp", Dynamic::Pp),
                    ("p", Dynamic::P),
                    ("mp", Dynamic::Mp),
                    ("mf", Dynamic::Mf),
                    ("f", Dynamic::F),
                    ("ff", Dynamic::Ff),
                    ("fff", Dynamic::Fff),
                    ("ffff", Dynamic::Ffff),
                ] {
                    if ui.menu_item(label) {
                        self.set_dynamic(Some(d));
                    }
                }
                ui.separator();
                if ui.menu_item("Clear") {
                    self.set_dynamic(None);
                }
            });
            ui.separator();
            let is_percussion = self.targets().first().map_or(false, |&nid| {
                self.locate_note(nid).map_or(false, |(part, _, _, _)| {
                    self.part_is_percussion(part)
                })
            });

            for (label, marking) in [
                ("Staccato", Marking::Staccato),
                ("Accent", Marking::Accent),
                ("Tenuto", Marking::Tenuto),
                ("Marcato", Marking::Marcato),
                ("Fermata", Marking::Fermata),
                ("Trill", Marking::Trill),
            ] {
                if label == "Trill" && is_percussion {
                    continue;
                }
                let selected = self.targets_all_have_marking(marking);
                if ui.menu_item_config(label).selected(selected).build() {
                    self.toggle_marking(marking);
                }
            }
            if !is_percussion {
                ui.separator();
                let gliss_selected = self.targets_all_have_gliss();
                if ui.menu_item_config("Gliss to next").selected(gliss_selected).build() {
                    self.toggle_gliss();
                }
                ui.separator();
                if ui.menu_item("Respell (enharmonic)") {
                    self.respell_selected();
                }
                ui.separator();
                if ui.menu_item("Pitch offset...") {
                    let cents = self.targets().first().and_then(|&nid| {
                        self.locate_note(nid).and_then(|(_, _, _, note)| {
                            note.pitches.first().and_then(|p| p.cents)
                        })
                    }).unwrap_or(0);
                    self.cents_buf = cents as i32;
                    self.pending_popup = Some("cents_note".into());
                }
            }
        });
        ui.popup("canvasctx", || {
            if ui.menu_item("Add text event") {
                if let Some(pos) = self.right_click_pos {
                    self.add_text_event_at(pos);
                }
            }
            if ui.menu_item("Add program change") {
                if let Some(pos) = self.right_click_pos {
                    self.add_program_change_at(pos);
                }
            }
            if ui.menu_item("Add CC / effect") {
                if let Some(pos) = self.right_click_pos {
                    self.add_cc_at(pos);
                }
            }
        });
        self.cents_popup(ui, "cents_note");
    }

    fn draw_overlays(&mut self, ui: &imgui::Ui, origin: [f32; 2]) {
        let dl = ui.get_window_draw_list();
        let space = self.space;
        let cx = origin[0] + self.layout.spacing.x(self.cursor) * space;
        let top = origin[1];
        let bot = origin[1] + self.layout.staves.last().map(|s| s.y_offset + 4.0).unwrap_or(4.0) * space;
        dl.add_line([cx, top], [cx, bot], [0.9, 0.8, 0.3, 0.8]).thickness(1.0).build();

        let highlight: Vec<NoteId> = if self.selection.is_empty() {
            self.selected_note().into_iter().collect()
        } else {
            self.selection.clone()
        };
        for ps in &self.layout.staves {
            let oy = origin[1] + ps.y_offset * space;
            for h in ps.staff.hit_rects.iter().filter(|h| highlight.contains(&h.note)) {
                let a = [origin[0] + h.x * space - 1.0, oy + h.y * space - 1.0];
                let b = [origin[0] + (h.x + h.w) * space + 1.0, oy + (h.y + h.h) * space + 1.0];
                dl.add_rect(a, b, [1.0, 0.9, 0.2, 0.9]).thickness(1.5).build();
            }
        }

        // Fragment playhead while auditioning the open clip; drawn dimmer when
        // paused so the resume point stays visible.
        if self.play_scope == PlayScope::Fragment {
            if let Some(e) = &self.engine {
                let bpm = self.comp.tempo_map.points.first().map(|p| p.bpm).unwrap_or(120.0);
                let q = e.playhead_seconds() * bpm / 60.0;
                let playhead_time = MusicalTime::frac((q * 5040.0).round() as i64, 5040);
                let x = origin[0] + self.layout.spacing.x(playhead_time) * space;
                let alpha = if e.is_playing() { 0.9 } else { 0.45 };
                dl.add_line([x, top], [x, bot], [0.3, 0.9, 0.45, alpha]).thickness(1.5).build();
                self.playhead_content_x = Some(self.layout.spacing.x(playhead_time) * space + 12.0);
            }
        }

        if self.play_scope == PlayScope::Composition {
            if let Some(e) = &self.engine {
                let bpm = self.comp.tempo_map.points.first().map(|p| p.bpm).unwrap_or(120.0);
                let q = e.playhead_seconds() * bpm / 60.0;
                let t = MusicalTime::frac((q * 5040.0).round() as i64, 5040);
                let active = self.comp.arrangement.placements_at(&self.comp.clips, t);
                if let Some(&(_, local_time)) = active.iter().find(|&&(pid, _)| self.comp.arrangement.placements[&pid].clip == self.clip) {
                    let x = origin[0] + self.layout.spacing.x(local_time) * space;
                    let alpha = if e.is_playing() { 0.9 } else { 0.45 };
                    dl.add_line([x, top], [x, bot], [0.3, 0.9, 0.45, alpha]).thickness(1.5).build();
                    self.playhead_content_x = Some(self.layout.spacing.x(local_time) * space + 12.0);
                }
            }
        }
    }

    /// The note whose hit-rect contains `rel` (screen-relative px), if any.
    fn note_at(&self, rel: [f32; 2]) -> Option<NoteId> {
        let space = self.space;
        for ps in &self.layout.staves {
            let oy = ps.y_offset * space;
            for h in &ps.staff.hit_rects {
                let x0 = h.x * space;
                let y0 = oy + h.y * space;
                if rel[0] >= x0 && rel[0] <= x0 + h.w * space && rel[1] >= y0 && rel[1] <= y0 + h.h * space {
                    return Some(h.note);
                }
            }
        }
        None
    }

    /// Select all notes whose hit-rects intersect the drag rectangle `a..b`.
    fn marquee_select(&mut self, a: [f32; 2], b: [f32; 2], add: bool) {
        let space = self.space;
        let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
        let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
        let mut hits = Vec::new();
        for ps in &self.layout.staves {
            let oy = ps.y_offset * space;
            for h in &ps.staff.hit_rects {
                let hx = h.x * space;
                let hy = oy + h.y * space;
                if hx < x1 && hx + h.w * space > x0 && hy < y1 && hy + h.h * space > y0 {
                    hits.push(h.note);
                }
            }
        }
        if !add {
            self.selection.clear();
        }
        for n in hits {
            if !self.selection.contains(&n) {
                self.selection.push(n);
            }
        }
    }

    fn set_cursor_from_x(&mut self, x_px: f32) {
        let q = self.layout.spacing.quarters_at_x(x_px / self.space).max(0.0);
        let step = self.effective_grid().as_quarters_f64();
        let snapped = (q / step).round() * step;
        self.cursor = MusicalTime::frac((snapped * 5040.0).round() as i64, 5040);
    }

    /// Move the cursor onto a clicked note (set onset/part/voice to it).
    fn select_note_onset(&mut self, note: NoteId) {
        if let Some(clip) = self.comp.clips.get(&self.clip) {
            for (pid, part) in &clip.parts {
                for v in part.staff.voices.values() {
                    if let Some(Element::Note(n)) = v.elements.iter().find(|e| matches!(e, Element::Note(n) if n.id == note)) {
                        self.active_part = *pid;
                        self.active_voice = v.index;
                        self.cursor = n.onset;
                        return;
                    }
                }
            }
        }
    }

    fn handle_keys(&mut self, ui: &imgui::Ui) {
        // A focused text field owns the keyboard: don't treat keys as piano /
        // edit verbs, and settle any chord in progress so nothing hangs.
        if ui.io().want_text_input {
            self.finish_chord();
            return;
        }

        let (ctrl, shift, alt) = {
            let io = ui.io();
            (io.key_ctrl, io.key_shift, io.key_alt)
        };

        if ctrl {
            if ui.is_key_pressed_no_repeat(Key::Z) {
                if shift {
                    self.redo();
                } else {
                    self.undo();
                }
            }
            if ui.is_key_pressed_no_repeat(Key::Y) {
                self.redo();
            }
            if ui.is_key_pressed_no_repeat(Key::C) {
                self.copy();
            }
            if ui.is_key_pressed_no_repeat(Key::X) {
                self.cut();
            }
            if ui.is_key_pressed_no_repeat(Key::V) {
                self.paste();
            }
            if ui.is_key_pressed_no_repeat(Key::A) {
                self.select_all();
            }
            if ui.is_key_pressed_no_repeat(Key::S) {
                self.file_save();
            }
            return; // command context: don't treat as piano/duration
        }

        for (k, dur) in [
            (Key::Alpha1, MusicalDuration::quarters(4)),
            (Key::Alpha2, MusicalDuration::quarters(2)),
            (Key::Alpha3, MusicalDuration::quarters(1)),
            (Key::Alpha4, MusicalDuration::frac(1, 2)),
            (Key::Alpha5, MusicalDuration::frac(1, 4)),
        ] {
            if ui.is_key_pressed_no_repeat(k) {
                self.set_duration(dur);
            }
        }

        if ui.is_key_pressed_no_repeat(Key::Period) {
            self.set_dots((self.dots + 1) % 3);
        }

        if ui.is_key_pressed_no_repeat(Key::Comma) {
            let next_tuplet = match self.tuplet {
                None => Some((3, 2)),
                Some((3, 2)) => Some((5, 4)),
                Some((5, 4)) => Some((7, 4)),
                _ => None,
            };
            self.set_tuplet(next_tuplet);
        }

        if ui.is_key_pressed_no_repeat(Key::UpArrow) {
            self.transpose_selected(if shift { 12 } else { 1 });
        }
        if ui.is_key_pressed_no_repeat(Key::DownArrow) {
            self.transpose_selected(if shift { -12 } else { -1 });
        }
        if ui.is_key_pressed_no_repeat(Key::Apostrophe) {
            self.respell_selected();
        }
        if ui.is_key_pressed_no_repeat(Key::LeftArrow) {
            self.navigate(false);
        }
        if ui.is_key_pressed_no_repeat(Key::RightArrow) {
            self.navigate(true);
        }
        if ui.is_key_pressed_no_repeat(Key::Backspace) || ui.is_key_pressed_no_repeat(Key::Delete) {
            // Delete acts on the arranger selection when the arranger has
            // focus, else on the notation selection.
            if self.arr_focused {
                self.arr_delete_selected();
            } else {
                self.delete_selected();
            }
        }
        if ui.is_key_pressed_no_repeat(Key::T) {
            self.toggle_tie();
        }

        if self.active_part_is_percussion() {
            for (key, drum_key) in DRUM_KEYS {
                if ui.is_key_pressed_no_repeat(key) {
                    if self.held.is_empty() {
                        self.history.begin("input");
                        self.chord_onset = Some(self.cursor);
                        self.chord_single_note = None;
                        self.chord_any = false;
                        self.selection.clear();
                    }
                    let onset = self.chord_onset.unwrap_or(self.cursor);
                    if let Some(a) = self.add_drum_note(onset, drum_key) {
                        self.chord_any = true;
                        if let Some(e) = &mut self.engine {
                            e.send_live(a.channel, PerfMsg::Program { bank: a.bank, program: a.program });
                            e.send_live(a.channel, PerfMsg::NoteOn { key: a.key, velocity: 90 });
                        }
                        self.held.insert(drum_key as i32, (a.channel, a.key));
                    }
                }
                if ui.is_key_released(key) {
                    if let Some((ch, k)) = self.held.remove(&(drum_key as i32)) {
                        if let Some(e) = &mut self.engine {
                            e.send_live(ch, PerfMsg::NoteOff { key: k });
                        }
                    }
                }
            }
        } else {
            let oct = if shift {
                12
            } else if alt {
                -12
            } else {
                0
            };
            for (key, semi) in HOME_ROW {
                if ui.is_key_pressed_no_repeat(key) {
                    if self.held.is_empty() {
                        self.history.begin("input");
                        self.chord_onset = Some(self.cursor);
                        self.chord_single_note = None;
                        self.chord_any = false;
                        self.selection.clear();
                    }
                    let onset = self.chord_onset.unwrap_or(self.cursor);
                    let pitch = self.pitch_for(semi + oct);
                    if let Some(a) = self.add_chord_note(onset, pitch) {
                        self.chord_any = true;
                        if let Some(e) = &mut self.engine {
                            e.send_live(a.channel, PerfMsg::Program { bank: a.bank, program: a.program });
                            e.send_live(a.channel, PerfMsg::NoteOn { key: a.key, velocity: 90 });
                        }
                        self.held.insert(semi, (a.channel, a.key));
                    }
                }
                if ui.is_key_released(key) {
                    if let Some((ch, k)) = self.held.remove(&semi) {
                        if let Some(e) = &mut self.engine {
                            e.send_live(ch, PerfMsg::NoteOff { key: k });
                        }
                    }
                }
            }
        }

        // chord group ended (all keys released)
        if self.held.is_empty() && self.chord_onset.is_some() {
            self.finish_chord();
        }
    }

    /// Release any sounding chord keys and close the entry transaction — the
    /// normal end of a chord group, and forced when a text field takes focus.
    fn finish_chord(&mut self) {
        for (_, (ch, k)) in self.held.drain() {
            if let Some(e) = &mut self.engine {
                e.send_live(ch, PerfMsg::NoteOff { key: k });
            }
        }
        let Some(onset) = self.chord_onset.take() else { return };
        if self.history.in_transaction() {
            self.ensure_clip_length();
            self.history.commit();
        }
        if self.chord_any {
            self.cursor = onset + self.effective_duration();
        }
        self.chord_single_note = None;
        self.chord_any = false;
        self.recompute();
    }

    /// Where the active clip's content ends (max note/rest end over all parts).
    fn clip_content_end(&self) -> MusicalTime {
        self.comp
            .clips
            .get(&self.clip)
            .map(|clip| {
                clip.parts
                    .values()
                    .flat_map(|p| p.staff.voices.values())
                    .flat_map(|v| v.elements.iter())
                    .map(|e| e.onset() + e.duration())
                    .max()
                    .unwrap_or(MusicalTime::ZERO)
            })
            .unwrap_or(MusicalTime::ZERO)
    }

    /// Grow the active clip to the next barline when content passes its end.
    /// Runs inside the caller's transaction so undo restores the old length.
    fn ensure_clip_length(&mut self) {
        let end = self.clip_content_end();
        let Some(clip) = self.comp.clips.get(&self.clip) else { return };
        if end.0 > clip.length.0 {
            let length = MusicalDuration(clip.meter_map.bar_ceil(end).0);
            self.history.execute(&mut self.comp, Box::new(SetClipLength { id: self.clip, length }));
        }
    }

    /// Drop the active clip's final bar (trailing space only — refuses to cut
    /// into content or below one bar).
    fn shrink_clip_by_bar(&mut self) {
        let Some(clip) = self.comp.clips.get(&self.clip) else { return };
        let starts = measure_starts(&clip.meter_map, clip.length);
        let Some(&last) = starts.last() else { return };
        if last.0 <= MusicalTime::ZERO.0 {
            self.status = "clip keeps at least one bar".into();
            return;
        }
        if last.0 < self.clip_content_end().0 {
            self.status = "content extends into the last bar".into();
            return;
        }
        let length = MusicalDuration(last.0);
        self.history.execute(&mut self.comp, Box::new(SetClipLength { id: self.clip, length }));
        self.recompute();
    }

    pub(super) fn key_at(&self, part_id: PartId, onset: MusicalTime) -> KeySignature {
        let Some(clip) = self.comp.clips.get(&self.clip) else { return KeySignature::default() };
        let Some(part) = clip.parts.get(&part_id) else { return KeySignature::default() };
        if part.staff.clef == Clef::Percussion {
            return KeySignature::default();
        }
        let mut key = part.staff.default_key;
        let mut snapped_events = Vec::new();
        for ev in &part.staff.events {
            if let StaffEventKind::KeyChange(k) = &ev.kind {
                let b = clip.meter_map.bar_ceil(ev.onset);
                snapped_events.push((b, *k));
            }
        }
        snapped_events.sort_by_key(|(t, _)| t.0);
        for (t, k) in snapped_events {
            if t.0 <= onset.0 {
                key = k;
            } else {
                break;
            }
        }
        key
    }

    /// Start of the measure containing the edit cursor.
    pub(super) fn cursor_bar(&self) -> MusicalTime {
        let Some(clip) = self.comp.clips.get(&self.clip) else { return MusicalTime::ZERO };
        measure_starts(&clip.meter_map, clip.length)
            .into_iter()
            .take_while(|s| s.0 <= self.cursor.0)
            .last()
            .unwrap_or(MusicalTime::ZERO)
    }

    /// Set `clip`'s meter to `num`/`den` from `bar` on (updating the point at
    /// `bar` if one exists), as one undo step.
    pub(super) fn set_meter_at(&mut self, clip: ClipId, bar: MusicalTime, num: u8, den: u8) {
        let Some(c) = self.comp.clips.get(&clip) else { return };
        let mut map = c.meter_map.clone();
        if let Some(pt) = map.points.iter_mut().find(|p| p.pos == bar) {
            pt.numerator = num;
            pt.denominator = den;
        } else {
            map.points.push(MeterPoint { pos: bar, numerator: num, denominator: den });
            map.points.sort_by_key(|p| p.pos.0);
        }
        self.history.execute(&mut self.comp, Box::new(SetMeterMap { clip, value: map }));
        self.recompute();
    }

    /// Set the clef in effect from `bar` on: bar 0 edits the staff's base clef,
    /// otherwise a clef-change event is inserted (replacing any already there).
    pub(super) fn set_clef_at(&mut self, part: PartId, bar: MusicalTime, clef: Clef) {
        if bar == MusicalTime::ZERO {
            self.history
                .execute(&mut self.comp, Box::new(SetClef { clip: self.clip, part, value: clef }));
        } else {
            self.insert_staff_event(part, bar, StaffEventKind::ClefChange(clef));
        }
        self.recompute();
    }

    /// Set the key in effect from `bar` on: bar 0 edits the staff's base key,
    /// otherwise a key-change event is inserted (replacing any already there).
    pub(super) fn set_key_at(&mut self, part: PartId, bar: MusicalTime, key: KeySignature) {
        if bar == MusicalTime::ZERO {
            self.history
                .execute(&mut self.comp, Box::new(SetKey { clip: self.clip, part, value: key }));
        } else {
            self.insert_staff_event(part, bar, StaffEventKind::KeyChange(key));
        }
        self.recompute();
    }

    /// Insert `kind` at `bar` in onset order, removing any same-kind event
    /// already at that bar, as one undo step.
    fn insert_staff_event(&mut self, part: PartId, bar: MusicalTime, kind: StaffEventKind) {
        self.history.begin("staff event");
        let clip = self.clip;
        let existing = self.comp.clips[&clip].parts[&part].staff.events.iter().position(|x| {
            x.onset == bar && std::mem::discriminant(&x.kind) == std::mem::discriminant(&kind)
        });
        if let Some(at) = existing {
            self.history.execute(&mut self.comp, Box::new(RemoveStaffEvent { clip, part, at }));
        }
        // Insertion index keeps `events` sorted by onset (after any same-kind
        // event at earlier bars and anything else already at this bar).
        let at = self.comp.clips[&clip].parts[&part].staff.events.iter()
            .take_while(|x| x.onset <= bar)
            .count();
        let value = StaffEvent { onset: bar, kind };
        self.history.execute(&mut self.comp, Box::new(AddStaffEvent { clip, part, at, value }));
        self.history.commit();
    }

    /// The shared "Custom…" meter popup; opened via `pending_popup` so the
    /// `open_popup` happens in this window scope (see the field comment).
    pub(super) fn custom_meter_popup(&mut self, ui: &imgui::Ui, popup_id: &str, clip: ClipId, bar: MusicalTime) {
        if self.pending_popup.as_deref() == Some(popup_id) {
            self.pending_popup = None;
            ui.open_popup(popup_id);
        }
        ui.popup(popup_id, || {
            ui.text("Custom meter:");
            ui.input_int("Numerator", &mut self.custom_meter_num).build();
            ui.input_int("Denominator", &mut self.custom_meter_den).build();
            if ui.button("Set") {
                let num = self.custom_meter_num.clamp(1, 32) as u8;
                let den = self.custom_meter_den.clamp(1, 32) as u8;
                self.set_meter_at(clip, bar, num, den);
                ui.close_current_popup();
            }
        });
    }

    /// The technique-text input popup; opened via `pending_popup` so the
    /// `open_popup` happens in this window scope (see the field comment).
    /// Commits on Enter (deactivate-after-edit) or the Set button; empty
    /// (after trim) cancels.
    pub(super) fn tech_text_popup(&mut self, ui: &imgui::Ui, popup_id: &str, part: PartId, bar: MusicalTime) {
        if self.pending_popup.as_deref() == Some(popup_id) {
            self.pending_popup = None;
            ui.open_popup(popup_id);
        }
        ui.popup(popup_id, || {
            ui.text("Technique text:");
            ui.set_next_item_width(160.0);
            let _ = ui.input_text("##techtext", &mut self.technique_buf).build();
            let mut commit = ui.is_item_deactivated_after_edit();
            ui.same_line();
            if ui.button("Set") {
                commit = true;
            }
            if commit {
                let text = self.technique_buf.trim().to_string();
                if !text.is_empty() {
                    self.insert_staff_event(part, bar, StaffEventKind::TechniqueText(text));
                    self.recompute();
                }
                ui.close_current_popup();
            }
        });
    }

    /// The cents input popup; opened via `pending_popup` so the
    /// `open_popup` happens in this window scope (see the field comment).
    pub(super) fn cents_popup(&mut self, ui: &imgui::Ui, popup_id: &str) {
        if self.pending_popup.as_deref() == Some(popup_id) {
            self.pending_popup = None;
            ui.open_popup(popup_id);
        }
        ui.popup(popup_id, || {
            ui.text("Pitch offset (cents):");
            ui.set_next_item_width(120.0);
            // Enter or Set commits. ENTER_RETURNS_TRUE only gates the text
            // field — the +/- step buttons still report value-changed — so
            // require the actual Enter keypress too.
            let changed =
                ui.input_int("##cents", &mut self.cents_buf).enter_returns_true(true).build();
            let mut commit = changed
                && (ui.is_key_pressed(Key::Enter) || ui.is_key_pressed(Key::KeypadEnter));
            ui.same_line();
            if ui.button("Set") {
                commit = true;
            }
            ui.same_line();
            let clear = ui.button("Clear");
            if commit || clear {
                let cents_val = self.cents_buf.clamp(-2400, 2400);
                let opt_cents =
                    if clear || cents_val == 0 { None } else { Some(cents_val as i16) };
                self.apply_cents(opt_cents);
                ui.close_current_popup();
            }
        });
    }

    /// Apply `cents` to every pitch of `note`, and materialize or drop its
    /// `cents_label` so the invariant "non-zero cents ⇔ a label box" holds. The
    /// label's id is minted from `comp.ids`; it lives in the returned note (and
    /// thus in the `SetNote` value), so undo/redo carry it correctly.
    fn note_with_cents(&mut self, mut note: Note, cents: Option<i16>) -> Note {
        for p in &mut note.pitches {
            p.cents = cents;
        }
        match cents {
            Some(c) if c != 0 => {
                if note.cents_label.is_none() {
                    let id = self.comp.ids.fresh();
                    note.cents_label = Some(TextEvent::default_cents_label(id));
                }
            }
            _ => note.cents_label = None,
        }
        note
    }

    /// Set (or clear, with `None`) the cents offset on every pitch of the
    /// selected/targeted notes, as one undo step.
    fn apply_cents(&mut self, cents: Option<i16>) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        self.history.begin("pitch offset");
        for nid in targets {
            if let Some((part, vid, _, note)) = self.locate_note(nid) {
                let note = self.note_with_cents(note, cents);
                self.history.execute(
                    &mut self.comp,
                    Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }),
                );
            }
        }
        self.history.commit();
        self.recompute();
    }

    /// Set/clear cents on a single note (used by the annotation inspector), as
    /// one undo step. Clearing drops the box.
    fn set_cents_on_note(&mut self, note_id: NoteId, cents: Option<i16>) {
        let Some((part, vid, _, note)) = self.locate_note(note_id) else { return };
        let note = self.note_with_cents(note, cents);
        self.history.begin("pitch offset");
        self.history.execute(
            &mut self.comp,
            Box::new(SetNote { clip: self.clip, part, voice: vid, note: note_id, value: note }),
        );
        self.history.commit();
        self.recompute();
    }

    fn pitch_for(&self, semitone: i32) -> Pitch {
        let key = self.key_at(self.active_part, self.cursor);
        spell_midi((self.base_octave as i32 + 1) * 12 + semitone, key)
    }

    fn voice_indices(&self) -> Vec<u8> {
        self.comp
            .clips
            .get(&self.clip)
            .and_then(|c| c.parts.get(&self.active_part))
            .map(|p| {
                let mut v: Vec<u8> = p.staff.voices.values().map(|v| v.index).collect();
                v.sort_unstable();
                v
            })
            .unwrap_or_default()
    }

    /// Toggle hiding voice `idx` of the active part from the notation. When
    /// hiding the active voice, move entry to the lowest still-visible voice so
    /// new notes don't land in an invisible voice.
    fn toggle_voice_hidden(&mut self, idx: u8) {
        let key = (self.active_part, idx);
        if !self.hidden_voices.remove(&key) {
            self.hidden_voices.insert(key);
            if self.active_voice == idx {
                if let Some(v) = self
                    .voice_indices()
                    .into_iter()
                    .find(|v| !self.hidden_voices.contains(&(self.active_part, *v)))
                {
                    self.active_voice = v;
                }
            }
        }
        self.recompute();
    }

    fn voice_id_for_index(&self, idx: u8) -> Option<VoiceId> {
        let clip = self.comp.clips.get(&self.clip)?;
        let part = clip.parts.get(&self.active_part)?;
        part.staff.voices.iter().find(|(_, v)| v.index == idx).map(|(id, _)| *id)
    }

    /// RGBA for `voice` in the active part: its VPG member color, an explicit
    /// non-VPG track color, or the default palette cycled. Mirrors the logic in
    /// `part_palettes` so the toolbar buttons match the notation.
    fn voice_color(&self, voice: u8) -> [f32; 4] {
        let track = self.bound_track(self.active_part).and_then(|t| self.comp.tracks.get(&t));
        match track {
            Some(Track { backing: TrackBacking::Vpg(v), .. }) if !v.members.is_empty() => {
                let m = &v.members[voice as usize % v.members.len()];
                [m.color.r, m.color.g, m.color.b, m.color.a]
            }
            Some(Track { color: Some(c), .. }) => [c.r, c.g, c.b, c.a],
            _ => {
                let p = VoicePalette::default_palette();
                p.0[voice as usize % p.0.len()]
            }
        }
    }

    fn selected_note(&self) -> Option<NoteId> {
        let clip = self.comp.clips.get(&self.clip)?;
        let part = clip.parts.get(&self.active_part)?;
        let vid = self.voice_id_for_index(self.active_voice)?;
        let v = part.staff.voices.get(&vid)?;
        v.elements.iter().find_map(|e| match e {
            Element::Note(n) if n.onset == self.cursor => Some(n.id),
            _ => None,
        })
    }

    fn bound_track(&self, part: PartId) -> Option<TrackId> {
        let clip = self.comp.clips.get(&self.clip)?;
        clip.default_binding.iter().find(|b| b.part == part).map(|b| b.track)
    }

    fn add_chord_note(&mut self, onset: MusicalTime, pitch: Pitch) -> Option<AuditionNote> {
        let part = self.active_part;
        let track_id = self.bound_track(part)?;
        let (is_vpg, members) = match self.comp.tracks.get(&track_id).map(|t| &t.backing) {
            Some(TrackBacking::Vpg(v)) => (true, v.members.len() as u8),
            _ => (false, 0),
        };

        // Choose the target voice.
        let vidx = if is_vpg {
            let staff = &self.comp.clips.get(&self.clip)?.parts.get(&part)?.staff;
            match assign(staff, members, onset, self.effective_duration()) {
                VoiceAssignment::Assign(vi) => vi,
                VoiceAssignment::Rejected(_) => {
                    self.status = format!("VPG full at {:.2}q", onset.as_quarters_f64());
                    return None;
                }
            }
        } else {
            self.active_voice
        };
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
        let audition = self.audition_for(track_id, vidx, pitch);

        if is_vpg {
            let note = Note::single(self.comp.ids.fresh(), onset, self.effective_duration(), pitch);
            let at = self.sorted_at(part, vid, onset);
            self.history.execute(&mut self.comp, Box::new(InsertNote { clip: self.clip, part, voice: vid, at, note }));
        } else if let Some(nid) = self.chord_single_note {
            // accumulate into the existing chord note on a Single staff
            if let Some(mut note) = self.note_clone(part, vid, nid) {
                if !note.pitches.iter().any(|p| p.midi() == pitch.midi()) {
                    note.pitches.push(pitch);
                    self.history.execute(&mut self.comp, Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }));
                }
            }
        } else {
            let id: NoteId = self.comp.ids.fresh();
            let note = Note::single(id, onset, self.effective_duration(), pitch);
            let at = self.sorted_at(part, vid, onset);
            self.history.execute(&mut self.comp, Box::new(InsertNote { clip: self.clip, part, voice: vid, at, note }));
            self.chord_single_note = Some(id);
        }
        self.ensure_clip_length(); // grow the staff as soon as entry passes the end
        self.status = format!("note {:?}{}", pitch.step, pitch.octave);
        self.recompute();
        audition
    }

    fn add_drum_note(&mut self, onset: MusicalTime, key: u8) -> Option<AuditionNote> {
        let part = self.active_part;
        let track_id = self.bound_track(part)?;
        let vidx = tracken_core::drums::drum(key as i32).map(|d| d.voice).unwrap_or(0);
        let vid = match self.voice_id_for_index(vidx) {
            Some(v) => v,
            None => {
                let id: VoiceId = self.comp.ids.fresh();
                self.history.execute(
                    &mut self.comp,
                    Box::new(AddVoice { clip: self.clip, part, id, value: Voice::new(vidx) }),
                );
                id
            }
        };
        let pitch = spell_midi(key as i32, KeySignature::default());
        let audition = self.audition_for(track_id, vidx, pitch);

        let existing_nid = {
            let v = self.comp.clips.get(&self.clip)?.parts.get(&part)?.staff.voices.get(&vid)?;
            v.elements.iter().find_map(|e| match e {
                Element::Note(n) if n.onset == onset => Some(n.id),
                _ => None,
            })
        };

        if let Some(nid) = existing_nid {
            if let Some(mut note) = self.note_clone(part, vid, nid) {
                if !note.pitches.iter().any(|p| p.midi() == pitch.midi()) {
                    note.pitches.push(pitch);
                    self.history.execute(
                        &mut self.comp,
                        Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }),
                    );
                }
            }
        } else {
            let id: NoteId = self.comp.ids.fresh();
            let note = Note::single(id, onset, self.effective_duration(), pitch);
            let at = self.sorted_at(part, vid, onset);
            self.history.execute(
                &mut self.comp,
                Box::new(InsertNote { clip: self.clip, part, voice: vid, at, note }),
            );
        }
        self.ensure_clip_length();
        self.status = format!("drum {}", tracken_core::drums::drum(key as i32).map(|d| d.name).unwrap_or(""));
        self.recompute();
        audition
    }

    fn sorted_at(&self, part: PartId, vid: VoiceId, onset: MusicalTime) -> usize {
        self.comp
            .clips
            .get(&self.clip)
            .and_then(|c| c.parts.get(&part))
            .and_then(|p| p.staff.voices.get(&vid))
            .map(|v| sorted_index(&v.elements, onset))
            .unwrap_or(0)
    }

    fn note_clone(&self, part: PartId, vid: VoiceId, nid: NoteId) -> Option<Note> {
        let v = self.comp.clips.get(&self.clip)?.parts.get(&part)?.staff.voices.get(&vid)?;
        v.elements.iter().find_map(|e| match e {
            Element::Note(n) if n.id == nid => Some(n.clone()),
            _ => None,
        })
    }

    /// The notes the edit verbs act on: the explicit selection, else the cursor note.
    fn targets(&self) -> Vec<NoteId> {
        if !self.selection.is_empty() {
            self.selection.clone()
        } else {
            self.selected_note().into_iter().collect()
        }
    }

    /// Find a note anywhere in the active clip: (part, voice, voice-index, note clone).
    fn locate_note(&self, nid: NoteId) -> Option<(PartId, VoiceId, u8, Note)> {
        let clip = self.comp.clips.get(&self.clip)?;
        for (pid, part) in &clip.parts {
            for (vid, v) in &part.staff.voices {
                if let Some(Element::Note(n)) = v.elements.iter().find(|e| matches!(e, Element::Note(n) if n.id == nid)) {
                    return Some((*pid, *vid, v.index, n.clone()));
                }
            }
        }
        None
    }

    fn set_dots(&mut self, dots: u8) {
        self.dots = dots;
        self.apply_duration();
    }

    fn set_tuplet(&mut self, tuplet: Option<(u32, u32)>) {
        self.tuplet = tuplet;
        self.apply_duration();
    }

    fn effective_grid(&self) -> MusicalDuration {
        if let Some((n, m)) = self.tuplet {
            MusicalDuration::frac(*self.grid.0.numer() * m as i64, *self.grid.0.denom() * n as i64)
        } else {
            self.grid
        }
    }

    fn set_duration(&mut self, dur: MusicalDuration) {
        self.duration = dur;
        self.apply_duration();
    }

    fn apply_duration(&mut self) {
        let dur = self.effective_duration();
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        self.history.begin("set duration");
        for nid in targets {
            if let Some((part, vid, _, mut note)) = self.locate_note(nid) {
                note.duration = dur;
                self.history.execute(&mut self.comp, Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }));
            }
        }
        self.ensure_clip_length();
        self.history.commit();
        self.recompute();
    }

    /// Chromatic transpose of the selection by `semitones`.
    fn transpose_selected(&mut self, semitones: i32) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        self.history.begin("transpose");
        for nid in targets {
            if let Some((part, vid, _, mut note)) = self.locate_note(nid) {
                let key = self.key_at(part, note.onset);
                let is_perc = self.part_is_percussion(part);
                for p in note.pitches.iter_mut() {
                    if is_perc {
                        *p = spell_midi(
                            tracken_core::drums::step(p.midi(), semitones.signum()),
                            KeySignature::default(),
                        );
                    } else {
                        *p = spell_midi(p.midi() + semitones, key);
                    }
                }
                self.history.execute(&mut self.comp, Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }));
            }
        }
        self.history.commit();
        self.recompute();
    }

    /// Cycle the enharmonic spelling of every pitch in the selection in place
    /// (same sounding pitch, different notation). Percussion notes are skipped.
    fn respell_selected(&mut self) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        self.history.begin("respell");
        for nid in targets {
            if let Some((part, vid, _, mut note)) = self.locate_note(nid) {
                if self.part_is_percussion(part) {
                    continue;
                }
                for p in note.pitches.iter_mut() {
                    *p = tracken_core::respell(*p);
                }
                self.history.execute(&mut self.comp, Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }));
            }
        }
        self.history.commit();
        self.recompute();
    }

    /// Set or clear dynamic marking on the selected/targeted notes.
    fn set_dynamic(&mut self, d: Option<Dynamic>) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        self.history.begin("set dynamic");
        for nid in targets {
            if let Some((part, vid, _, mut note)) = self.locate_note(nid) {
                note.markings.retain(|m| !matches!(m, Marking::Dynamic(_)));
                if let Some(dyn_val) = d {
                    note.markings.push(Marking::Dynamic(dyn_val));
                }
                self.history.execute(&mut self.comp, Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }));
            }
        }
        self.history.commit();
        self.recompute();
    }

    /// Check if all targets have a specific marking.
    fn targets_all_have_marking(&self, marking: Marking) -> bool {
        let targets = self.targets();
        if targets.is_empty() {
            return false;
        }
        for &nid in &targets {
            if let Some((_, _, _, note)) = self.locate_note(nid) {
                if !note.markings.contains(&marking) {
                    return false;
                }
            } else {
                return false;
            }
        }
        true
    }

    /// Check if all targets have glissando enabled.
    fn targets_all_have_gliss(&self) -> bool {
        let targets = self.targets();
        if targets.is_empty() {
            return false;
        }
        for &nid in &targets {
            if let Some((_, _, _, note)) = self.locate_note(nid) {
                if !note.gliss_to_next {
                    return false;
                }
            } else {
                return false;
            }
        }
        true
    }

    /// Toggle a marking on the selected/targeted notes.
    fn toggle_marking(&mut self, marking: Marking) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        let every_target_has_it = self.targets_all_have_marking(marking);
        let desc = match marking {
            Marking::Staccato => "toggle staccato",
            Marking::Accent => "toggle accent",
            Marking::Tenuto => "toggle tenuto",
            Marking::Marcato => "toggle marcato",
            Marking::Fermata => "toggle fermata",
            _ => "toggle marking",
        };
        self.history.begin(desc);
        for nid in targets {
            if let Some((part, vid, _, mut note)) = self.locate_note(nid) {
                if every_target_has_it {
                    note.markings.retain(|m| *m != marking);
                } else {
                    if !note.markings.contains(&marking) {
                        note.markings.push(marking);
                    }
                }
                self.history.execute(&mut self.comp, Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }));
            }
        }
        self.history.commit();
        self.recompute();
    }

    /// Commit a drag: diatonic `steps` (vertical — the note lands on the line/space
    /// under the cursor) + time `dq_quarters` (horizontal, snapped to the grid),
    /// applied to the selection as one undo.
    fn apply_drag(&mut self, steps: i32, dq_quarters: f64) {
        if self.selection.is_empty() {
            return;
        }
        let step = self.effective_grid().as_quarters_f64();
        let dq = if step > 0.0 { (dq_quarters / step).round() * step } else { dq_quarters };
        if steps == 0 && dq.abs() < 1e-9 {
            return;
        }
        let dq_rat = MusicalTime::frac((dq * 5040.0).round() as i64, 5040).0;
        let items: Vec<(PartId, VoiceId, Note)> = self
            .selection
            .iter()
            .filter_map(|&nid| self.locate_note(nid).map(|(p, v, _, n)| (p, v, n)))
            .collect();
        if items.is_empty() {
            return;
        }
        self.history.begin("move");
        for (part, vid, mut note) in items {
            let id = note.id;
            // remove then re-insert (keeps the voice onset-sorted after a time move)
            self.history.execute(&mut self.comp, Box::new(RemoveNote { clip: self.clip, part, voice: vid, note: id }));
            let is_perc = self.part_is_percussion(part);
            for p in note.pitches.iter_mut() {
                if is_perc {
                    let mut current_midi = p.midi();
                    for _ in 0..steps.abs() {
                        current_midi = tracken_core::drums::step(current_midi, steps.signum());
                    }
                    *p = spell_midi(current_midi, KeySignature::default());
                } else {
                    *p = transpose_diatonic(*p, steps);
                }
            }
            let onset = MusicalTime(note.onset.0 + dq_rat);
            note.onset = if onset < MusicalTime::ZERO { MusicalTime::ZERO } else { onset };
            let at = self.sorted_at(part, vid, note.onset);
            self.history.execute(&mut self.comp, Box::new(InsertNote { clip: self.clip, part, voice: vid, at, note }));
        }
        self.ensure_clip_length();
        self.history.commit();
        self.recompute();
    }

    fn copy(&mut self) {
        let items: Vec<(u8, Note)> = self
            .selection
            .iter()
            .filter_map(|&nid| self.locate_note(nid).map(|(_, _, vidx, n)| (vidx, n)))
            .collect();
        let Some(min) = items.iter().map(|(_, n)| n.onset).min() else { return };
        self.clipboard = items
            .into_iter()
            .map(|(voice_index, note)| ClipNote { rel: MusicalTime(note.onset.0 - min.0), voice_index, note })
            .collect();
        self.status = format!("copied {}", self.clipboard.len());
    }

    fn cut(&mut self) {
        self.copy();
        let sel = self.selection.clone();
        self.delete_notes(&sel, "cut");
        self.selection.clear();
    }

    fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        let base = self.cursor;
        let part = self.active_part;
        self.history.begin("paste");
        let mut new_sel = Vec::new();
        for cn in self.clipboard.clone() {
            let vid = self.voice_id_for_index(cn.voice_index).or_else(|| self.voice_id_for_index(self.active_voice));
            if let Some(vid) = vid {
                let onset = MusicalTime(base.0 + cn.rel.0);
                let mut note = cn.note;
                note.id = self.comp.ids.fresh();
                note.onset = onset;
                let id = note.id;
                let at = self.sorted_at(part, vid, onset);
                self.history.execute(&mut self.comp, Box::new(InsertNote { clip: self.clip, part, voice: vid, at, note }));
                new_sel.push(id);
            }
        }
        self.ensure_clip_length();
        self.history.commit();
        self.selection = new_sel;
        self.status = "pasted".into();
        self.recompute();
    }

    fn select_all(&mut self) {
        self.selection = self
            .comp
            .clips
            .get(&self.clip)
            .and_then(|c| c.parts.get(&self.active_part))
            .map(|p| {
                p.staff
                    .voices
                    .values()
                    .flat_map(|v| v.elements.iter().filter_map(|e| match e {
                        Element::Note(n) => Some(n.id),
                        _ => None,
                    }))
                    .collect()
            })
            .unwrap_or_default();
    }

    fn delete_notes(&mut self, nids: &[NoteId], label: &str) {
        if nids.is_empty() {
            return;
        }
        self.history.begin(label);
        for &nid in nids {
            if let Some((part, vid, _, _)) = self.locate_note(nid) {
                self.history.execute(&mut self.comp, Box::new(RemoveNote { clip: self.clip, part, voice: vid, note: nid }));
            }
        }
        self.history.commit();
        self.recompute();
    }

    /// Onsets AND note-ends in the active voice — the positions the cursor stops
    /// at, so it can land on rests (a rest begins at a note-end).
    fn event_boundaries(&self) -> Vec<MusicalTime> {
        let mut v = Vec::new();
        if let Some(voice) = self
            .comp
            .clips
            .get(&self.clip)
            .and_then(|c| c.parts.get(&self.active_part))
            .and_then(|p| self.voice_id_for_index(self.active_voice).and_then(|vid| p.staff.voices.get(&vid)))
        {
            for el in &voice.elements {
                if let Element::Note(n) = el {
                    v.push(n.onset);
                    v.push(MusicalTime(n.onset.0 + n.duration.0));
                }
            }
        }
        v.sort();
        v.dedup();
        v
    }

    fn navigate(&mut self, forward: bool) {
        self.selection.clear();
        let bounds = self.event_boundaries();
        if forward {
            match bounds.iter().find(|o| **o > self.cursor) {
                Some(next) => self.cursor = *next,
                None => self.cursor = self.cursor + self.effective_grid(),
            }
        } else if let Some(prev) = bounds.iter().rev().find(|o| **o < self.cursor) {
            self.cursor = *prev;
        } else {
            let back = MusicalTime(self.cursor.0 - self.effective_grid().0);
            self.cursor = if back < MusicalTime::ZERO { MusicalTime::ZERO } else { back };
        }
    }

    fn delete_selected(&mut self) {
        if let Some(te_id) = self.selected_text_event {
            self.delete_text_event(te_id);
            self.selected_text_event = None;
            self.status = "deleted text event".into();
        } else {
            let targets = self.targets();
            self.delete_notes(&targets, "delete");
            self.selection.clear();
            self.status = "deleted".into();
        }
    }

    /// Map a canvas click to (part under the click y, grid-snapped onset at the
    /// click x). Shared by the "Add text event" / "Add program change" actions.
    fn canvas_target_at(&self, pos: [f32; 2]) -> Option<(PartId, MusicalTime)> {
        let clip = self.comp.clips.get(&self.clip)?;
        let space = self.space;
        let y_rel = pos[1];

        let mut part = None;
        for (i, (part_id, _)) in clip.parts.iter().enumerate() {
            let y_offset_i = self.layout.staves[i].y_offset;
            if y_rel >= y_offset_i * space && y_rel <= (y_offset_i + 4.0) * space {
                part = Some(*part_id);
                break;
            }
        }
        let part = part?;
        Some((part, self.snapped_onset_at_x(pos[0])))
    }

    /// The bank+program of a part's bound-track default instrument (else 0/0):
    /// a sensible starting preset for a new program change.
    fn part_default_preset(&self, part: PartId) -> (u16, u8) {
        self.bound_track(part)
            .and_then(|t| self.comp.tracks.get(&t))
            .and_then(|t| self.comp.instruments.get(&t.instrument))
            .and_then(|i| i.articulations.get(&i.default_articulation))
            .map(|a| (a.midi.bank, a.midi.program))
            .unwrap_or((0, 0))
    }

    fn add_text_event_at(&mut self, pos: [f32; 2]) {
        let clip_id = self.clip;
        let Some((part, onset)) = self.canvas_target_at(pos) else { return; };

        let id = self.comp.ids.fresh();
        let te = TextEvent {
            id,
            text: "text".to_string(),
            box_dx: 1.5,
            box_dy: -5.0,
            font_size: 13.0,
            bg: Color { r: 0.12, g: 0.12, b: 0.16, a: 0.85 },
            outline: Color { r: 0.7, g: 0.7, b: 0.78, a: 1.0 },
            text_color: Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            outline_thickness: 1.0,
            leader: true,
            leader_points: vec![[0.0, 0.0]],
            leader_color: None,
            leader_thickness: None,
            leader_tip: LeaderTip::None,
        };

        self.history.begin("Add text event");
        let at = self.comp.clips[&clip_id].parts[&part].staff.events.iter()
            .take_while(|x| x.onset <= onset)
            .count();
        let value = StaffEvent { onset, kind: StaffEventKind::Text(te) };
        self.history.execute(&mut self.comp, Box::new(AddStaffEvent { clip: clip_id, part, at, value }));
        self.history.commit();
        self.selected_text_event = Some(id);
        self.recompute();
    }

    fn add_program_change_at(&mut self, pos: [f32; 2]) {
        let clip_id = self.clip;
        let Some((part, onset)) = self.canvas_target_at(pos) else { return; };

        let (bank, program) = self.part_default_preset(part);
        let id = self.comp.ids.fresh();
        let kind = StaffEventKind::ProgramChange {
            target_voice: None,
            bank,
            program,
            label: TextEvent::default_program_label(id),
        };

        self.history.begin("Add program change");
        let at = self.comp.clips[&clip_id].parts[&part].staff.events.iter()
            .take_while(|x| x.onset <= onset)
            .count();
        self.history.execute(&mut self.comp, Box::new(AddStaffEvent { clip: clip_id, part, at, value: StaffEvent { onset, kind } }));
        self.history.commit();
        self.selected_text_event = Some(id);
        self.recompute();
    }

    fn add_cc_at(&mut self, pos: [f32; 2]) {
        let clip_id = self.clip;
        let Some((part, onset)) = self.canvas_target_at(pos) else { return; };

        let id = self.comp.ids.fresh();
        let kind = StaffEventKind::RawMidi {
            target_voice: None,
            // Default to Reverb at a middling value; edited in the inspector.
            msg: MidiMessage::ControlChange { controller: 91, value: 64 },
            label: TextEvent::default_cc_label(id),
        };

        self.history.begin("Add CC / effect");
        let at = self.comp.clips[&clip_id].parts[&part].staff.events.iter()
            .take_while(|x| x.onset <= onset)
            .count();
        self.history.execute(&mut self.comp, Box::new(AddStaffEvent { clip: clip_id, part, at, value: StaffEvent { onset, kind } }));
        self.history.commit();
        self.selected_text_event = Some(id);
        self.recompute();
    }

    /// Delete a selected text event. Free staff text events and program changes
    /// are deletable staff events; a note's cents annotation is not — clearing
    /// the note's cents (set to 0) removes that box instead.
    fn delete_text_event(&mut self, te_id: TextEventId) {
        let (part, at) = match self.find_text_event(te_id) {
            Some((TeOwner::Staff { part, at }, _)) => (part, at),
            Some((TeOwner::ProgramChange { part, at }, _)) => (part, at),
            Some((TeOwner::RawMidi { part, at }, _)) => (part, at),
            _ => return,
        };
        self.history.begin("Delete staff event");
        self.history.execute(&mut self.comp, Box::new(RemoveStaffEvent { clip: self.clip, part, at }));
        self.history.commit();
        self.recompute();
    }

    fn text_event_at(&self, ui: &imgui::Ui, pos: [f32; 2]) -> Option<TextEventId> {
        let space = self.space;
        for ti in &self.collect_text_events() {
            let te = &ti.te;
            let ps = self.layout.staves.get(ti.staff_index)?;
            let oy = ps.y_offset * space;
            let (edx, edy) = self.effective_box_offset(te);
            let box_left = self.layout.spacing.x(ti.onset) * space + edx * space;
            let box_top = oy + edy * space;

            ui.set_window_font_scale(te.font_size / 13.0);
            let mut text_size = ui.calc_text_size(&ti.display);
            ui.set_window_font_scale(1.0);

            if text_size[0] < 4.0 { text_size[0] = 4.0; }
            if text_size[1] < 4.0 { text_size[1] = 4.0; }
            let box_w = text_size[0] + 8.0;
            let box_h = text_size[1] + 8.0;

            if pos[0] >= box_left && pos[0] <= box_left + box_w
                && pos[1] >= box_top && pos[1] <= box_top + box_h
            {
                return Some(te.id);
            }
        }
        None
    }

    fn draw_text_events(&mut self, ui: &imgui::Ui, origin: [f32; 2]) {
        let dl = ui.get_window_draw_list();
        let space = self.space;

        for ti in &self.collect_text_events() {
            let te = &ti.te;
            let Some(ps) = self.layout.staves.get(ti.staff_index) else { continue };
            let oy = origin[1] + ps.y_offset * space;

            // While this event is selected and being edited in the panel,
            // display the live edit buffer so colors/size/leader update as you
            // edit (the model only changes on commit). Cents boxes derive their
            // text from the note, so the shown string is always `ti.display`.
            let disp = match &self.te_edit {
                Some((eid, edit)) if *eid == te.id => edit,
                _ => te,
            };
            let text = if ti.derived_text { &ti.display } else { &disp.text };
            let (edx, edy) = self.effective_box_offset(te);
            let anchor = [origin[0] + self.layout.spacing.x(ti.onset) * space, oy];
            let box_left = anchor[0] + edx * space;
            let box_top = anchor[1] + edy * space;

            ui.set_window_font_scale(disp.font_size / 13.0);
            let mut text_size = ui.calc_text_size(text);
            if text_size[0] < 4.0 { text_size[0] = 4.0; }
            if text_size[1] < 4.0 { text_size[1] = 4.0; }

            let box_w = text_size[0] + 8.0;
            let box_h = text_size[1] + 8.0;
            let box_right = box_left + box_w;
            let box_bottom = box_top + box_h;

            let bg_color = [disp.bg.r, disp.bg.g, disp.bg.b, disp.bg.a];
            let outline_color = [disp.outline.r, disp.outline.g, disp.outline.b, disp.outline.a];
            let text_color = [disp.text_color.r, disp.text_color.g, disp.text_color.b, disp.text_color.a];

            if disp.leader {
                let lc = disp.leader_color.unwrap_or(disp.outline);
                let leader_color = [lc.r, lc.g, lc.b, lc.a];
                let leader_thick = disp.leader_thickness.unwrap_or(disp.outline_thickness);

                // Leader vertices (geometry from the model; last = tip, earlier
                // = joints; empty ⇒ tip at the onset anchor).
                let pts: Vec<[f32; 2]> = if te.leader_points.is_empty() {
                    vec![anchor]
                } else {
                    te.leader_points
                        .iter()
                        .enumerate()
                        .map(|(idx, p)| {
                            let (px, py) = self.effective_leader_point(te.id, idx, *p);
                            [anchor[0] + px * space, anchor[1] + py * space]
                        })
                        .collect()
                };
                // Box attach: nearest box edge toward the first vertex.
                let first = pts[0];
                let attach = if first[0] < box_left {
                    [box_left, box_top + box_h * 0.5]
                } else if first[0] > box_right {
                    [box_right, box_top + box_h * 0.5]
                } else if first[1] < box_top {
                    [box_left + box_w * 0.5, box_top]
                } else {
                    [box_left + box_w * 0.5, box_bottom]
                };
                let mut prev = attach;
                for p in &pts {
                    dl.add_line(prev, *p, leader_color).thickness(leader_thick).build();
                    prev = *p;
                }
                // Endpoint decoration (tip), pointing along the last segment.
                // Sized to match the ~6px selection handle.
                let tip = *pts.last().unwrap();
                let before = if pts.len() >= 2 { pts[pts.len() - 2] } else { attach };
                match disp.leader_tip {
                    LeaderTip::None => {}
                    LeaderTip::Square => {
                        dl.add_rect([tip[0] - 3.0, tip[1] - 3.0], [tip[0] + 3.0, tip[1] + 3.0], leader_color)
                            .filled(true)
                            .build();
                    }
                    LeaderTip::Circle => {
                        dl.add_circle(tip, 3.5, leader_color).filled(true).build();
                    }
                    LeaderTip::Arrow => {
                        let (dx, dy) = (tip[0] - before[0], tip[1] - before[1]);
                        let len = (dx * dx + dy * dy).sqrt().max(0.001);
                        let (ux, uy) = (dx / len, dy / len); // unit along the leader
                        let (px, py) = (-uy, ux); // perpendicular
                        let base = [tip[0] - ux * 7.0, tip[1] - uy * 7.0];
                        let b1 = [base[0] + px * 4.0, base[1] + py * 4.0];
                        let b2 = [base[0] - px * 4.0, base[1] - py * 4.0];
                        dl.add_triangle(tip, b1, b2, leader_color).filled(true).build();
                    }
                }
                // Draggable handles at each vertex, only when selected.
                if self.selected_text_event == Some(te.id) {
                    for p in &pts {
                        dl.add_rect(
                            [p[0] - 3.0, p[1] - 3.0],
                            [p[0] + 3.0, p[1] + 3.0],
                            [0.2, 0.9, 1.0, 1.0],
                        )
                        .filled(true)
                        .build();
                    }
                }
            }

            dl.add_rect([box_left, box_top], [box_right, box_bottom], bg_color).filled(true).build();
            dl.add_rect([box_left, box_top], [box_right, box_bottom], outline_color).thickness(disp.outline_thickness).build();

            let text_pos = [box_left + 4.0, box_top + 4.0];
            dl.add_text(text_pos, text_color, text);

            ui.set_window_font_scale(1.0);

            if self.selected_text_event == Some(te.id) {
                let h_left = box_left - 2.0;
                let h_top = box_top - 2.0;
                let h_right = box_right + 2.0;
                let h_bottom = box_bottom + 2.0;
                dl.add_rect([h_left, h_top], [h_right, h_bottom], [1.0, 1.0, 0.0, 1.0]).thickness(2.0).build();
            }
        }
        ui.set_window_font_scale(1.0);
    }

    /// Box offset for `te`, using the live drag delta when it is being dragged.
    fn effective_box_offset(&self, te: &TextEvent) -> (f32, f32) {
        if let Interaction::DragText { id, start, cur, orig_dx, orig_dy } = self.interaction {
            if id == te.id {
                return (orig_dx + (cur[0] - start[0]) / self.space, orig_dy + (cur[1] - start[1]) / self.space);
            }
        }
        (te.box_dx, te.box_dy)
    }

    /// Effective offset for leader vertex `index` of event `id`, applying the
    /// live drag delta when that vertex is being dragged.
    fn effective_leader_point(&self, id: TextEventId, index: usize, p: [f32; 2]) -> (f32, f32) {
        if let Interaction::DragLeaderPoint { id: did, index: didx, start, cur, orig } = self.interaction {
            if did == id && didx == index {
                return (orig[0] + (cur[0] - start[0]) / self.space, orig[1] + (cur[1] - start[1]) / self.space);
            }
        }
        (p[0], p[1])
    }

    /// The current leader vertices of event `id` (empty ⇒ the implicit tip).
    fn leader_points_of(&self, id: TextEventId) -> Vec<[f32; 2]> {
        if let Some((_, te)) = self.find_text_event(id) {
            return if te.leader_points.is_empty() { vec![[0.0, 0.0]] } else { te.leader_points };
        }
        vec![[0.0, 0.0]]
    }

    /// Leader vertex (index) whose handle contains `rel` (origin-relative px), for
    /// the given selected event only.
    fn leader_vertex_at(&self, id: TextEventId, rel: [f32; 2]) -> Option<usize> {
        let space = self.space;
        let ti = self.collect_text_events().into_iter().find(|ti| ti.te.id == id)?;
        let ps = self.layout.staves.get(ti.staff_index)?;
        let oy = ps.y_offset * space;
        let ax = self.layout.spacing.x(ti.onset) * space;
        let pts = if ti.te.leader_points.is_empty() { vec![[0.0, 0.0]] } else { ti.te.leader_points.clone() };
        for (idx, p) in pts.iter().enumerate() {
            let (px, py) = self.effective_leader_point(id, idx, *p);
            let vx = ax + px * space;
            let vy = oy + py * space;
            if (rel[0] - vx).abs() <= 5.0 && (rel[1] - vy).abs() <= 5.0 {
                return Some(idx);
            }
        }
        None
    }

    /// Leader segment near `rel`: the insert index (vertex index the new joint
    /// takes) and its offset from the anchor. For the given selected event only.
    fn leader_segment_at(&self, ui: &imgui::Ui, id: TextEventId, rel: [f32; 2]) -> Option<(usize, [f32; 2])> {
        let space = self.space;
        let ti = self.collect_text_events().into_iter().find(|ti| ti.te.id == id)?;
        if !ti.te.leader {
            return None;
        }
        let ps = self.layout.staves.get(ti.staff_index)?;
        let oy = ps.y_offset * space;
        let ax = self.layout.spacing.x(ti.onset) * space;
        let pts = if ti.te.leader_points.is_empty() { vec![[0.0, 0.0]] } else { ti.te.leader_points.clone() };
        // vertex rel positions
        let verts: Vec<[f32; 2]> = pts
            .iter()
            .enumerate()
            .map(|(idx, p)| {
                let (px, py) = self.effective_leader_point(id, idx, *p);
                [ax + px * space, oy + py * space]
            })
            .collect();
        // box attach (nearest edge toward the first vertex)
        let (bl, bt, bw, bh) = self.text_box_rect_rel(ui, &ti, oy);
        let (br, bb) = (bl + bw, bt + bh);
        let first = verts[0];
        let attach = if first[0] < bl {
            [bl, bt + bh * 0.5]
        } else if first[0] > br {
            [br, bt + bh * 0.5]
        } else if first[1] < bt {
            [bl + bw * 0.5, bt]
        } else {
            [bl + bw * 0.5, bb]
        };
        // segments: attach→v0 (insert idx 0), v_k→v_{k+1} (insert idx k+1)
        let mut prev = attach;
        for (k, v) in verts.iter().enumerate() {
            if point_seg_dist(rel, prev, *v) <= 5.0 {
                let off = [rel[0] / space - self.layout.spacing.x(ti.onset), rel[1] / space - ps.y_offset];
                return Some((k, off));
            }
            prev = *v;
        }
        None
    }

    /// Box rect (origin-relative px) for a collected text event: (left, top, w, h).
    fn text_box_rect_rel(&self, ui: &imgui::Ui, ti: &TeInstance, oy_rel: f32) -> (f32, f32, f32, f32) {
        let space = self.space;
        let (edx, edy) = self.effective_box_offset(&ti.te);
        let box_left = self.layout.spacing.x(ti.onset) * space + edx * space;
        let box_top = oy_rel + edy * space;
        ui.set_window_font_scale(ti.te.font_size / 13.0);
        let mut ts = ui.calc_text_size(&ti.display);
        ui.set_window_font_scale(1.0);
        if ts[0] < 4.0 { ts[0] = 4.0; }
        if ts[1] < 4.0 { ts[1] = 4.0; }
        (box_left, box_top, ts[0] + 8.0, ts[1] + 8.0)
    }

    /// Write new leader vertices for event `id` (one undo entry).
    fn commit_leader_points(&mut self, id: TextEventId, points: Vec<[f32; 2]>) {
        self.edit_text_event(id, "Edit leader", move |te| te.leader_points = points);
    }

    /// Try to start/handle a leader op at a press: vertex → drag (or double-click
    /// remove); segment double-click → insert a joint. Returns true if consumed.
    fn try_leader_press(&mut self, ui: &imgui::Ui, rel: [f32; 2]) -> bool {
        let Some(id) = self.selected_text_event else { return false };
        let dbl = ui.is_mouse_double_clicked(imgui::MouseButton::Left);
        if let Some(vi) = self.leader_vertex_at(id, rel) {
            if dbl {
                let mut pts = self.leader_points_of(id);
                if pts.len() > 1 {
                    pts.remove(vi);
                    self.commit_leader_points(id, pts);
                }
            } else {
                let pts = self.leader_points_of(id);
                let orig = pts.get(vi).copied().unwrap_or([0.0, 0.0]);
                self.interaction = Interaction::DragLeaderPoint { id, index: vi, start: rel, cur: rel, orig };
            }
            return true;
        }
        if let Some((ii, off)) = self.leader_segment_at(ui, id, rel) {
            // Double-click inserts a joint; a single click on the leader is
            // consumed too, so the first click of a double-click doesn't fall
            // through to the marquee and deselect the event.
            if dbl {
                let mut pts = self.leader_points_of(id);
                pts.insert(ii, off);
                self.commit_leader_points(id, pts);
            }
            return true;
        }
        false
    }

    /// The committed box offset of the text event with `id` (model, not drag).
    fn text_event_box_offset(&self, id: TextEventId) -> Option<(f32, f32)> {
        self.find_text_event(id).map(|(_, te)| (te.box_dx, te.box_dy))
    }

    /// Every overlay-editable text event in the current clip — free staff text
    /// events and note cents annotations alike — as owned snapshots. The overlay
    /// read paths (draw, hit-test, leader geometry) iterate this so they treat
    /// both owners uniformly; commits route by `owner`.
    fn collect_text_events(&self) -> Vec<TeInstance> {
        let mut out = Vec::new();
        let Some(clip) = self.comp.clips.get(&self.clip) else { return out };
        for (i, (part_id, part)) in clip.parts.iter().enumerate() {
            for (at, ev) in part.staff.events.iter().enumerate() {
                if let StaffEventKind::Text(te) = &ev.kind {
                    out.push(TeInstance {
                        te: te.clone(),
                        display: te.text.clone(),
                        derived_text: false,
                        onset: ev.onset,
                        staff_index: i,
                        owner: TeOwner::Staff { part: *part_id, at },
                    });
                }
            }
            for (at, ev) in part.staff.events.iter().enumerate() {
                if let StaffEventKind::ProgramChange { bank, program, label, .. } = &ev.kind {
                    out.push(TeInstance {
                        te: label.clone(),
                        display: self.preset_name(*bank, *program),
                        derived_text: true,
                        onset: ev.onset,
                        staff_index: i,
                        owner: TeOwner::ProgramChange { part: *part_id, at },
                    });
                }
            }
            for (at, ev) in part.staff.events.iter().enumerate() {
                if let StaffEventKind::RawMidi {
                    msg: MidiMessage::ControlChange { controller, value },
                    label,
                    ..
                } = &ev.kind
                {
                    out.push(TeInstance {
                        te: label.clone(),
                        display: cc_label(*controller, *value),
                        derived_text: true,
                        onset: ev.onset,
                        staff_index: i,
                        owner: TeOwner::RawMidi { part: *part_id, at },
                    });
                }
            }
            for (voice_id, voice) in &part.staff.voices {
                for el in &voice.elements {
                    let Element::Note(n) = el else { continue };
                    let Some(te) = &n.cents_label else { continue };
                    let cents = n.pitches.iter().find_map(|p| p.cents.filter(|&c| c != 0)).unwrap_or(0);
                    out.push(TeInstance {
                        te: te.clone(),
                        display: note::cents_label_text(cents),
                        derived_text: true,
                        onset: n.onset,
                        staff_index: i,
                        owner: TeOwner::Note { part: *part_id, voice: *voice_id, note: n.id },
                    });
                }
            }
        }
        out
    }

    /// Display name for a SoundFont preset — the box text for a program change.
    fn preset_name(&self, bank: u16, program: u8) -> String {
        self.presets
            .iter()
            .find(|p| p.bank == bank && p.program == program)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("{bank}:{program}"))
    }

    /// Locate the text event with `id`, returning its owner and a clone.
    fn find_text_event(&self, id: TextEventId) -> Option<(TeOwner, TextEvent)> {
        self.collect_text_events()
            .into_iter()
            .find(|ti| ti.te.id == id)
            .map(|ti| (ti.owner, ti.te))
    }

    /// The onset of `id`'s event if it is retimeable (a staff-event annotation);
    /// `None` for note-owned cents boxes (their time is the note's).
    fn text_event_onset(&self, id: TextEventId) -> Option<MusicalTime> {
        let (owner, _) = self.find_text_event(id)?;
        let (part, at) = owner.staff_location()?;
        self.comp.clips.get(&self.clip)?.parts.get(&part)?.staff.events.get(at).map(|e| e.onset)
    }

    /// Move a retimeable annotation to `new_onset`, applying `f` to its embedded
    /// label box, preserving its kind. Kind-agnostic: it rewrites the whole
    /// `StaffEvent`, so every staff-event annotation is covered. One undo entry.
    fn retime_with(&mut self, id: TextEventId, new_onset: MusicalTime, f: impl FnOnce(&mut TextEvent)) {
        let Some((owner, _)) = self.find_text_event(id) else { return };
        let Some((part, at)) = owner.staff_location() else { return };
        let Some(mut ev) = self
            .comp
            .clips
            .get(&self.clip)
            .and_then(|c| c.parts.get(&part))
            .and_then(|p| p.staff.events.get(at))
            .cloned()
        else {
            return;
        };
        ev.onset = new_onset;
        if let Some(label) = staff_event_label_mut(&mut ev.kind) {
            f(label);
        }
        self.history.begin("Retime annotation");
        self.history.execute(&mut self.comp, Box::new(RemoveStaffEvent { clip: self.clip, part, at }));
        // Insert index among the now-shorter, onset-sorted event list.
        let idx = self.comp.clips[&self.clip].parts[&part]
            .staff
            .events
            .iter()
            .take_while(|x| x.onset <= new_onset)
            .count();
        self.history.execute(&mut self.comp, Box::new(AddStaffEvent { clip: self.clip, part, at: idx, value: ev }));
        self.history.commit();
        self.recompute();
    }

    /// Retime an annotation, leaving its label box untouched (inspector Time).
    fn retime_text_event(&mut self, id: TextEventId, new_onset: MusicalTime) {
        self.retime_with(id, new_onset, |_| {});
    }

    /// Retime by dragging the leader endpoint to a new score x: the onset snaps
    /// to the grid under the dropped tip, while the box and other joints stay
    /// visually put (their offsets shift by the moved anchor) and the tip keeps
    /// its dragged position. `index` is the endpoint's leader-point index; `ndx`
    /// / `ndy` are its dragged offsets from the OLD anchor (staff spaces).
    fn retime_by_endpoint(&mut self, id: TextEventId, index: usize, ndx: f32, ndy: f32) {
        let Some(old_onset) = self.text_event_onset(id) else { return };
        let a_old = self.layout.spacing.x(old_onset);
        let q = self.layout.spacing.quarters_at_x(a_old + ndx).max(0.0);
        // Snap the tip's x (and thus the onset) to the grid, like note placement;
        // "No grid" allows free position/time (fine 1/5040-quarter resolution).
        let new_onset = if self.show_grid {
            self.snap_quarters(q)
        } else {
            MusicalTime::frac((q * 5040.0).round() as i64, 5040)
        };
        let a_new = self.layout.spacing.x(new_onset);
        let shift = a_old - a_new; // added to old-anchor offsets to keep them put
        self.retime_with(id, new_onset, move |label| {
            label.box_dx += shift;
            let mut pts = if label.leader_points.is_empty() { vec![[0.0, 0.0]] } else { label.leader_points.clone() };
            for (i, p) in pts.iter_mut().enumerate() {
                if i == index {
                    // The endpoint sits on the (snapped) onset; vertical aim free.
                    *p = [0.0, ndy];
                } else {
                    p[0] += shift;
                }
            }
            label.leader_points = pts;
        });
    }

    /// Snap a quarter-note position to the effective grid, as a `MusicalTime`.
    fn snap_quarters(&self, q: f64) -> MusicalTime {
        let step = self.effective_grid().as_quarters_f64();
        let snapped = (q.max(0.0) / step).round() * step;
        MusicalTime::frac((snapped * 5040.0).round() as i64, 5040)
    }

    /// Grid-snapped onset for a canvas x (pixels from origin), like creation.
    fn snapped_onset_at_x(&self, x_rel: f32) -> MusicalTime {
        self.snap_quarters(self.layout.spacing.quarters_at_x(x_rel / self.space))
    }

    /// Apply `edit` to whichever model event owns `id`, as one undo entry under
    /// `label`. `f` mutates the stored `TextEvent`; for a note owner it rewrites
    /// the note's `cents_label`.
    fn edit_text_event(&mut self, id: TextEventId, label: &str, f: impl FnOnce(&mut TextEvent)) {
        let Some((owner, mut te)) = self.find_text_event(id) else { return };
        f(&mut te);
        self.history.begin(label);
        match owner {
            TeOwner::Staff { part, at } => {
                let onset = self
                    .comp
                    .clips
                    .get(&self.clip)
                    .and_then(|c| c.parts.get(&part))
                    .and_then(|p| p.staff.events.get(at))
                    .map(|e| e.onset)
                    .unwrap_or(MusicalTime::ZERO);
                let value = StaffEvent { onset, kind: StaffEventKind::Text(te) };
                self.history.execute(&mut self.comp, Box::new(SetStaffEvent { clip: self.clip, part, at, value }));
            }
            TeOwner::Note { part, voice, note } => {
                if let Some(mut n) = self.locate_note(note).map(|(_, _, _, n)| n) {
                    n.cents_label = Some(te);
                    self.history.execute(&mut self.comp, Box::new(SetNote { clip: self.clip, part, voice, note, value: n }));
                }
            }
            TeOwner::ProgramChange { part, at } => {
                // Rebuild the event with the mutated label, keeping its data.
                if let Some(ev) = self
                    .comp
                    .clips
                    .get(&self.clip)
                    .and_then(|c| c.parts.get(&part))
                    .and_then(|p| p.staff.events.get(at))
                    .cloned()
                {
                    if let StaffEventKind::ProgramChange { target_voice, bank, program, .. } = ev.kind {
                        let value = StaffEvent {
                            onset: ev.onset,
                            kind: StaffEventKind::ProgramChange { target_voice, bank, program, label: te },
                        };
                        self.history.execute(&mut self.comp, Box::new(SetStaffEvent { clip: self.clip, part, at, value }));
                    }
                }
            }
            TeOwner::RawMidi { part, at } => {
                // Rebuild the event with the mutated label, keeping its data.
                if let Some(ev) = self
                    .comp
                    .clips
                    .get(&self.clip)
                    .and_then(|c| c.parts.get(&part))
                    .and_then(|p| p.staff.events.get(at))
                    .cloned()
                {
                    if let StaffEventKind::RawMidi { target_voice, msg, .. } = ev.kind {
                        let value = StaffEvent {
                            onset: ev.onset,
                            kind: StaffEventKind::RawMidi { target_voice, msg, label: te },
                        };
                        self.history.execute(&mut self.comp, Box::new(SetStaffEvent { clip: self.clip, part, at, value }));
                    }
                }
            }
        }
        self.history.commit();
        self.recompute();
    }

    /// Commit new instrument/target for a program change (one undo entry),
    /// keeping its label box. Triggers `recompute` so the sound updates.
    fn set_program_change(&mut self, id: TextEventId, target_voice: Option<u8>, bank: u16, program: u8) {
        let Some((TeOwner::ProgramChange { part, at }, _)) = self.find_text_event(id) else { return };
        let Some(ev) = self
            .comp
            .clips
            .get(&self.clip)
            .and_then(|c| c.parts.get(&part))
            .and_then(|p| p.staff.events.get(at))
            .cloned()
        else {
            return;
        };
        let StaffEventKind::ProgramChange { label, .. } = ev.kind else { return };
        let value = StaffEvent {
            onset: ev.onset,
            kind: StaffEventKind::ProgramChange { target_voice, bank, program, label },
        };
        self.history.begin("Program change");
        self.history.execute(&mut self.comp, Box::new(SetStaffEvent { clip: self.clip, part, at, value }));
        self.history.commit();
        self.recompute();
    }

    /// Commit a new controller/value/target for a CC (one undo entry), keeping
    /// its label box. Triggers `recompute` so the effect updates.
    fn set_raw_midi_cc(&mut self, id: TextEventId, target_voice: Option<u8>, controller: u8, value: u8) {
        let Some((TeOwner::RawMidi { part, at }, _)) = self.find_text_event(id) else { return };
        let Some(ev) = self
            .comp
            .clips
            .get(&self.clip)
            .and_then(|c| c.parts.get(&part))
            .and_then(|p| p.staff.events.get(at))
            .cloned()
        else {
            return;
        };
        let StaffEventKind::RawMidi { label, .. } = ev.kind else { return };
        let value = StaffEvent {
            onset: ev.onset,
            kind: StaffEventKind::RawMidi {
                target_voice,
                msg: MidiMessage::ControlChange { controller, value },
                label,
            },
        };
        self.history.begin("CC / effect");
        self.history.execute(&mut self.comp, Box::new(SetStaffEvent { clip: self.clip, part, at, value }));
        self.history.commit();
        self.recompute();
    }

    /// Commit a dragged box offset (one undo entry per drag).
    fn commit_text_event_offset(&mut self, id: TextEventId, dx: f32, dy: f32) {
        self.edit_text_event(id, "Move text event", move |te| {
            te.box_dx = dx;
            te.box_dy = dy;
        });
    }

    /// Commit the panel-edited properties (text/font/colors/thickness/leader),
    /// keeping the model's current box offset (owned by the drag, not the panel).
    fn commit_text_event_props(&mut self, id: TextEventId, edit: &TextEvent) {
        let e = edit.clone();
        self.edit_text_event(id, "Edit text event", move |te| {
            te.text = e.text;
            te.font_size = e.font_size;
            te.bg = e.bg;
            te.outline = e.outline;
            te.text_color = e.text_color;
            te.outline_thickness = e.outline_thickness;
            te.leader = e.leader;
            te.leader_color = e.leader_color;
            te.leader_thickness = e.leader_thickness;
            te.leader_tip = e.leader_tip;
        });
    }

    fn text_event_panel(&mut self, ui: &imgui::Ui) {
        ui.window("Text Event").build(|| {
            let Some(id) = self.selected_text_event else {
                self.te_edit = None;
                ui.text_disabled("Select a text event to edit its properties.");
                return;
            };
            // (Re)load the edit buffer when the selection changes, so in-progress
            // edits within one selection survive per-frame rebuilds.
            if self.te_edit.as_ref().map(|(bid, _)| *bid) != Some(id) {
                self.te_edit = self.find_text_event(id).map(|(_, te)| (id, te));
            }
            // A note's cents annotation shows a cents control (its text is
            // derived) instead of a free-text field; everything else is shared.
            let cents_owner: Option<(NoteId, i16)> = match self.find_text_event(id) {
                Some((TeOwner::Note { note, .. }, _)) => {
                    let c = self
                        .locate_note(note)
                        .and_then(|(_, _, _, n)| n.pitches.iter().find_map(|p| p.cents))
                        .unwrap_or(0);
                    Some((note, c))
                }
                _ => None,
            };
            // A program change shows an instrument (preset) picker + a target-voice
            // selector instead of a text field. Read its current data + the part's
            // voice indices for the combo.
            let program_owner: Option<(u16, u8, Option<u8>)> = match self.find_text_event(id) {
                Some((TeOwner::ProgramChange { part, at }, _)) => self
                    .comp
                    .clips
                    .get(&self.clip)
                    .and_then(|c| c.parts.get(&part))
                    .and_then(|p| p.staff.events.get(at))
                    .and_then(|ev| match &ev.kind {
                        StaffEventKind::ProgramChange { bank, program, target_voice, .. } => {
                            Some((*bank, *program, *target_voice))
                        }
                        _ => None,
                    }),
                _ => None,
            };
            // A control change shows a controller picker + a value slider + a
            // target-voice selector. Read its current data (controller, value,
            // target_voice) the same way.
            let cc_owner: Option<(u8, u8, Option<u8>)> = match self.find_text_event(id) {
                Some((TeOwner::RawMidi { part, at }, _)) => self
                    .comp
                    .clips
                    .get(&self.clip)
                    .and_then(|c| c.parts.get(&part))
                    .and_then(|p| p.staff.events.get(at))
                    .and_then(|ev| match &ev.kind {
                        StaffEventKind::RawMidi {
                            msg: MidiMessage::ControlChange { controller, value },
                            target_voice,
                            ..
                        } => Some((*controller, *value, *target_voice)),
                        _ => None,
                    }),
                _ => None,
            };
            // Onset of a retimeable annotation (staff event); None for cents boxes.
            let retime_onset = self.text_event_onset(id);
            // The part's voice indices, for the target-voice combo shared by the
            // program-change and CC branches.
            let target_voices: Vec<u8> = match self.find_text_event(id) {
                Some((TeOwner::ProgramChange { part, .. }, _))
                | Some((TeOwner::RawMidi { part, .. }, _)) => self
                    .comp
                    .clips
                    .get(&self.clip)
                    .and_then(|c| c.parts.get(&part))
                    .map(|p| {
                        let mut v: Vec<u8> = p.staff.voices.values().map(|v| v.index).collect();
                        v.sort_unstable();
                        v
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            };

            // Take the buffer out to edit locally (avoids a borrow clash with the
            // commit calls, which need &mut self).
            let Some((_, mut edit)) = self.te_edit.take() else {
                ui.text_disabled("Select a text event to edit its properties.");
                return;
            };

            let mut commit = false;
            let mut delete = false;
            // Some(new opt cents) once a cents edit is committed this frame.
            let mut cents_change: Option<Option<i16>> = None;
            // Some((target_voice, bank, program)) once a program-change edit commits.
            let mut program_change: Option<(Option<u8>, u16, u8)> = None;
            // Some((target_voice, controller, value)) once a CC edit commits.
            let mut cc_change: Option<(Option<u8>, u8, u8)> = None;
            // Some(new onset) once a Time edit commits.
            let mut retime: Option<MusicalTime> = None;

            if let Some((_, cur_cents)) = cents_owner {
                ui.text("Pitch offset (cents)");
                let mut cv = cur_cents as i32;
                ui.set_next_item_width(120.0);
                ui.input_int("##te_cents", &mut cv).build();
                if ui.is_item_deactivated_after_edit() {
                    let cv = cv.clamp(-2400, 2400);
                    cents_change = Some(if cv == 0 { None } else { Some(cv as i16) });
                }
                ui.same_line();
                ui.text_disabled("(box text is derived; 0 removes it)");
            } else if let Some((bank, program, target_voice)) = program_owner {
                // Instrument (SoundFont preset) picker — box text derives from it.
                ui.set_next_item_width(220.0);
                if self.presets.is_empty() {
                    let mut bp = [bank as i32, program as i32];
                    ui.input_int2("Instrument (bank:prog)", &mut bp).build();
                    if ui.is_item_deactivated_after_edit() {
                        program_change =
                            Some((target_voice, bp[0].clamp(0, 16383) as u16, bp[1].clamp(0, 127) as u8));
                    }
                } else if let Some(_cb) = ui.begin_combo("Instrument", self.preset_name(bank, program)) {
                    let presets = self.presets.clone();
                    for p in &presets {
                        let sel = p.bank == bank && p.program == program;
                        let label = format!("{:03}:{:03} {}", p.bank, p.program, p.name);
                        if ui.selectable_config(label).selected(sel).build() {
                            program_change = Some((target_voice, p.bank, p.program));
                        }
                    }
                }
                // Target voice: all voices of the part, or one (VPG member).
                let cur_tv = match target_voice {
                    None => "All voices".to_string(),
                    Some(v) => format!("Voice {v}"),
                };
                ui.set_next_item_width(160.0);
                if let Some(_cb) = ui.begin_combo("Target", &cur_tv) {
                    if ui.selectable_config("All voices").selected(target_voice.is_none()).build() {
                        program_change = Some((None, bank, program));
                    }
                    for vi in &target_voices {
                        if ui.selectable_config(format!("Voice {vi}")).selected(target_voice == Some(*vi)).build() {
                            program_change = Some((Some(*vi), bank, program));
                        }
                    }
                }
            } else if let Some((committed_ctrl, committed_val, target_voice)) = cc_owner {
                // (Re)load the persistent (controller, value) buffer when the
                // selection changes, so a Value-slider drag survives per-frame
                // rebuilds; otherwise imgui resets it to the committed value.
                if self.te_cc.map(|(bid, ..)| bid) != Some(id) {
                    self.te_cc = Some((id, committed_ctrl, committed_val));
                }
                let (_, mut controller, mut value) = self.te_cc.unwrap();

                // Controller picker — box text derives from the name + value.
                let cur_ctrl = match cc_name(controller) {
                    Some(name) => format!("{controller:03} {name}"),
                    None => format!("{controller:03} (CC)"),
                };
                ui.set_next_item_width(220.0);
                if let Some(_cb) = ui.begin_combo("Controller", &cur_ctrl) {
                    for (n, name) in CC_NAMES {
                        let sel = *n == controller;
                        if ui.selectable_config(format!("{n:03} {name}")).selected(sel).build() {
                            controller = *n;
                            cc_change = Some((target_voice, controller, value));
                        }
                    }
                }
                // Raw controller number, for arbitrary (unnamed) controllers.
                let mut cn = controller as i32;
                ui.set_next_item_width(120.0);
                ui.input_int("Controller #", &mut cn).build();
                if ui.is_item_deactivated_after_edit() {
                    controller = cn.clamp(0, 127) as u8;
                    cc_change = Some((target_voice, controller, value));
                }
                // Value slider (0..=127). Bound to the persistent buffer so the
                // drag isn't reset each frame; commits once on release.
                let mut vv = value as i32;
                ui.set_next_item_width(220.0);
                ui.slider("Value", 0, 127, &mut vv);
                value = vv.clamp(0, 127) as u8;
                if ui.is_item_deactivated_after_edit() {
                    cc_change = Some((target_voice, controller, value));
                }
                // Target voice: all voices of the part, or one (VPG member).
                let cur_tv = match target_voice {
                    None => "All voices".to_string(),
                    Some(v) => format!("Voice {v}"),
                };
                ui.set_next_item_width(160.0);
                if let Some(_cb) = ui.begin_combo("Target", &cur_tv) {
                    if ui.selectable_config("All voices").selected(target_voice.is_none()).build() {
                        cc_change = Some((None, controller, value));
                    }
                    for vi in &target_voices {
                        if ui.selectable_config(format!("Voice {vi}")).selected(target_voice == Some(*vi)).build() {
                            cc_change = Some((Some(*vi), controller, value));
                        }
                    }
                }
                // Save the in-progress buffer for the next frame.
                self.te_cc = Some((id, controller, value));
            } else {
                ui.text("Text");
                ui.input_text_multiline("##te_text", &mut edit.text, [0.0, 60.0]).build();
                if ui.is_item_deactivated_after_edit() {
                    commit = true;
                }
            }

            // Time (onset) — only for retimeable staff-event annotations.
            if let Some(onset) = retime_onset {
                let mut beats = onset.as_quarters_f64() as f32;
                ui.set_next_item_width(120.0);
                ui.input_float("Time (beats)", &mut beats).build();
                if ui.is_item_deactivated_after_edit() {
                    retime = Some(self.snap_quarters(beats as f64));
                }
            }

            ui.set_next_item_width(160.0);
            ui.slider("Font size", 6.0, 72.0, &mut edit.font_size);
            if ui.is_item_deactivated_after_edit() {
                commit = true;
            }

            let mut bg = [edit.bg.r, edit.bg.g, edit.bg.b, edit.bg.a];
            if ui.color_edit4("Background", &mut bg) {
                edit.bg = Color { r: bg[0], g: bg[1], b: bg[2], a: bg[3] };
            }
            if ui.is_item_deactivated_after_edit() {
                commit = true;
            }

            let mut oc = [edit.outline.r, edit.outline.g, edit.outline.b, edit.outline.a];
            if ui.color_edit4("Outline", &mut oc) {
                edit.outline = Color { r: oc[0], g: oc[1], b: oc[2], a: oc[3] };
            }
            if ui.is_item_deactivated_after_edit() {
                commit = true;
            }

            let mut tc = [edit.text_color.r, edit.text_color.g, edit.text_color.b, edit.text_color.a];
            if ui.color_edit4("Text color", &mut tc) {
                edit.text_color = Color { r: tc[0], g: tc[1], b: tc[2], a: tc[3] };
            }
            if ui.is_item_deactivated_after_edit() {
                commit = true;
            }

            ui.set_next_item_width(160.0);
            ui.slider("Outline width", 0.5, 8.0, &mut edit.outline_thickness);
            if ui.is_item_deactivated_after_edit() {
                commit = true;
            }

            if ui.checkbox("Leader line", &mut edit.leader) {
                commit = true;
            }
            if edit.leader {
                // Override toggle: on ⇒ Some(color/width), off ⇒ None (= outline).
                let mut override_style = edit.leader_color.is_some() || edit.leader_thickness.is_some();
                if ui.checkbox("  Override leader color/width", &mut override_style) {
                    if override_style {
                        edit.leader_color = Some(edit.outline);
                        edit.leader_thickness = Some(edit.outline_thickness);
                    } else {
                        edit.leader_color = None;
                        edit.leader_thickness = None;
                    }
                    commit = true;
                }
                if override_style {
                    let cur = edit.leader_color.unwrap_or(edit.outline);
                    let mut lc = [cur.r, cur.g, cur.b, cur.a];
                    if ui.color_edit4("Leader color", &mut lc) {
                        edit.leader_color = Some(Color { r: lc[0], g: lc[1], b: lc[2], a: lc[3] });
                    }
                    if ui.is_item_deactivated_after_edit() {
                        commit = true;
                    }
                    let mut lw = edit.leader_thickness.unwrap_or(edit.outline_thickness);
                    ui.set_next_item_width(160.0);
                    if ui.slider("Leader width", 0.5, 8.0, &mut lw) {
                        edit.leader_thickness = Some(lw);
                    }
                    if ui.is_item_deactivated_after_edit() {
                        commit = true;
                    }
                }
                // Endpoint tip decoration.
                let tip_label = |t: LeaderTip| match t {
                    LeaderTip::None => "None",
                    LeaderTip::Square => "Square",
                    LeaderTip::Circle => "Circle",
                    LeaderTip::Arrow => "Arrow",
                };
                ui.set_next_item_width(120.0);
                if let Some(_c) = ui.begin_combo("Endpoint tip", tip_label(edit.leader_tip)) {
                    for t in [LeaderTip::None, LeaderTip::Square, LeaderTip::Circle, LeaderTip::Arrow] {
                        if ui.selectable_config(tip_label(t)).selected(edit.leader_tip == t).build() {
                            edit.leader_tip = t;
                            commit = true;
                        }
                    }
                }
            }

            ui.separator();
            // Cents boxes aren't deletable — clearing the offset (0) removes them.
            if cents_owner.is_none() && ui.button("Delete") {
                delete = true;
            }

            // Put the buffer back, then run any commit/delete (borrow of te_edit
            // is released before these &mut self calls).
            self.te_edit = Some((id, edit.clone()));
            if commit {
                self.commit_text_event_props(id, &edit);
            }
            if let (Some((note_id, _)), Some(newc)) = (cents_owner, cents_change) {
                self.set_cents_on_note(note_id, newc);
                if newc.is_none() {
                    // The box is gone; drop the selection/edit buffer.
                    self.selected_text_event = None;
                    self.te_edit = None;
                }
            }
            if let Some((tv, bank, program)) = program_change {
                self.set_program_change(id, tv, bank, program);
            }
            if let Some((tv, controller, value)) = cc_change {
                self.set_raw_midi_cc(id, tv, controller, value);
            }
            if let Some(new_onset) = retime {
                self.retime_text_event(id, new_onset);
            }
            if delete {
                self.delete_text_event(id);
                self.selected_text_event = None;
                self.te_edit = None;
            }
        });
    }

    /// Toggle tie-to-next on the target notes.
    fn toggle_tie(&mut self) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        self.history.begin("tie");
        for nid in targets {
            if let Some((part, vid, _, mut note)) = self.locate_note(nid) {
                note.tie_to_next = !note.tie_to_next;
                self.history.execute(&mut self.comp, Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }));
            }
        }
        self.history.commit();
        self.recompute();
    }

    /// Toggle gliss-to-next on the target notes.
    fn toggle_gliss(&mut self) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        let every_target_has_it = self.targets_all_have_gliss();
        self.history.begin("gliss");
        for nid in targets {
            if let Some((part, vid, _, mut note)) = self.locate_note(nid) {
                note.gliss_to_next = !every_target_has_it;
                self.history.execute(&mut self.comp, Box::new(SetNote { clip: self.clip, part, voice: vid, note: nid, value: note }));
            }
        }
        self.history.commit();
        self.recompute();
    }

    fn undo(&mut self) {
        if self.history.undo(&mut self.comp) {
            self.status = "undo".into();
            self.recompute();
        }
    }

    fn redo(&mut self) {
        if self.history.redo(&mut self.comp) {
            self.status = "redo".into();
            self.recompute();
        }
    }

    fn recompute(&mut self) {
        if let Some(clip) = self.comp.clips.get(&self.clip) {
            self.layout = layout_clip(clip, &self.metrics, self.h_spacing, &self.hidden_voices);
        }
        if let Some(e) = &self.engine {
            let perf = match self.play_scope {
                PlayScope::Composition => compile(&self.comp),
                PlayScope::Fragment => compile_clip(&self.comp, self.clip),
            };
            e.set_performance(perf);
        }
    }

    fn play_fragment(&mut self) {
        let fresh = self.play_scope != PlayScope::Fragment;
        self.play_scope = PlayScope::Fragment;
        if let Some(e) = &self.engine {
            e.set_performance(compile_clip(&self.comp, self.clip));
            // Resume from the paused playhead; restart when the scope changed
            // (the old position is meaningless) or the piece already ended.
            if fresh || e.playhead_seconds() >= e.end_seconds() {
                e.play_from_start();
            } else {
                e.play();
            }
        }
    }

    fn play_composition(&mut self) {
        let fresh = self.play_scope != PlayScope::Composition;
        self.play_scope = PlayScope::Composition;
        if let Some(e) = &self.engine {
            e.set_performance(compile(&self.comp));
            if fresh || e.playhead_seconds() >= e.end_seconds() {
                e.play_from_start();
            } else {
                e.play();
            }
        }
    }

    /// Pause playback in place (the playhead keeps its position).
    fn pause(&mut self) {
        if let Some(e) = &self.engine {
            e.stop();
        }
    }

    /// Jump the playhead to the start (playback, if any, continues from 0).
    fn rewind_to_start(&mut self) {
        if let Some(e) = &self.engine {
            e.seek_seconds(0.0);
        }
    }

    /// Seek the engine to quarter-note position `q` on the composition
    /// timeline, switching to composition scope (recompiling if needed) so a
    /// following Play resumes from the clicked spot.
    fn seek_composition_q(&mut self, q: f64) {
        if self.play_scope != PlayScope::Composition {
            self.play_scope = PlayScope::Composition;
            if let Some(e) = &self.engine {
                e.set_performance(compile(&self.comp));
            }
        }
        let bpm = self.comp.tempo_map.points.first().map(|p| p.bpm).unwrap_or(120.0);
        if let Some(e) = &self.engine {
            e.seek_seconds(q.max(0.0) * 60.0 / bpm);
        }
    }

    /// While paused, keep the playhead on the edit cursor so Play resumes from
    /// the last click — switching to fragment scope (recompiling the clip)
    /// when needed. Clicks during playback are left alone.
    fn seek_fragment_to_cursor(&mut self) {
        let Some(e) = &self.engine else { return };
        if e.is_playing() {
            return;
        }
        if self.play_scope != PlayScope::Fragment {
            self.play_scope = PlayScope::Fragment;
            e.set_performance(compile_clip(&self.comp, self.clip));
        }
        let bpm = self.comp.tempo_map.points.first().map(|p| p.bpm).unwrap_or(120.0);
        e.seek_seconds(self.cursor.as_quarters_f64() * 60.0 / bpm);
    }

    /// Jump the playhead by `dir` bars (-1.0 / +1.0), snapped to >= 0.
    fn transport_skip(&mut self, dir: f64) {
        let Some(e) = &self.engine else { return };
        let bpm = self.comp.tempo_map.points.first().map(|p| p.bpm).unwrap_or(120.0);
        let cur_q = e.playhead_seconds() * bpm / 60.0;
        let bar_q = match self.play_scope {
            // Fragment: the clip's meter at the playhead. Composition: the
            // arranger ruler's fixed 4-beat bars.
            PlayScope::Fragment => self
                .comp
                .clips
                .get(&self.clip)
                .map(|c| {
                    let pos = MusicalTime::frac((cur_q * 5040.0).round() as i64, 5040);
                    MusicalDuration(c.meter_map.measure_len_at(pos.0)).as_quarters_f64()
                })
                .unwrap_or(4.0),
            PlayScope::Composition => 4.0,
        };
        let new_q = (cur_q + dir * bar_q).max(0.0);
        e.seek_seconds(new_q * 60.0 / bpm);
    }

    fn audition_for(&self, track_id: TrackId, voice_index: u8, pitch: Pitch) -> Option<AuditionNote> {
        let track = self.comp.tracks.get(&track_id)?;
        let channel = match &track.backing {
            TrackBacking::Single(cs) => cs.midi_channel,
            TrackBacking::Vpg(vpg) => vpg.members.get(voice_index as usize)?.channel.midi_channel,
        };
        let (bank, program) = self
            .comp
            .instruments
            .get(&track.instrument)
            .and_then(|i| i.articulations.get(&i.default_articulation).map(|a| (a.midi.bank, a.midi.program)))
            .unwrap_or((0, 0));
        Some(AuditionNote { channel, key: pitch.midi().clamp(0, 127) as u8, bank, program })
    }

    // ---- arranger ----

    fn arranger_canvas(&mut self, ui: &imgui::Ui) {
        self.arr_playhead_x = None;
        let tracks: Vec<TrackId> = self.comp.tracks.keys().copied().collect();
        let names: Vec<String> = self.comp.tracks.values().map(|t| t.name.clone()).collect();
        let (beat_px, lane_h, gutter) = (ARR_BEAT_PX * self.arr_h_spacing, ARR_LANE_H, ARR_GUTTER);
        let origin = ui.cursor_screen_pos();
        let gx = origin[0];
        let top = origin[1] + ARR_RULER_H;
        let lanes_h = names.len() as f32 * lane_h;

        let total_beats = self
            .comp
            .arrangement
            .placements
            .values()
            .filter_map(|pl| self.comp.clips.get(&pl.clip).map(|c| pl.start.as_quarters_f64() + c.length.as_quarters_f64()))
            .fold(16.0_f64, f64::max) as f32;
        let bars = (total_beats / 4.0).ceil() as i32 + 1;
        let content_w = gutter + (bars as f32 * 4.0) * beat_px;

        let grid = [0.5, 0.5, 0.56, 0.25];
        let lane_col = [0.6, 0.6, 0.66, 0.5];
        let txt = [0.85, 0.85, 0.9, 1.0];

        let dl = ui.get_window_draw_list();
        for b in 0..=bars {
            let x = gx + gutter + b as f32 * 4.0 * beat_px;
            dl.add_line([x, top], [x, top + lanes_h], grid).build();
            dl.add_text([x + 2.0, origin[1]], txt, format!("{}", b + 1));
        }
        for (i, name) in names.iter().enumerate() {
            let y = top + i as f32 * lane_h;
            dl.add_line([gx, y], [gx + content_w, y], lane_col).build();
            dl.add_text([gx + 2.0, y + lane_h * 0.3], txt, name);
        }
        dl.add_line([gx, top + lanes_h], [gx + content_w, top + lanes_h], lane_col).build();

        let nlanes = names.len();
        for (pid, pl) in &self.comp.arrangement.placements {
            let Some(clip) = self.comp.clips.get(&pl.clip) else { continue };
            let len_beats = clip.length.as_quarters_f64() as f32;
            let cidx = self.comp.clips.get_index_of(&pl.clip).unwrap_or(0);
            let color = self.palette.0[cidx % self.palette.0.len()];
            let drag = self.arr_drag.filter(|d| d.id == *pid);
            let dxoff = drag.map(|d| (d.cur[0] - d.press[0]) / beat_px).unwrap_or(0.0);
            let sb = pl.start.as_quarters_f64() as f32 + dxoff;
            let sel = self.arr_selection == Some(*pid);
            for bnd in &pl.bindings {
                let mut lane = match tracks.iter().position(|t| *t == bnd.track) {
                    Some(l) => l,
                    None => continue,
                };
                // vertical drag previews the grabbed segment on the hovered lane
                if let Some(d) = drag {
                    if d.part == bnd.part {
                        lane = (((d.cur[1] - top) / lane_h).floor() as i32).clamp(0, nlanes as i32 - 1) as usize;
                    }
                }
                let x0 = gx + gutter + sb * beat_px;
                let x1 = x0 + len_beats * beat_px;
                let y0 = top + lane as f32 * lane_h + 2.0;
                let y1 = top + (lane as f32 + 1.0) * lane_h - 2.0;
                let fill = [color[0], color[1], color[2], if sel { 0.55 } else { 0.32 }];
                dl.add_rect([x0, y0], [x1, y1], fill).filled(true).build();
                let border = if sel { [1.0, 0.95, 0.4, 1.0] } else { [color[0], color[1], color[2], 1.0] };
                dl.add_rect([x0, y0], [x1, y1], border).thickness(if sel { 2.0 } else { 1.0 }).build();
                let label = if bnd.transpose != 0 {
                    format!("{} {:+}", clip.name, bnd.transpose)
                } else {
                    clip.name.clone()
                };
                dl.add_text([x0 + 3.0, y0 + 2.0], [1.0, 1.0, 1.0, 1.0], label);
            }
        }

        if let Some(e) = &self.engine {
            let bpm = self.comp.tempo_map.points.first().map(|p| p.bpm).unwrap_or(120.0);
            let beats = e.playhead_seconds() * bpm / 60.0;
            let content_x = gutter + beats as f32 * beat_px;
            let x = gx + content_x;
            dl.add_line([x, top], [x, top + lanes_h], [0.9, 0.3, 0.3, 0.9]).thickness(1.5).build();
            self.arr_playhead_x = Some(content_x);
        }

        ui.invisible_button("arr_canvas", [content_w, ARR_RULER_H + lanes_h + 8.0]);

        // drop target: a clip dragged from the library is placed at the drop time
        if let Some(target) = ui.drag_drop_target() {
            if let Some(Ok(pod)) = target.accept_payload::<u64, _>("CLIP", imgui::DragDropFlags::empty()) {
                if pod.delivery {
                    let mx = ui.io().mouse_pos[0];
                    let beats = ((mx - gx - gutter) / beat_px).max(0.0) as f64;
                    let step = self.grid.as_quarters_f64();
                    let snapped = (beats / step).round() * step;
                    let start = MusicalTime::frac((snapped * 5040.0).round() as i64, 5040);
                    self.arr_place_clip_at(ClipId(pod.data), start);
                }
            }
        }

        let mp = ui.io().mouse_pos;
        if ui.is_item_activated() {
            if mp[1] < top {
                // Ruler click: place the composition playhead (grid-snapped).
                let beats = ((mp[0] - gx - gutter) / beat_px).max(0.0) as f64;
                let step = self.grid.as_quarters_f64();
                self.seek_composition_q((beats / step).round() * step);
            } else {
                match self.arr_hit(mp, gx, top, beat_px, &tracks) {
                    Some((pid, part)) => {
                        self.arr_selection = Some(pid);
                        let orig = self.comp.arrangement.placements.get(&pid).map(|p| p.start).unwrap_or(MusicalTime::ZERO);
                        self.arr_drag = Some(ArrDrag { id: pid, part, orig_start: orig, press: mp, cur: mp });
                    }
                    None => {
                        self.arr_selection = None;
                        self.arr_drag = None;
                    }
                }
            }
        }
        if ui.is_item_active() {
            if let Some(d) = &mut self.arr_drag {
                d.cur = mp;
            }
        }
        if ui.is_item_deactivated() {
            if let Some(d) = self.arr_drag.take() {
                let (dx, dy) = (d.cur[0] - d.press[0], d.cur[1] - d.press[1]);
                if dx.abs() > 3.0 || dy.abs() > 3.0 {
                    let step = self.grid.as_quarters_f64();
                    let snapped = ((dx / beat_px) as f64 / step).round() * step;
                    let new_q = (d.orig_start.as_quarters_f64() + snapped).max(0.0);
                    let new_start = MusicalTime::frac((new_q * 5040.0).round() as i64, 5040);
                    let start_changed = new_start != d.orig_start;

                    let lane = (((d.cur[1] - top) / ARR_LANE_H).floor() as i32).clamp(0, tracks.len() as i32 - 1) as usize;
                    let target_track = tracks.get(lane).copied();
                    let cur_track = self.binding_track(d.id, d.part);
                    let track_changed = target_track.is_some() && target_track != cur_track;

                    if start_changed || track_changed {
                        self.history.begin("arrange");
                        if start_changed {
                            self.history.execute(&mut self.comp, Box::new(SetPlacementStart { id: d.id, start: new_start }));
                        }
                        if let (true, Some(tt)) = (track_changed, target_track) {
                            self.history.execute(&mut self.comp, Box::new(SetBindingTrack { placement: d.id, part: d.part, track: tt }));
                        }
                        self.history.commit();
                        self.recompute();
                    }
                }
            }
        }

        // Right-click a placement: select it and open transpose/delete menu.
        if ui.is_item_clicked_with_button(imgui::MouseButton::Right) {
            if let Some((pid, _)) = self.arr_hit(mp, gx, top, beat_px, &tracks) {
                self.arr_selection = Some(pid);
                ui.open_popup("arrctx");
            }
        }
        ui.popup("arrctx", || {
            let Some(pid) = self.arr_selection else { return };
            let t = self
                .comp
                .arrangement
                .placements
                .get(&pid)
                .and_then(|p| p.bindings.first())
                .map(|b| b.transpose)
                .unwrap_or(0);
            ui.text(format!("transpose {t:+}"));
            for (label, delta) in [("-12", -12), ("-1", -1), ("+1", 1), ("+12", 12)] {
                ui.same_line();
                if ui.small_button(format!("{label}##t")) {
                    self.arr_transpose(delta);
                }
            }
            ui.separator();
            if ui.menu_item("Delete placement") {
                self.arr_delete_selected();
            }
        });
    }

    fn arr_hit(&self, mp: [f32; 2], gx: f32, top: f32, beat_px: f32, tracks: &[TrackId]) -> Option<(PlacementId, PartId)> {
        for (pid, pl) in &self.comp.arrangement.placements {
            let Some(clip) = self.comp.clips.get(&pl.clip) else { continue };
            let len_beats = clip.length.as_quarters_f64() as f32;
            let sb = pl.start.as_quarters_f64() as f32;
            for bnd in &pl.bindings {
                let Some(lane) = tracks.iter().position(|t| *t == bnd.track) else { continue };
                let x0 = gx + ARR_GUTTER + sb * beat_px;
                let x1 = x0 + len_beats * beat_px;
                let y0 = top + lane as f32 * ARR_LANE_H + 2.0;
                let y1 = top + (lane as f32 + 1.0) * ARR_LANE_H - 2.0;
                if mp[0] >= x0 && mp[0] <= x1 && mp[1] >= y0 && mp[1] <= y1 {
                    return Some((*pid, bnd.part));
                }
            }
        }
        None
    }

    fn binding_track(&self, id: PlacementId, part: PartId) -> Option<TrackId> {
        self.comp.arrangement.placements.get(&id)?.bindings.iter().find(|b| b.part == part).map(|b| b.track)
    }

    fn arr_transpose(&mut self, delta: i8) {
        let Some(pid) = self.arr_selection else { return };
        let parts: Vec<(PartId, i8)> = match self.comp.arrangement.placements.get(&pid) {
            Some(p) => p.bindings.iter().map(|b| (b.part, b.transpose)).collect(),
            None => return,
        };
        if parts.is_empty() {
            return;
        }
        self.history.begin("transpose placement");
        for (part, t) in parts {
            let nt = (t as i32 + delta as i32).clamp(-24, 24) as i8;
            self.history.execute(&mut self.comp, Box::new(SetBindingTranspose { placement: pid, part, transpose: nt }));
        }
        self.history.commit();
        self.recompute();
    }

    /// Place `clip_id` at the end of the arrangement with its default bindings.
    fn arr_add_placement(&mut self, clip_id: ClipId) {
        let bindings: Vec<PartBinding> = match self.comp.clips.get(&clip_id) {
            Some(clip) => clip
                .default_binding
                .iter()
                .map(|db| PartBinding { part: db.part, track: db.track, transpose: 0 })
                .collect(),
            None => return,
        };
        let start = self
            .comp
            .arrangement
            .placements
            .values()
            .filter_map(|pl| self.comp.clips.get(&pl.clip).map(|c| pl.start.0 + c.length.0))
            .max()
            .map(MusicalTime)
            .unwrap_or(MusicalTime::ZERO);
        let id: PlacementId = self.comp.ids.fresh();
        let at = self.comp.arrangement.placements.len();
        self.history.execute(&mut self.comp, Box::new(AddPlacement { id, at, value: Placement { clip: clip_id, start, bindings } }));
        self.arr_selection = Some(id);
        self.recompute();
    }

    fn arr_place_clip_at(&mut self, clip_id: ClipId, start: MusicalTime) {
        let bindings: Vec<PartBinding> = match self.comp.clips.get(&clip_id) {
            Some(clip) => clip
                .default_binding
                .iter()
                .map(|db| PartBinding { part: db.part, track: db.track, transpose: 0 })
                .collect(),
            None => return,
        };
        let id: PlacementId = self.comp.ids.fresh();
        let at = self.comp.arrangement.placements.len();
        self.history.execute(&mut self.comp, Box::new(AddPlacement { id, at, value: Placement { clip: clip_id, start, bindings } }));
        self.arr_selection = Some(id);
        self.recompute();
    }

    fn arr_delete_selected(&mut self) {
        if let Some(id) = self.arr_selection.take() {
            self.history.execute(&mut self.comp, Box::new(RemovePlacement { id }));
            self.recompute();
        }
    }
}

/// Default dock layout: editor center, arranger bottom, roster panels right.
fn build_default_layout(ds: imgui::Id, size: [f32; 2]) {
    Dock.dock_builder_remove_node(ds);
    Dock.dock_builder_add_node(ds, DockNodeFlags::DOCK_SPACE);
    Dock.dock_builder_set_node_size(ds, size);
    let (bottom, rest) = Dock.dock_builder_split_node(ds, imgui::Direction::Down, 0.30);
    let (right, editor) = Dock.dock_builder_split_node(rest, imgui::Direction::Right, 0.22);
    Dock.dock_builder_dock_window("Tracken", editor);
    Dock.dock_builder_dock_window("Arranger", bottom);
    Dock.dock_builder_dock_window("Tracks", right);
    Dock.dock_builder_dock_window("Instruments", right);
    Dock.dock_builder_dock_window("Text Event", right);
    Dock.dock_builder_finish(ds);
}

enum TransportAction {
    None,
    PlayPause,
    Stop,
    ToStart,
    Back,
    Forward,
}

/// An icon transport cluster: to-start / back a bar / play-pause toggle /
/// stop / forward a bar. The play button morphs into pause while `playing`;
/// stop always pauses in place.
fn transport_cluster(ui: &imgui::Ui, id: &str, what: &str, playing: bool) -> TransportAction {
    let mut action = TransportAction::None;
    let mut button = |icon: char, tag: &str, tip: &str, act: TransportAction| {
        if ui.button(format!("{icon}##{tag}{id}")) {
            action = act;
        }
        if ui.is_item_hovered() {
            ui.tooltip_text(tip);
        }
        ui.same_line();
    };
    button(fa::ICON_STEP_BACKWARD, "tostart", "Back to start", TransportAction::ToStart);
    button(fa::ICON_BACKWARD, "rev", "Back one bar", TransportAction::Back);
    let (play_icon, play_tip) = if playing {
        (fa::ICON_PAUSE, "Pause".to_string())
    } else {
        (fa::ICON_PLAY, format!("Play {what} (resumes from the playhead)"))
    };
    button(play_icon, "play", &play_tip, TransportAction::PlayPause);
    button(fa::ICON_STOP, "stop", "Stop (keeps position)", TransportAction::Stop);
    button(fa::ICON_FORWARD, "fwd", "Forward one bar", TransportAction::Forward);
    action
}

/// A button that renders in the accent (active) color while selected, so
/// mutually-exclusive choices read as a persistent toggle group.
fn selected_button(ui: &imgui::Ui, label: impl AsRef<str>, selected: bool) -> bool {
    let _tokens = selected.then(|| {
        let accent = ui.style_color(imgui::StyleColor::ButtonActive);
        (
            ui.push_style_color(imgui::StyleColor::Button, accent),
            ui.push_style_color(imgui::StyleColor::ButtonHovered, accent),
        )
    });
    ui.button(label)
}

/// An image button that renders in the accent (active) color while selected, so
/// mutually-exclusive choices read as a persistent toggle group.
fn selected_image_button(ui: &imgui::Ui, id: impl AsRef<str>, texture_id: imgui::TextureId, size: [f32; 2], selected: bool) -> bool {
    let _tokens = selected.then(|| {
        let accent = ui.style_color(imgui::StyleColor::ButtonActive);
        (
            ui.push_style_color(imgui::StyleColor::Button, accent),
            ui.push_style_color(imgui::StyleColor::ButtonHovered, accent),
        )
    });
    ui.image_button(id, texture_id, size)
}

/// A button tinted with `color`: dimmed when unselected, full/brightened when
/// selected. Text flips to dark on light fills so labels stay legible.
fn voice_button(ui: &imgui::Ui, label: impl AsRef<str>, color: [f32; 4], selected: bool, hidden: bool) -> bool {
    let scale = |f: f32| {
        let c = |x: f32| (x * f).min(1.0);
        [c(color[0]), c(color[1]), c(color[2]), 1.0]
    };
    let (base, hover, active) = if hidden {
        // Darkened to signal the voice is hidden from the notation.
        (scale(0.15), scale(0.24), scale(0.3))
    } else if selected {
        (scale(1.0), scale(1.2), scale(0.85))
    } else {
        (scale(0.42), scale(0.6), scale(0.8))
    };
    let lum = 0.299 * base[0] + 0.587 * base[1] + 0.114 * base[2];
    let text = if lum > 0.6 { [0.05, 0.05, 0.05, 1.0] } else { [0.92, 0.92, 0.95, 1.0] };
    let _tokens = (
        ui.push_style_color(imgui::StyleColor::Button, base),
        ui.push_style_color(imgui::StyleColor::ButtonHovered, hover),
        ui.push_style_color(imgui::StyleColor::ButtonActive, active),
        ui.push_style_color(imgui::StyleColor::Text, text),
    );
    ui.button(label)
}

/// True if a drag moved beyond a small click threshold.
fn drag_moved(start: [f32; 2], cur: [f32; 2]) -> bool {
    (start[0] - cur[0]).abs() > 3.0 || (start[1] - cur[1]).abs() > 3.0
}

/// Distance from point `p` to the segment `a`–`b`.
fn point_seg_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 1e-6 { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) };
    let (cx, cy) = (a[0] + t * dx, a[1] + t * dy);
    ((p[0] - cx).powi(2) + (p[1] - cy).powi(2)).sqrt()
}

/// Diatonic transpose by staff steps (keeps the accidental), so a dragged note
/// lands on the line/space under the cursor.
fn transpose_diatonic(p: Pitch, steps: i32) -> Pitch {
    let d = p.diatonic() + steps;
    let octave = d.div_euclid(7) as i8;
    let step = match d.rem_euclid(7) {
        0 => Step::C,
        1 => Step::D,
        2 => Step::E,
        3 => Step::F,
        4 => Step::G,
        5 => Step::A,
        _ => Step::B,
    };
    Pitch { step, alter: p.alter, octave, cents: p.cents }
}

/// A fresh, minimal project (one piano track + one empty clip) for File > New.
fn minimal_project(soundfont: &Path) -> Composition {
    let mut c = Composition::new();
    c.meta.title = "untitled".into();
    let backend: BackendId = c.ids.fresh();
    c.backends.insert(
        backend,
        Backend { name: "SoundFont".into(), kind: BackendKind::SoundFont { path: soundfont.to_path_buf() } },
    );

    let art: ArticulationId = c.ids.fresh();
    let mut arts = IndexMap::new();
    arts.insert(art, Articulation { name: "normal".into(), trigger: ArticulationTrigger::Default, midi: MidiArticulation { bank: 0, program: 0 } });
    let inst: InstrumentId = c.ids.fresh();
    c.instruments.insert(inst, Instrument { name: "Piano".into(), transpose: 0, default_articulation: art, articulations: arts });

    let track: TrackId = c.ids.fresh();
    c.tracks.insert(
        track,
        Track { name: "Piano".into(), instrument: inst, backing: TrackBacking::Single(ChannelSpec { backend, midi_channel: 0 }), state: Default::default(), color: None },
    );

    let part: PartId = c.ids.fresh();
    let voice: VoiceId = c.ids.fresh();
    let mut voices = IndexMap::new();
    voices.insert(voice, Voice::new(0));
    let staff = Staff { clef: Clef::Treble, voices, ..Default::default() };
    let mut parts = IndexMap::new();
    parts.insert(part, Part { name: "Piano".into(), kind: PartKind::Pitched, voice_count: 1, staff });
    let clip: ClipId = c.ids.fresh();
    c.clips.insert(
        clip,
        Clip { name: "Clip 1".into(), meter_map: MeterMap::default(), length: MusicalDuration::quarters(4), parts, default_binding: vec![DefaultBind { part, track }] },
    );

    let pl: PlacementId = c.ids.fresh();
    c.arrangement.placements.insert(pl, Placement { clip, start: MusicalTime::quarters(0), bindings: vec![PartBinding { part, track, transpose: 0 }] });
    c
}

fn mk_note(ids: &mut IdGen, onset: MusicalTime, dur: MusicalDuration, step: Step, alter: i8, oct: i8) -> Element {
    Element::Note(Note::single(ids.fresh(), onset, dur, Pitch::new(step, alter, oct)))
}

/// Demo with two staves: a Single-backed piano part (two voices) and a VPG-backed
/// chip part (two empty pulse voices) for exercising auto-assign / rejection.
fn build_demo(soundfont: &Path) -> Composition {
    let mut c = Composition::new();
    c.meta.title = "demo".into();

    let backend: BackendId = c.ids.fresh();
    c.backends.insert(
        backend,
        Backend { name: "SoundFont".into(), kind: BackendKind::SoundFont { path: soundfont.to_path_buf() } },
    );

    let mk_inst = |c: &mut Composition, name: &str, program: u8| -> InstrumentId {
        let art: ArticulationId = c.ids.fresh();
        let mut arts = IndexMap::new();
        arts.insert(
            art,
            Articulation {
                name: "normal".into(),
                trigger: ArticulationTrigger::Default,
                midi: MidiArticulation { bank: 0, program },
            },
        );
        let id: InstrumentId = c.ids.fresh();
        c.instruments.insert(id, Instrument { name: name.into(), transpose: 0, default_articulation: art, articulations: arts });
        id
    };

    let piano_inst = mk_inst(&mut c, "Piano", 0);
    let chip_inst = mk_inst(&mut c, "Chip", 80); // square lead

    let piano_track: TrackId = c.ids.fresh();
    c.tracks.insert(
        piano_track,
        Track {
            name: "Piano".into(),
            instrument: piano_inst,
            backing: TrackBacking::Single(ChannelSpec { backend, midi_channel: 0 }),
            state: Default::default(),
            color: None,
        },
    );

    let chip_track: TrackId = c.ids.fresh();
    c.tracks.insert(
        chip_track,
        Track {
            name: "Chip".into(),
            instrument: chip_inst,
            backing: TrackBacking::Vpg(VirtualPolyphonyGroup {
                members: vec![
                    VpgMember { channel: ChannelSpec { backend, midi_channel: 1 }, label: "Pulse 1".into(), color: Color::rgb(0.40, 0.60, 1.0), caps: Default::default() },
                    VpgMember { channel: ChannelSpec { backend, midi_channel: 2 }, label: "Pulse 2".into(), color: Color::rgb(1.0, 0.62, 0.20), caps: Default::default() },
                ],
            }),
            state: Default::default(),
            color: None,
        },
    );

    let q = MusicalDuration::quarters(1);
    let e = MusicalDuration::frac(1, 2);
    let h = MusicalDuration::quarters(2);

    // Piano part: two voices.
    let mut v0 = Voice::new(0);
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(0), q, Step::C, 0, 5));
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(1), e, Step::D, 0, 5));
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::frac(3, 2), e, Step::E, 0, 5));
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(2), q, Step::F, 1, 5));
    v0.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(3), q, Step::G, 0, 5));
    let mut v1 = Voice::new(1);
    v1.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(0), h, Step::C, 0, 4));
    v1.elements.push(mk_note(&mut c.ids, MusicalTime::quarters(2), h, Step::E, 0, 4));

    let mut piano_voices = IndexMap::new();
    let (pv0, pv1) = (c.ids.fresh::<VoiceId>(), c.ids.fresh::<VoiceId>());
    piano_voices.insert(pv0, v0);
    piano_voices.insert(pv1, v1);
    let piano_part: PartId = c.ids.fresh();

    // Chip part: two empty voices, one per VPG member.
    let mut chip_voices = IndexMap::new();
    let (cv0, cv1) = (c.ids.fresh::<VoiceId>(), c.ids.fresh::<VoiceId>());
    chip_voices.insert(cv0, Voice::new(0));
    chip_voices.insert(cv1, Voice::new(1));
    let chip_part: PartId = c.ids.fresh();

    let mut parts = IndexMap::new();
    parts.insert(piano_part, Part { name: "Piano".into(), kind: PartKind::Pitched, voice_count: 2, staff: Staff { clef: Clef::Treble, voices: piano_voices, ..Default::default() } });
    parts.insert(chip_part, Part { name: "Chip".into(), kind: PartKind::Pitched, voice_count: 2, staff: Staff { clef: Clef::Treble, voices: chip_voices, ..Default::default() } });

    let clip: ClipId = c.ids.fresh();
    c.clips.insert(
        clip,
        Clip {
            name: "demo".into(),
            meter_map: MeterMap::default(),
            length: MusicalDuration::quarters(4),
            parts,
            default_binding: vec![
                DefaultBind { part: piano_part, track: piano_track },
                DefaultBind { part: chip_part, track: chip_track },
            ],
        },
    );

    let bindings = || {
        vec![
            PartBinding { part: piano_part, track: piano_track, transpose: 0 },
            PartBinding { part: chip_part, track: chip_track, transpose: 0 },
        ]
    };
    let pl: PlacementId = c.ids.fresh();
    c.arrangement.placements.insert(pl, Placement { clip, start: MusicalTime::quarters(0), bindings: bindings() });
    let pl2: PlacementId = c.ids.fresh();
    c.arrangement.placements.insert(pl2, Placement { clip, start: MusicalTime::quarters(6), bindings: bindings() });

    c
}
