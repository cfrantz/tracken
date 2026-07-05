//! The DAW-style editor body: a tab bar of open fragments, and per-part rows
//! with a fixed control gutter on the left and the notation canvas on the
//! right (two child windows with synced vertical scroll).

use imgui::Ui;
use indexmap::IndexMap;
use tracken_core::command::{
    AddClip, AddPart, RemovePart, RemovePartBinding, RenameClip, SetClipLength, SetDefaultBind,
    SetMeterMap, RemoveStaffEvent,
};
use tracken_core::layout::{STAFF_GAP, STAFF_HEIGHT, measure_starts};
use tracken_core::*;

use super::{key_choices, key_name, selected_button, App, METER_PRESETS};
use crate::font_awesome_5 as fa;

const CLEFS: [(&str, Clef); 5] = [
    ("Treble", Clef::Treble),
    ("Bass", Clef::Bass),
    ("Alto", Clef::Alto),
    ("Tenor", Clef::Tenor),
    ("Percussion", Clef::Percussion),
];

/// Width of the track-control gutter left of the notation canvas.
const GUTTER_W: f32 = 180.0;

impl App {
    // ---- fragment tab bar ----

    pub(super) fn fragment_tabs(&mut self, ui: &Ui) {
        let Some(_tb) = ui.tab_bar_with_flags(
            "##frags",
            imgui::TabBarFlags::REORDERABLE
                | imgui::TabBarFlags::AUTO_SELECT_NEW_TABS
                | imgui::TabBarFlags::FITTING_POLICY_SCROLL,
        ) else {
            return;
        };

        // While a programmatic switch is in flight (SET_SELECTED lands this
        // frame), the previous tab still reports selected for one frame; the
        // reverse-sync below must not treat that as a user click and revert.
        let switching = self.pending_tab.is_some();
        for id in self.open_clips.clone() {
            let Some(name) = self.comp.clips.get(&id).map(|c| c.name.clone()) else { continue };
            let mut open = true;
            let mut flags = imgui::TabItemFlags::empty();
            if self.pending_tab == Some(id) {
                flags |= imgui::TabItemFlags::SET_SELECTED;
                self.pending_tab = None;
            }
            // ### keeps the tab's identity stable across renames. Dropping the
            // token immediately keeps the popup ids below outside the tab's id
            // scope regardless of which tab is selected.
            let selected = ui
                .tab_item_with_flags(format!("{name}###frag{}", id.0), Some(&mut open), flags)
                .is_some();
            if ui.is_item_clicked_with_button(imgui::MouseButton::Right) {
                self.rename_buf = name.clone();
                ui.open_popup(format!("fragctx{}", id.0));
            }
            if selected && self.clip != id && !switching {
                self.select_clip(id);
            }
            self.fragment_context_menu(ui, id);
            if !open {
                // closing a tab only hides the fragment; the clip stays in the file
                self.open_clips.retain(|c| *c != id);
                if self.clip == id {
                    if let Some(next) = self.open_clips.first().copied() {
                        self.select_clip(next);
                    }
                }
            }
        }

        if crate::docking::tab_item_button("+##fragnew", imgui::TabItemFlags::TRAILING) {
            ui.open_popup("fragnew");
        }
        ui.popup("fragnew", || {
            if ui.menu_item("New fragment") {
                self.new_clip();
            }
            let closed: Vec<(ClipId, String)> = self
                .comp
                .clips
                .iter()
                .filter(|(id, _)| !self.open_clips.contains(id))
                .map(|(id, c)| (*id, c.name.clone()))
                .collect();
            if !closed.is_empty() {
                ui.separator();
                for (id, name) in closed {
                    if ui.menu_item(format!("{name}##reopen{}", id.0)) {
                        self.select_clip(id);
                    }
                }
            }
        });
    }

