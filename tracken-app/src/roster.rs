//! Track roster + instrument editor panels (Phase 4).
//!
//! Both panels edit whole entities through the `SetTrack` / `SetInstrument`
//! commands: each committed widget change clones the entity, mutates the copy,
//! and executes one command (one undo step). Text fields commit on
//! focus-loss/Enter (`is_item_deactivated_after_edit`), matching the clip-rename
//! pattern; sliders and colors commit on release.

use imgui::Ui;
use indexmap::IndexMap;
use tracken_core::command::{
    AddInstrument, AddTrack, RemoveInstrument, RemoveTrack, SetBackend, SetInstrument, SetTrack,
};
use tracken_core::*;

use super::App;
use crate::notation::VoicePalette;

impl App {
    // ---- shared plumbing ----

    pub(super) fn exec_set_track(&mut self, id: TrackId, value: Track) {
        self.history.execute(&mut self.comp, Box::new(SetTrack { id, value }));
        self.recompute();
    }

    /// A color swatch that opens a shared picker popup (free-form HSV over a row
    /// of the default-palette presets). Returns a newly committed rgb — from the
    /// picker on release, or a preset click — else `None`. `key` selects this
    /// widget's slot in the cross-frame edit buffer (a VPG member index, or
    /// `usize::MAX` for a track-level color) so a live drag doesn't snap back.
    pub(super) fn color_swatch(
        &mut self,
        ui: &Ui,
        tid: TrackId,
        id: &str,
        key: usize,
        current: [f32; 3],
    ) -> Option<[f32; 3]> {
        if ui.color_button(format!("##sw_{id}"), [current[0], current[1], current[2], 1.0]) {
            ui.open_popup(id);
        }
        let mut out = None;
        if let Some(_pop) = ui.begin_popup(id) {
            // resume an in-progress drag; else start from the current color
            let mut col = match self.color_edit {
                Some((t, k, buf)) if t == tid && k == key => buf,
                _ => current,
            };
            // buffer while dragging, commit on release
            ui.color_picker3_config(format!("##pick_{id}"), &mut col).build();
            if ui.is_item_active() {
                self.color_edit = Some((tid, key, col));
            } else if ui.is_item_deactivated_after_edit() {
                out = Some(col);
                self.color_edit = None;
            }
            ui.separator();
            // preset swatches (the default Hue Circle palette)
            for (pi, c) in VoicePalette::default_palette().0.iter().enumerate() {
                if pi % 10 != 0 {
                    ui.same_line();
                }
                if ui.color_button(format!("##pal_{id}_{pi}"), *c) {
                    out = Some([c[0], c[1], c[2]]);
                    self.color_edit = None;
                    ui.close_current_popup();
                }
            }
        } else if matches!(self.color_edit, Some((t, k, _)) if t == tid && k == key) {
            // popup closed without committing; drop the stale buffer
            self.color_edit = None;
        }
        out
    }

    fn exec_set_instrument(&mut self, id: InstrumentId, value: Instrument) {
        self.history.execute(&mut self.comp, Box::new(SetInstrument { id, value }));
        self.recompute();
    }

    /// The lowest MIDI channel (0-15) no `ChannelSpec` uses yet (else 0).
    fn next_free_channel(&self) -> u8 {
        let used: Vec<u8> = self
            .comp
            .tracks
            .values()
            .flat_map(|t| match &t.backing {
                TrackBacking::Single(cs) => vec![cs.midi_channel],
                TrackBacking::Vpg(v) => v.members.iter().map(|m| m.channel.midi_channel).collect(),
            })
            .collect();
        (0..16u8).filter(|c| *c != 9).find(|c| !used.contains(c)).unwrap_or(0)
    }

    fn first_backend(&self) -> BackendId {
        self.comp.backends.keys().next().copied().unwrap_or(BackendId(0))
    }

    /// A default single-articulation instrument ("normal", program 0).
    fn default_instrument(&mut self, name: &str) -> Instrument {
        let art: ArticulationId = self.comp.ids.fresh();
        let mut arts = IndexMap::new();
        arts.insert(
            art,
            Articulation {
                name: "normal".into(),
                trigger: ArticulationTrigger::Default,
                midi: MidiArticulation { bank: 0, program: 0 },
            },
        );
        Instrument { name: name.into(), transpose: 0, default_articulation: art, articulations: arts }
    }

    // ---- tracks panel ----

    pub(super) fn tracks_panel(&mut self, ui: &Ui) {
        ui.window("Tracks").build(|| {
                if ui.button("Add##track") {
                    self.add_track();
                }
                ui.same_line();
                if ui.button("Add Drums##track") {
                    self.add_percussion_track();
                }
                ui.same_line();
                if ui.button("Delete##track") {
                    self.delete_selected_track();
                }
                ui.separator();

                let tracks: Vec<(TrackId, String)> =
                    self.comp.tracks.iter().map(|(id, t)| (*id, t.name.clone())).collect();
                for (id, name) in tracks {
                    let sel = self.sel_track == Some(id);
                    if ui.selectable_config(format!("{name}##trk{}", id.0)).selected(sel).build() {
                        self.sel_track = Some(id);
                    }
                }
                ui.separator();

                let Some(tid) = self.sel_track else {
                    ui.text_disabled("select a track");
                    return;
                };
                let Some(track) = self.comp.tracks.get(&tid).cloned() else { return };
                self.track_editor(ui, tid, track);
            });
    }

    fn track_editor(&mut self, ui: &Ui, tid: TrackId, track: Track) {
        // name
        let mut name = track.name.clone();
        ui.set_next_item_width(140.0);
        ui.input_text("Name##trk", &mut name).build();
        if ui.is_item_deactivated_after_edit() && !name.trim().is_empty() {
            let mut t = track.clone();
            t.name = name.trim().to_string();
            self.exec_set_track(tid, t);
        }

        // instrument
        let cur_inst = self
            .comp
            .instruments
            .get(&track.instrument)
            .map(|i| i.name.clone())
            .unwrap_or_else(|| "(none)".into());
        let insts: Vec<(InstrumentId, String)> =
            self.comp.instruments.iter().map(|(id, i)| (*id, i.name.clone())).collect();
        ui.set_next_item_width(140.0);
        if let Some(_cb) = ui.begin_combo("Instrument", &cur_inst) {
            for (iid, iname) in insts {
                if ui.selectable_config(format!("{iname}##inst{}", iid.0)).selected(iid == track.instrument).build()
                {
                    let mut t = track.clone();
                    t.instrument = iid;
                    self.exec_set_track(tid, t);
                }
            }
        }

        // mute / solo / gain
        let mut muted = track.state.muted;
        if ui.checkbox("Mute", &mut muted) {
            let mut t = track.clone();
            t.state.muted = muted;
            self.exec_set_track(tid, t);
        }
        ui.same_line();
        let mut soloed = track.state.soloed;
        if ui.checkbox("Solo", &mut soloed) {
            let mut t = track.clone();
            t.state.soloed = soloed;
            self.exec_set_track(tid, t);
        }
        let mut gain = track.state.gain;
        ui.set_next_item_width(140.0);
        ui.slider("Gain", 0.0, 2.0, &mut gain);
        if ui.is_item_deactivated_after_edit() {
            let mut t = track.clone();
            t.state.gain = gain;
            self.exec_set_track(tid, t);
        }
        ui.separator();

        // backing: Single channel vs VPG member pool
        let is_vpg = matches!(track.backing, TrackBacking::Vpg(_));
        if ui.radio_button_bool("Single", !is_vpg) && is_vpg {
            // to Single: keep the first member's channel
            let cs = match &track.backing {
                TrackBacking::Vpg(v) => v.members.first().map(|m| m.channel),
                TrackBacking::Single(cs) => Some(*cs),
            }
            .unwrap_or(ChannelSpec { backend: self.first_backend(), midi_channel: self.next_free_channel() });
            let mut t = track.clone();
            t.backing = TrackBacking::Single(cs);
            self.exec_set_track(tid, t);
            return;
        }
        ui.same_line();
        if ui.radio_button_bool("VPG", is_vpg) && !is_vpg {
            // to VPG: the single channel becomes member/voice 0
            let cs = match &track.backing {
                TrackBacking::Single(cs) => *cs,
                TrackBacking::Vpg(_) => unreachable!("!is_vpg"),
            };
            let mut t = track.clone();
            t.backing = TrackBacking::Vpg(VirtualPolyphonyGroup {
                members: vec![VpgMember {
                    channel: cs,
                    label: "Voice 1".into(),
                    color: member_color(0),
                    caps: Default::default(),
                }],
            });
            self.exec_set_track(tid, t);
            return;
        }

        match &track.backing {
            TrackBacking::Single(cs) => {
                let mut ch = cs.midi_channel as i32;
                ui.set_next_item_width(100.0);
                ui.input_int("Channel", &mut ch).build();
                if ui.is_item_deactivated_after_edit() {
                    let mut t = track.clone();
                    t.backing = TrackBacking::Single(ChannelSpec {
                        backend: cs.backend,
                        midi_channel: ch.clamp(0, 15) as u8,
                    });
                    self.exec_set_track(tid, t);
                }

                // notation color (None = default palette; shown as its voice-0 hue)
                ui.text("Color:");
                ui.same_line();
                let effective = track.color.unwrap_or_else(|| {
                    let c = VoicePalette::default_palette().0[0];
                    Color::rgb(c[0], c[1], c[2])
                });
                let cur = [effective.r, effective.g, effective.b];
                if let Some(rgb) = self.color_swatch(ui, tid, "trackcolpop", usize::MAX, cur) {
                    let mut t = track.clone();
                    t.color = Some(Color::rgb(rgb[0], rgb[1], rgb[2]));
                    self.exec_set_track(tid, t);
                }
                if track.color.is_some() {
                    ui.same_line();
                    if ui.small_button("Reset##trackcol") {
                        let mut t = track.clone();
                        t.color = None;
                        self.exec_set_track(tid, t);
                    }
                }
            }
            TrackBacking::Vpg(vpg) => {
                ui.text_disabled("members (voice = color = channel):");
                for (i, m) in vpg.members.iter().enumerate() {
                    // color swatch → picker popup (member = voice = color)
                    let stored = [m.color.r, m.color.g, m.color.b];
                    if let Some(rgb) = self.color_swatch(ui, tid, &format!("colorpop{i}"), i, stored) {
                        let mut t = track.clone();
                        if let TrackBacking::Vpg(v) = &mut t.backing {
                            v.members[i].color = Color::rgb(rgb[0], rgb[1], rgb[2]);
                        }
                        self.exec_set_track(tid, t);
                    }
                    ui.same_line();
                    let mut label = m.label.clone();
                    ui.set_next_item_width(80.0);
                    ui.input_text(format!("##lbl{i}"), &mut label).build();
                    if ui.is_item_deactivated_after_edit() {
                        let mut t = track.clone();
                        if let TrackBacking::Vpg(v) = &mut t.backing {
                            v.members[i].label = label.trim().to_string();
                        }
                        self.exec_set_track(tid, t);
                    }
                    ui.same_line();
                    let mut ch = m.channel.midi_channel as i32;
                    ui.set_next_item_width(100.0);
                    ui.input_int(format!("##ch{i}"), &mut ch).build();
                    if ui.is_item_deactivated_after_edit() {
                        let mut t = track.clone();
                        if let TrackBacking::Vpg(v) = &mut t.backing {
                            v.members[i].channel.midi_channel = ch.clamp(0, 15) as u8;
                        }
                        self.exec_set_track(tid, t);
                    }
                    if vpg.members.len() > 1 {
                        ui.same_line();
                        if ui.small_button(format!("x##mem{i}")) {
                            let mut t = track.clone();
                            if let TrackBacking::Vpg(v) = &mut t.backing {
                                v.members.remove(i);
                            }
                            self.exec_set_track(tid, t);
                            return; // indices shifted; redraw next frame
                        }
                    }
                }
                if ui.button("Add member") {
                    let idx = vpg.members.len();
                    let mut t = track.clone();
                    if let TrackBacking::Vpg(v) = &mut t.backing {
                        v.members.push(VpgMember {
                            channel: ChannelSpec {
                                backend: self.first_backend(),
                                midi_channel: self.next_free_channel(),
                            },
                            label: format!("Voice {}", idx + 1),
                            color: member_color(idx),
                            caps: Default::default(),
                        });
                    }
                    self.exec_set_track(tid, t);
                }
            }
        }
    }