    fn fragment_context_menu(&mut self, ui: &Ui, id: ClipId) {
        ui.popup(format!("fragctx{}", id.0), || {
            ui.set_next_item_width(160.0);
            let _ = ui.input_text(format!("##ren{}", id.0), &mut self.rename_buf).build();
            if ui.is_item_deactivated_after_edit() {
                let name = self.rename_buf.trim().to_string();
                if !name.is_empty() {
                    self.history.execute(&mut self.comp, Box::new(RenameClip { id, name }));
                }
            }
            ui.separator();
            if ui.menu_item("Duplicate") {
                self.duplicate_clip(id);
            }
            if ui.menu_item("Place in arranger") {
                self.arr_add_placement(id);
            }
            ui.menu("Meter", || {
                for (num, den) in METER_PRESETS {
                    if ui.menu_item(format!("{num}/{den}")) {
                        self.set_meter_at(id, MusicalTime::ZERO, num, den);
                    }
                }
                if ui.menu_item("Custom...") {
                    self.pending_popup = Some(format!("custom_meter_frag_{}", id.0));
                }
            });
            if ui.menu_item("Delete") {
                self.delete_clip(id);
            }
        });
        self.custom_meter_popup(ui, &format!("custom_meter_frag_{}", id.0), id, MusicalTime::ZERO);
    }

    /// Deep-copy a clip (fresh part/voice/note ids) and select the copy.
    fn duplicate_clip(&mut self, src: ClipId) {
        let Some(orig) = self.comp.clips.get(&src) else { return };
        let mut clip = orig.clone();
        clip.name = format!("{} copy", orig.name);
        let mut part_map: std::collections::HashMap<PartId, PartId> = Default::default();
        let mut parts = IndexMap::new();
        for (old_pid, mut part) in std::mem::take(&mut clip.parts) {
            let pid: PartId = self.comp.ids.fresh();
            part_map.insert(old_pid, pid);
            let mut voices = IndexMap::new();
            for (_, mut voice) in std::mem::take(&mut part.staff.voices) {
                for el in &mut voice.elements {
                    if let Element::Note(n) = el {
                        n.id = self.comp.ids.fresh();
                    }
                }
                let vid: VoiceId = self.comp.ids.fresh();
                voices.insert(vid, voice);
            }
            part.staff.voices = voices;
            parts.insert(pid, part);
        }
        clip.parts = parts;
        clip.default_binding.retain(|b| part_map.contains_key(&b.part));
        for b in &mut clip.default_binding {
            b.part = part_map[&b.part];
        }
        let id: ClipId = self.comp.ids.fresh();
        let at = self.comp.clips.len();
        self.history.execute(&mut self.comp, Box::new(AddClip { id, at, value: clip }));
        self.select_clip(id);
    }

    // ---- gutter + notation body ----

    pub(super) fn editor_body(&mut self, ui: &Ui) {
        let avail = ui.content_region_avail();
        let footer = 2.0 * ui.text_line_height_with_spacing() + 8.0;
        let h = (avail[1] - footer).max(60.0);
        let start = ui.cursor_pos();

        // Notation first so its scroll offset can drive the gutter this frame.
        let mut scroll_y = 0.0;
        ui.set_cursor_pos([start[0] + GUTTER_W, start[1]]);
        ui.child_window("notation").size([0.0, h]).horizontal_scrollbar(true).build(|| {
            self.canvas(ui);
            scroll_y = ui.scroll_y();
            if self.follow_playback {
                if let Some(x) = self.playhead_content_x {
                    if self.engine.as_ref().is_some_and(|e| e.is_playing()) {
                        let vis = ui.window_size()[0];
                        let sx = ui.scroll_x();
                        if x > sx + 0.9 * vis || x < sx {
                            ui.set_scroll_x((x - 0.1 * vis).max(0.0));
                        }
                    }
                }
            }
        });

        ui.set_cursor_pos(start);
        ui.child_window("gutter").size([GUTTER_W, h]).scroll_bar(false).scrollable(false).build(
            || {
                ui.set_scroll_y(scroll_y);
                self.gutter_contents(ui);
            },
        );
    }

    fn gutter_contents(&mut self, ui: &Ui) {
        let Some(clip) = self.comp.clips.get(&self.clip) else { return };
        let clip_name = clip.name.clone();
        let parts: Vec<(PartId, String)> =
            clip.parts.iter().map(|(id, p)| (*id, p.name.clone())).collect();

        // Header (in the canvas' top padding): drag grip to place the whole
        // fragment on the arranger, like dragging from the old Clips list.
        ui.set_cursor_pos([4.0, 4.0]);
        ui.small_button(format!("{}##grip", fa::ICON_BARS));
        if let Some(_src) = ui.drag_drop_source_config("CLIP").begin_payload(self.clip.0) {
            ui.text(format!("place {clip_name}"));
        } else if ui.is_item_hovered() {
            ui.tooltip_text("drag onto the arranger");
        }
        ui.same_line();
        ui.text(&clip_name);

        let row_h = (STAFF_HEIGHT + STAFF_GAP) * self.space;
        for (i, (pid, pname)) in parts.iter().enumerate() {
            self.part_gutter_block(ui, i, *pid, pname, row_h);
        }

        // Match the canvas' content height exactly so set_scroll_y can track
        // the notation child over its entire scroll range.
        let height_spaces = self.layout.staves.last().map(|s| s.y_offset + 4.0).unwrap_or(8.0) + 6.0;
        ui.set_cursor_pos([0.0, height_spaces * self.space + self.canvas_pad_y() - 1.0]);
        ui.dummy([1.0, 1.0]);
    }