    fn add_track(&mut self) {
        self.history.begin("add track");
        let id = self.add_track_inner();
        self.history.commit();
        self.sel_track = Some(id);
        self.recompute();
    }

    fn add_percussion_track(&mut self) {
        self.history.begin("add percussion track");
        let id = self.add_percussion_track_inner();
        self.history.commit();
        self.sel_track = Some(id);
        self.recompute();
    }

    fn drum_kit_instrument(&mut self) -> InstrumentId {
        if let Some((&id, _)) = self.comp.instruments.iter().find(|(_, inst)| inst.name == "Drum Kit") {
            id
        } else {
            let art: ArticulationId = self.comp.ids.fresh();
            let mut arts = IndexMap::new();
            arts.insert(
                art,
                Articulation {
                    name: "kit".into(),
                    trigger: ArticulationTrigger::Default,
                    // bank 0 on purpose: rustysynth adds +128 itself on channel 9.
                    midi: MidiArticulation { bank: 0, program: 0 },
                },
            );
            let value = Instrument {
                name: "Drum Kit".into(),
                transpose: 0,
                default_articulation: art,
                articulations: arts,
            };
            let id: InstrumentId = self.comp.ids.fresh();
            let at = self.comp.instruments.len();
            self.history.execute(&mut self.comp, Box::new(AddInstrument { id, at, value }));
            id
        }
    }

    pub(super) fn add_percussion_track_inner(&mut self) -> TrackId {
        let inst = self.drum_kit_instrument();
        let value = Track {
            name: "Drums".into(),
            instrument: inst,
            backing: TrackBacking::Single(ChannelSpec {
                backend: self.first_backend(),
                midi_channel: 9,
            }),
            state: Default::default(),
            color: None,
        };
        let id: TrackId = self.comp.ids.fresh();
        let at = self.comp.tracks.len();
        self.history.execute(&mut self.comp, Box::new(AddTrack { id, at, value }));
        id
    }

    /// Create a default track (and an instrument if the roster is empty) inside
    /// the caller's open transaction; returns the new track's id.
    pub(super) fn add_track_inner(&mut self) -> TrackId {
        // a track needs an instrument; create one if the roster is empty
        let inst = match self.comp.instruments.keys().next().copied() {
            Some(i) => i,
            None => {
                let value = self.default_instrument("Instrument 1");
                let id: InstrumentId = self.comp.ids.fresh();
                let at = self.comp.instruments.len();
                self.history.execute(&mut self.comp, Box::new(AddInstrument { id, at, value }));
                id
            }
        };
        let value = Track {
            name: format!("Track {}", self.comp.tracks.len() + 1),
            instrument: inst,
            backing: TrackBacking::Single(ChannelSpec {
                backend: self.first_backend(),
                midi_channel: self.next_free_channel(),
            }),
            state: Default::default(),
            color: None,
        };
        let id: TrackId = self.comp.ids.fresh();
        let at = self.comp.tracks.len();
        self.history.execute(&mut self.comp, Box::new(AddTrack { id, at, value }));
        id
    }

    fn delete_selected_track(&mut self) {
        let Some(tid) = self.sel_track else { return };
        if self.comp.tracks.len() <= 1 {
            self.status = "can't delete the last track".into();
            return;
        }
        // placements/default-bindings that pointed here dangle harmlessly
        // (compile skips them), but tell the user something changed.
        self.history.execute(&mut self.comp, Box::new(RemoveTrack { id: tid }));
        self.sel_track = self.comp.tracks.keys().next().copied();
        self.status = "track removed (its clip bindings are now silent)".into();
        self.recompute();
    }

    // ---- instruments panel ----

    pub(super) fn instruments_panel(&mut self, ui: &Ui) {
        ui.window("Instruments").build(|| {
                if ui.button("Add##inst") {
                    self.add_instrument();
                }
                ui.same_line();
                if ui.button("Delete##inst") {
                    self.delete_selected_instrument();
                }
                ui.separator();

                let insts: Vec<(InstrumentId, String)> =
                    self.comp.instruments.iter().map(|(id, i)| (*id, i.name.clone())).collect();
                for (id, name) in insts {
                    let sel = self.sel_inst == Some(id);
                    if ui.selectable_config(format!("{name}##ins{}", id.0)).selected(sel).build() {
                        self.sel_inst = Some(id);
                    }
                }
                ui.separator();

                let Some(iid) = self.sel_inst else {
                    ui.text_disabled("select an instrument");
                    return;
                };
                let Some(inst) = self.comp.instruments.get(&iid).cloned() else { return };
                self.instrument_editor(ui, iid, inst);
            });
    }