    /// One gutter row: aligned with the part's staff, showing the track the
    /// part plays through with compact mute/solo/gain controls.
    fn part_gutter_block(&mut self, ui: &Ui, i: usize, pid: PartId, pname: &str, row_h: f32) {
        let top = self.canvas_pad_y() + i as f32 * row_h;
        let pad = 6.0;

        // Background first, so the widgets and the row-hit button (added
        // below) paint over it. The row-hit button is submitted LAST — after
        // the widgets — so the widgets own their pixels for hit-testing (the
        // first-submitted item wins an overlap) and actually receive clicks.
        ui.set_cursor_pos([0.0, top]);
        let rmin = ui.cursor_screen_pos();
        let rmax = [rmin[0] + (GUTTER_W - 2.0), rmin[1] + (row_h - 4.0)];
        let track = self.bound_track(pid).and_then(|tid| self.comp.tracks.get(&tid));
        let base_col = if let Some(track) = &track {
            if let Some(c) = track.color {
                Some([c.r, c.g, c.b])
            } else {
                match &track.backing {
                    TrackBacking::Vpg(_) => None,
                    TrackBacking::Single(_) => {
                        let c = crate::notation::VoicePalette::default_palette().0[0];
                        Some([c[0], c[1], c[2]])
                    }
                }
            }
        } else {
            None
        };
        let bg = if let Some(col) = base_col {
            if self.active_part == pid {
                [col[0] * 0.5, col[1] * 0.5, col[2] * 0.5, 0.4]
            } else {
                [col[0] * 0.3, col[1] * 0.3, col[2] * 0.3, 0.25]
            }
        } else {
            if self.active_part == pid {
                [0.35, 0.35, 0.35, 0.4]
            } else {
                [0.2, 0.2, 0.2, 0.25]
            }
        };
        ui.get_window_draw_list().add_rect(rmin, rmax, bg).filled(true).rounding(3.0).build();

        let line = ui.frame_height_with_spacing();
        ui.set_cursor_pos([pad, top + 4.0]);
        ui.text(pname);

        ui.set_cursor_pos([pad, top + 4.0 + line]);
        self.part_binding_combo(ui, pid, GUTTER_W - 2.0 * pad);

        if let Some(tid) = self.bound_track(pid) {
            if let Some(track) = self.comp.tracks.get(&tid).cloned() {
                ui.set_cursor_pos([pad, top + 4.0 + 2.0 * line]);
                if selected_button(ui, format!("M##m{}", pid.0), track.state.muted) {
                    let mut t = track.clone();
                    t.state.muted = !t.state.muted;
                    self.exec_set_track(tid, t);
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text("mute");
                }
                ui.same_line();
                if selected_button(ui, format!("S##s{}", pid.0), track.state.soloed) {
                    let mut t = track.clone();
                    t.state.soloed = !t.state.soloed;
                    self.exec_set_track(tid, t);
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text("solo");
                }
                ui.same_line();
                let mut gain = track.state.gain;
                let x = ui.cursor_pos()[0];
                ui.set_next_item_width(GUTTER_W - pad - x);
                ui.slider(format!("##g{}", pid.0), 0.0, 2.0, &mut gain);
                if ui.is_item_deactivated_after_edit() {
                    let mut t = track.clone();
                    t.state.gain = gain;
                    self.exec_set_track(tid, t);
                }
            }
        }

        // Row-wide hit area LAST: a click on the label or empty row space
        // activates the part; right-click opens the row menu. Submitted after
        // the widgets, so ImGui blocks it over their pixels and it never
        // steals their clicks.
        ui.set_cursor_pos([0.0, top]);
        ui.invisible_button(format!("gutterrow{}", pid.0), [GUTTER_W - 2.0, row_h - 4.0]);
        let clicked = ui.is_item_clicked();
        let right_clicked = ui.is_item_clicked_with_button(imgui::MouseButton::Right);
        if clicked || right_clicked {
            self.active_part = pid;
            self.active_voice = 0;
        }
        if right_clicked {
            ui.open_popup(format!("gutterctx{}", pid.0));
        }

        self.gutter_row_menu(ui, pid);
    }