    fn instrument_editor(&mut self, ui: &Ui, iid: InstrumentId, inst: Instrument) {
        let mut name = inst.name.clone();
        ui.set_next_item_width(140.0);
        ui.input_text("Name##inst", &mut name).build();
        if ui.is_item_deactivated_after_edit() && !name.trim().is_empty() {
            let mut v = inst.clone();
            v.name = name.trim().to_string();
            self.exec_set_instrument(iid, v);
        }

        let mut transpose = inst.transpose as i32;
        ui.set_next_item_width(140.0);
        ui.input_int("Transpose##inst", &mut transpose).build();
        if ui.is_item_hovered() {
            ui.tooltip_text("sounding offset from notation, in semitones (e.g. -12 = sounds an octave lower); playback only, notation is unchanged");
        }
        if ui.is_item_deactivated_after_edit() {
            let t = transpose.clamp(-48, 48) as i8;
            if t != inst.transpose {
                let mut v = inst.clone();
                v.transpose = t;
                self.exec_set_instrument(iid, v);
            }
        }

        ui.text_disabled("articulations (o = default; text triggers it from the staff):");
        let arts: Vec<(ArticulationId, Articulation)> =
            inst.articulations.iter().map(|(id, a)| (*id, a.clone())).collect();
        for (aid, art) in &arts {
            // default-articulation radio
            if ui.radio_button_bool(format!("##def{}", aid.0), inst.default_articulation == *aid)
                && inst.default_articulation != *aid
            {
                let mut v = inst.clone();
                v.default_articulation = *aid;
                self.exec_set_instrument(iid, v);
            }

            // name
            ui.same_line();
            let mut aname = art.name.clone();
            ui.set_next_item_width(80.0);
            ui.input_text(format!("##an{}", aid.0), &mut aname).build();
            if ui.is_item_deactivated_after_edit() && !aname.trim().is_empty() {
                let mut v = inst.clone();
                v.articulations[aid].name = aname.trim().to_string();
                self.exec_set_instrument(iid, v);
            }

            // technique-text trigger (empty = default trigger)
            ui.same_line();
            let mut text = match &art.trigger {
                ArticulationTrigger::TechniqueText(s) => s.clone(),
                ArticulationTrigger::Default => String::new(),
            };
            ui.set_next_item_width(70.0);
            ui.input_text(format!("##tt{}", aid.0), &mut text).build();
            if ui.is_item_hovered() {
                ui.tooltip_text("technique text (e.g. \"pizz.\"); empty = default");
            }
            if ui.is_item_deactivated_after_edit() {
                let mut v = inst.clone();
                v.articulations[aid].trigger = if text.trim().is_empty() {
                    ArticulationTrigger::Default
                } else {
                    ArticulationTrigger::TechniqueText(text.trim().to_string())
                };
                self.exec_set_instrument(iid, v);
            }

            // program picker (SoundFont presets; falls back to raw ints)
            ui.same_line();
            ui.set_next_item_width(150.0);
            if self.presets.is_empty() {
                let mut bp = [art.midi.bank as i32, art.midi.program as i32];
                ui.input_int2(format!("##bp{}", aid.0), &mut bp).build();
                if ui.is_item_deactivated_after_edit() {
                    let mut v = inst.clone();
                    v.articulations[aid].midi =
                        MidiArticulation { bank: bp[0].clamp(0, 16383) as u16, program: bp[1].clamp(0, 127) as u8 };
                    self.exec_set_instrument(iid, v);
                }
            } else {
                let cur = self
                    .presets
                    .iter()
                    .find(|p| p.bank == art.midi.bank && p.program == art.midi.program)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| format!("{}:{}", art.midi.bank, art.midi.program));
                if let Some(_cb) = ui.begin_combo(format!("##pre{}", aid.0), &cur) {
                    let presets = self.presets.clone();
                    for p in &presets {
                        let sel = p.bank == art.midi.bank && p.program == art.midi.program;
                        let label = format!("{:03}:{:03} {}##p{}", p.bank, p.program, p.name, aid.0);
                        if ui.selectable_config(label).selected(sel).build() {
                            let mut v = inst.clone();
                            // When the selected preset has bank == 128, we store bank 0 in the
                            // composition because rustysynth automatically adds 128 internally
                            // for channel 9, so storing bank 0 results in the correct kit bank.
                            let target_bank = if p.bank == 128 { 0 } else { p.bank };
                            v.articulations[aid].midi = MidiArticulation { bank: target_bank, program: p.program };
                            self.exec_set_instrument(iid, v);
                        }
                    }
                }
            }

            if arts.len() > 1 {
                ui.same_line();
                if ui.small_button(format!("x##art{}", aid.0)) {
                    let mut v = inst.clone();
                    v.articulations.shift_remove(aid);
                    if v.default_articulation == *aid {
                        // the default must always exist
                        v.default_articulation = *v.articulations.keys().next().unwrap();
                    }
                    self.exec_set_instrument(iid, v);
                    return; // rows shifted; redraw next frame
                }
            }
        }