    /// Display name for a track in the binding combo: channel-9 (GM
    /// percussion) tracks get a " (drums)" hint so pitched/drum mismatches
    /// are visible at a glance.
    fn binding_display_name(t: &Track) -> String {
        match &t.backing {
            TrackBacking::Single(spec) if spec.midi_channel == 9 => format!("{} (drums)", t.name),
            _ => t.name.clone(),
        }
    }

    /// Combo choosing the part's default-bound track — the destination note
    /// entry, audition, and the fragment transport play through.
    fn part_binding_combo(&mut self, ui: &Ui, part: PartId, width: f32) {
        let cur = self.bound_track(part);
        let label = cur
            .and_then(|tid| self.comp.tracks.get(&tid))
            .map(Self::binding_display_name)
            .unwrap_or_else(|| "(unbound)".to_string());
        ui.set_next_item_width(width);
        if let Some(_cb) = ui.begin_combo(format!("##bind{}", part.0), &label) {
            let tracks: Vec<(TrackId, String)> = self
                .comp
                .tracks
                .iter()
                .map(|(id, t)| (*id, Self::binding_display_name(t)))
                .collect();
            for (tid, tname) in tracks {
                if ui
                    .selectable_config(format!("{tname}##bind{}x{}", part.0, tid.0))
                    .selected(cur == Some(tid))
                    .build()
                {
                    self.history.execute(
                        &mut self.comp,
                        Box::new(SetDefaultBind { clip: self.clip, part, track: Some(tid) }),
                    );
                    self.recompute();
                }
            }
        }
    }

    fn gutter_row_menu(&mut self, ui: &Ui, pid: PartId) {
        // Snapshot the cursor-bar situation for the menu below: which bar the
        // cursor sits in and any clef/key/meter/technique-text change already
        // at that bar (event index + display label).
        let (is_percussion, cursor_bar, bar_idx, clef_change, key_change, meter_change, tech_change) = {
            let Some(clip) = self.comp.clips.get(&self.clip) else { return };
            let Some(part) = clip.parts.get(&pid) else { return };
            let staff = &part.staff;

            let cursor_bar = self.cursor_bar();
            let starts = measure_starts(&clip.meter_map, clip.length);
            let bar_idx = starts.iter().position(|&s| s == cursor_bar).unwrap_or(0);

            let mut clef_change = None;
            let mut key_change = None;
            let mut tech_change = None;
            for (idx, ev) in staff.events.iter().enumerate() {
                if ev.onset != cursor_bar {
                    continue;
                }
                match &ev.kind {
                    StaffEventKind::ClefChange(c) => clef_change = Some((idx, format!("{c:?}"))),
                    StaffEventKind::KeyChange(k) => {
                        key_change = Some((idx, key_name(k.fifths).to_string()))
                    }
                    StaffEventKind::TechniqueText(t) => tech_change = Some((idx, t.clone())),
                    _ => {}
                }
            }

            let meter_change = if cursor_bar > MusicalTime::ZERO {
                clip.meter_map
                    .points
                    .iter()
                    .find(|p| p.pos == cursor_bar)
                    .map(|pt| format!("{}/{}", pt.numerator, pt.denominator))
            } else {
                None
            };

            (staff.clef == Clef::Percussion, cursor_bar, bar_idx, clef_change, key_change, meter_change, tech_change)
        };

        ui.popup(format!("gutterctx{}", pid.0), || {
            ui.menu("Add track", || {
                if ui.menu_item("New track") {
                    self.add_part(None);
                }
                if ui.menu_item("New percussion track") {
                    self.add_percussion_part();
                }
                let tracks: Vec<(TrackId, String)> =
                    self.comp.tracks.iter().map(|(id, t)| (*id, t.name.clone())).collect();
                if !tracks.is_empty() {
                    ui.separator();
                    for (tid, tname) in tracks {
                        if ui.menu_item(format!("{tname}##addp{}", tid.0)) {
                            self.add_part(Some(tid));
                        }
                    }
                }
            });
            if ui.menu_item("Delete track") {
                self.delete_part(pid);
            }
            if let Some(tid) = self.bound_track(pid) {
                if let Some(track) = self.comp.tracks.get(&tid).cloned() {
                    ui.separator();
                    ui.text("Color:");
                    ui.same_line();
                    let effective = track.color.unwrap_or_else(|| {
                        let c = crate::notation::VoicePalette::default_palette().0[0];
                        Color::rgb(c[0], c[1], c[2])
                    });
                    let cur = [effective.r, effective.g, effective.b];
                    if let Some(rgb) = self.color_swatch(ui, tid, &format!("guttercolpop{}", pid.0), usize::MAX, cur) {
                        let mut t = track.clone();
                        t.color = Some(Color::rgb(rgb[0], rgb[1], rgb[2]));
                        self.exec_set_track(tid, t);
                    }
                    if track.color.is_some() {
                        ui.same_line();
                        if ui.small_button("Reset") {
                            let mut t = track.clone();
                            t.color = None;
                            self.exec_set_track(tid, t);
                        }
                    }
                }
            }
            ui.separator();
            if ui.menu_item("+ bar") {
                self.grow_clip_by_bar();
            }
            if ui.menu_item("- bar") {
                self.shrink_clip_by_bar();
            }
            ui.separator();

            // Base clef/key for the whole staff.
            ui.menu("Clef", || {
                for (label, clef) in CLEFS {
                    if ui.menu_item(label) {
                        self.set_clef_at(pid, MusicalTime::ZERO, clef);
                    }
                }
            });
            if !is_percussion {
                ui.menu("Key", || {
                    for (label, fifths) in key_choices() {
                        if ui.menu_item(label) {
                            self.set_key_at(pid, MusicalTime::ZERO, KeySignature { fifths });
                        }
                    }
                });
            }

            // Mid-staff changes at the cursor's bar (bar 0 edits the base value).
            ui.menu(format!("Insert at bar {}##insbar", bar_idx + 1), || {
                ui.menu("Clef change", || {
                    for (label, clef) in CLEFS {
                        if ui.menu_item(label) {
                            self.set_clef_at(pid, cursor_bar, clef);
                        }
                    }
                });
                if !is_percussion {
                    ui.menu("Key change", || {
                        for (label, fifths) in key_choices() {
                            if ui.menu_item(label) {
                                self.set_key_at(pid, cursor_bar, KeySignature { fifths });
                            }
                        }
                    });
                }
                ui.menu("Meter change", || {
                    for (num, den) in METER_PRESETS {
                        if ui.menu_item(format!("{num}/{den}")) {
                            self.set_meter_at(self.clip, cursor_bar, num, den);
                        }
                    }
                    if ui.menu_item("Custom...") {
                        self.pending_popup = Some(format!("custom_meter_gutter_{}", pid.0));
                    }
                });
                // Technique text is allowed at bar 0 (no "base value" to edit).
                if ui.menu_item("Technique text...") {
                    self.technique_buf.clear();
                    self.pending_popup = Some(format!("tech_text_{}", pid.0));
                }
            });

            if clef_change.is_some() || key_change.is_some() || meter_change.is_some() || tech_change.is_some() {
                ui.menu("Remove change at cursor bar", || {
                    if let Some((idx, name)) = &clef_change {
                        if ui.menu_item(format!("Clef change ({name})")) {
                            self.history.execute(
                                &mut self.comp,
                                Box::new(RemoveStaffEvent { clip: self.clip, part: pid, at: *idx }),
                            );
                            self.recompute();
                        }
                    }
                    if let Some((idx, name)) = &key_change {
                        if ui.menu_item(format!("Key change ({name})")) {
                            self.history.execute(
                                &mut self.comp,
                                Box::new(RemoveStaffEvent { clip: self.clip, part: pid, at: *idx }),
                            );
                            self.recompute();
                        }
                    }
                    if let Some(label) = &meter_change {
                        if ui.menu_item(format!("Meter change ({label})")) {
                            let mut map = self.comp.clips[&self.clip].meter_map.clone();
                            map.points.retain(|p| p.pos != cursor_bar);
                            self.history.execute(
                                &mut self.comp,
                                Box::new(SetMeterMap { clip: self.clip, value: map }),
                            );
                            self.recompute();
                        }
                    }
                    if let Some((idx, text)) = &tech_change {
                        if ui.menu_item(format!("Technique text (\"{text}\")")) {
                            self.history.execute(
                                &mut self.comp,
                                Box::new(RemoveStaffEvent { clip: self.clip, part: pid, at: *idx }),
                            );
                            self.recompute();
                        }
                    }
                });
            }
        });

        self.custom_meter_popup(ui, &format!("custom_meter_gutter_{}", pid.0), self.clip, cursor_bar);
        self.tech_text_popup(ui, &format!("tech_text_{}", pid.0), pid, cursor_bar);
    }