        if ui.button("Add articulation") {
            let aid: ArticulationId = self.comp.ids.fresh();
            let mut v = inst.clone();
            v.articulations.insert(
                aid,
                Articulation {
                    name: format!("art {}", v.articulations.len() + 1),
                    trigger: ArticulationTrigger::Default,
                    midi: MidiArticulation { bank: 0, program: 0 },
                },
            );
            self.exec_set_instrument(iid, v);
        }
    }

    fn add_instrument(&mut self) {
        let value = self.default_instrument(&format!("Instrument {}", self.comp.instruments.len() + 1));
        let id: InstrumentId = self.comp.ids.fresh();
        let at = self.comp.instruments.len();
        self.history.execute(&mut self.comp, Box::new(AddInstrument { id, at, value }));
        self.sel_inst = Some(id);
        self.recompute();
    }

    fn delete_selected_instrument(&mut self) {
        let Some(iid) = self.sel_inst else { return };
        if self.comp.instruments.len() <= 1 {
            self.status = "can't delete the last instrument".into();
            return;
        }
        if self.comp.tracks.values().any(|t| t.instrument == iid) {
            self.status = "instrument is in use by a track".into();
            return;
        }
        self.history.execute(&mut self.comp, Box::new(RemoveInstrument { id: iid }));
        self.sel_inst = self.comp.instruments.keys().next().copied();
        self.recompute();
    }

    // ---- SoundFont picker (File menu) ----

    pub(super) fn pick_soundfont(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("SoundFont", &["sf2"]).pick_file() else {
            return;
        };
        match self.comp.backends.iter().next().map(|(id, b)| (*id, b.name.clone())) {
            Some((id, name)) => {
                let value = Backend { name, kind: BackendKind::SoundFont { path } };
                self.history.execute(&mut self.comp, Box::new(SetBackend { id, value }));
            }
            None => {
                // legacy file with no backend entry: create one (not undoable-free,
                // but keeps the composition self-describing from here on)
                let id: BackendId = self.comp.ids.fresh();
                self.comp
                    .backends
                    .insert(id, Backend { name: "SoundFont".into(), kind: BackendKind::SoundFont { path } });
            }
        }
        self.rebuild_engine();
    }

    /// Per-part notation palettes: VPG-backed parts use their member colors
    /// (color = voice = member channel); others use the default palette.
    pub(super) fn part_palettes(&self) -> Vec<VoicePalette> {
        let Some(clip) = self.comp.clips.get(&self.clip) else {
            return vec![VoicePalette::default_palette()];
        };
        clip.parts
            .keys()
            .map(|pid| {
                let track = clip
                    .default_binding
                    .iter()
                    .find(|db| db.part == *pid)
                    .and_then(|db| self.comp.tracks.get(&db.track));
                match track {
                    Some(Track { backing: TrackBacking::Vpg(v), .. }) if !v.members.is_empty() => {
                        VoicePalette(
                            v.members.iter().map(|m| [m.color.r, m.color.g, m.color.b, m.color.a]).collect(),
                        )
                    }
                    // non-VPG track with an explicit color: paint every voice with it
                    Some(Track { color: Some(c), .. }) => VoicePalette(vec![[c.r, c.g, c.b, c.a]]),
                    _ => VoicePalette::default_palette(),
                }
            })
            .collect()
    }
}

/// Default color for VPG member `i` (the notation default palette, cycled).
fn member_color(i: usize) -> Color {
    let p = VoicePalette::default_palette();
    let c = p.0[i % p.0.len()];
    Color::rgb(c[0], c[1], c[2])
}