    // ---- part add/remove ----

    /// Append a part (staff) to the active clip, bound to `track` (or to a
    /// freshly created track), as one undo step.
    fn add_part(&mut self, track: Option<TrackId>) {
        self.history.begin("add part");
        let track = track.or_else(|| Some(self.add_track_inner()));
        let id: PartId = self.comp.ids.fresh();
        let voice: VoiceId = self.comp.ids.fresh();
        let mut voices = IndexMap::new();
        voices.insert(voice, Voice::new(0));
        let staff = Staff { clef: Clef::Treble, voices, ..Default::default() };
        let at = self.comp.clips.get(&self.clip).map(|c| c.parts.len()).unwrap_or(0);
        let value =
            Part { name: format!("Part {}", at + 1), kind: PartKind::Pitched, voice_count: 1, staff };
        self.history
            .execute(&mut self.comp, Box::new(AddPart { clip: self.clip, id, at, value, track }));
        self.history.commit();
        self.active_part = id;
        self.active_voice = 0;
        self.recompute();
    }

    fn add_percussion_part(&mut self) {
        self.history.begin("add percussion track");
        let track = Some(self.add_percussion_track_inner());
        let id: PartId = self.comp.ids.fresh();
        let voice0: VoiceId = self.comp.ids.fresh();
        let voice1: VoiceId = self.comp.ids.fresh();
        let mut voices = IndexMap::new();
        voices.insert(voice0, Voice::new(0));
        voices.insert(voice1, Voice::new(1));
        let staff = Staff { clef: Clef::Percussion, voices, ..Default::default() };
        let value = Part {
            name: "Drums".into(),
            kind: PartKind::Percussion,
            voice_count: 2,
            staff,
        };
        let at = self.comp.clips.get(&self.clip).map(|c| c.parts.len()).unwrap_or(0);
        self.history
            .execute(&mut self.comp, Box::new(AddPart { clip: self.clip, id, at, value, track }));
        self.history.commit();
        self.active_part = id;
        self.active_voice = 0;
        self.recompute();
    }

    /// Remove a part and, transactionally, its bindings in every placement of
    /// this clip (so the arranger doesn't draw ghost segments).
    fn delete_part(&mut self, part: PartId) {
        let Some(clip) = self.comp.clips.get(&self.clip) else { return };
        if clip.parts.len() <= 1 {
            self.status = "can't delete the last track of a fragment".into();
            return;
        }
        let placements: Vec<PlacementId> = self
            .comp
            .arrangement
            .placements
            .iter()
            .filter(|(_, p)| p.clip == self.clip && p.bindings.iter().any(|b| b.part == part))
            .map(|(id, _)| *id)
            .collect();
        self.history.begin("delete part");
        for placement in placements {
            self.history.execute(&mut self.comp, Box::new(RemovePartBinding { placement, part }));
        }
        self.history.execute(&mut self.comp, Box::new(RemovePart { clip: self.clip, id: part }));
        self.history.commit();
        if self.active_part == part {
            if let Some(p) = self.comp.clips.get(&self.clip).and_then(|c| c.parts.keys().next().copied())
            {
                self.active_part = p;
                self.active_voice = 0;
            }
        }
        self.selection.clear();
        self.recompute();
    }

    /// Extend the active clip by one bar (of the meter at its current end).
    pub(super) fn grow_clip_by_bar(&mut self) {
        if let Some(clip) = self.comp.clips.get(&self.clip) {
            let len = clip.length;
            let bar = clip.meter_map.measure_len_at(len.0);
            let length = MusicalDuration(len.0 + bar);
            self.history.execute(&mut self.comp, Box::new(SetClipLength { id: self.clip, length }));
            self.recompute();
        }
    }
}
