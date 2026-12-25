// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! The explorer: the player's game by kind (galaxies, tables, models, messages, sounds, files), and what a mod can call
//! (LumaCore's services and LumaKit's modules), narrowed as a search is typed, each thing with the name a mod uses for
//! it. Opened from a mod folder's screen, a table can be patched in
//! that mod (`lumalink add patch`). Each kind is read once, away from the window, when its tab is first shown; a chosen
//! model's textures are read when it is chosen, and shown small.

use super::*;
use lumalink_core::explore::{self, Item as Thing, Kind as Category};
use lumalink_core::inspect::ColumnNames;
use std::collections::HashMap;

/// The most rows the list holds: a search narrows the rest.
const MOST_SHOWN: usize = 400;
/// A model's texture is shown at most this many points on a side.
const PICTURE_SIDE: u32 = 96;
/// Narrower than this (the list's and the chosen thing's room together), the two stack.
const STACKED_BELOW: f32 = 680.0;
#[cfg(test)]
thread_local! {
    /// The list's area in the last frame, where its rows are cut off: for the tests.
    pub(crate) static LIST_AT: std::cell::Cell<Rect> = const { std::cell::Cell::new(Rect::NOTHING) };
}

/// Search's least width beside the kinds' drop-down.
const SEARCH_STACKED: f32 = 96.0;

/// The chosen model's textures: being read, or each as the window's texture with its name and size.
enum Pictures {
    Working(Receiver<Result<Vec<explore::Picture>, String>>),
    Ready(Vec<(String, [u32; 2], egui::TextureHandle)>),
    Failed(String),
}

/// The music track asked for: being read, playing until about when it ends, or why it cannot be played.
enum Music {
    Reading(Receiver<Result<Vec<u8>, String>>),
    Playing(std::time::Instant),
    Failed(String),
}

enum Loaded {
    Working(Receiver<Result<Vec<Thing>, String>>),
    Ready(Vec<Thing>),
    Failed(String),
}

pub struct Explorer {
    kind: Category,
    search: String,
    /// The chosen thing, by its name.
    chosen: Option<String>,
    /// The mod folder it was opened from (its tile and folder): Back goes there, and a table can be patched in it.
    pub from: Option<(u64, PathBuf)>,
    loaded: HashMap<Category, Loaded>,
    /// What came of the last Copy or patch, and its colour.
    said: Option<(String, Color32)>,
    /// The textures of the model named first.
    pictures: Option<(String, Pictures)>,
    /// The music track played last, by its name.
    music: Option<(String, Music)>,
    /// The window is too narrow for the list and the chosen thing side by side: they stack, one shown at a time.
    stacked: bool,
}

impl Explorer {
    pub fn new(from: Option<(u64, PathBuf)>) -> Explorer {
        Explorer { kind: Category::Galaxies, search: String::new(), chosen: None, from, loaded: HashMap::new(), said: None, pictures: None, music: None, stacked: false }
    }

    /// Back in a stacked explorer showing a chosen thing: the list again. False when there is nothing to go back to.
    pub(super) fn back_to_list(&mut self) -> bool {
        if !(self.stacked && self.chosen.is_some()) {
            return false;
        }
        self.chosen = None;
        self.said = None;
        true
    }

    /// The things of `kind` as if read from the game (the window's tests have no game).
    #[cfg(test)]
    pub(crate) fn read_as(&mut self, kind: Category, things: Vec<Thing>) {
        self.kind = kind;
        self.loaded.insert(kind, Loaded::Ready(things));
    }


    /// Whether a kind is still being read (the debug pictures wait for it).
    #[cfg(debug_assertions)]
    pub fn busy(&self) -> bool {
        self.loaded.values().any(|l| matches!(l, Loaded::Working(_))) || matches!(self.pictures, Some((_, Pictures::Working(_))))
    }

    /// For the debug pictures: the tab (by its place), the search, and the chosen thing's name.
    #[cfg(debug_assertions)]
    pub fn shown(&mut self, tab: usize, search: &str, chosen: Option<&str>) {
        self.kind = Category::ALL[tab.min(Category::ALL.len() - 1)];
        self.search = search.to_string();
        self.chosen = chosen.map(str::to_string);
    }

    /// Reads the game's music track `name` away from the window, then plays it in place of what plays.
    fn play(&mut self, name: &str, game: Option<PathBuf>) {
        let (sender, receiver) = channel();
        let track = name.to_string();
        std::thread::spawn(move || {
            let read = || -> anyhow::Result<Vec<u8>> {
                let Some(game) = game else { anyhow::bail!(say!("LumaLink.Explore.NoGame")) };
                explore::music_wav(&game, &track)
            };
            let _ = sender.send(read().map_err(|e| format!("{e:#}")));
        });
        self.music = Some((name.to_string(), Music::Reading(receiver)));
    }

    /// Stops the music, if it plays.
    fn stop(&mut self) {
        if self.music.take().is_some() {
            crate::music::stop();
        }
    }

    /// The kinds being read that are done; whether one was. A track read is started; one that has ended is no longer
    /// said to play.
    fn poll(&mut self) -> bool {
        let mut done = false;
        let mut ended = false;
        if let Some((name, music)) = &mut self.music {
            match music {
                Music::Reading(receiver) => {
                    if let Ok(read) = receiver.try_recv() {
                        *music = match read {
                            Ok(wav) => {
                                // The WAV's length: its data's bytes over the bytes of a second.
                                let second = u32::from_le_bytes(wav[28..32].try_into().expect("a WAV header")).max(1);
                                let length = std::time::Duration::from_secs_f64(f64::from(wav.len() as u32 - 44) / f64::from(second));
                                if crate::music::play(wav) {
                                    Music::Playing(std::time::Instant::now() + length)
                                } else {
                                    Music::Failed(say!("LumaLink.Explore.NotPlayable", path = name))
                                }
                            }
                            Err(why) => Music::Failed(why),
                        };
                        done = true;
                    }
                }
                Music::Playing(end) => ended = std::time::Instant::now() >= *end,
                Music::Failed(_) => {}
            }
        }
        if ended {
            self.music = None;
            done = true;
        }
        for loaded in self.loaded.values_mut() {
            if let Loaded::Working(receiver) = loaded {
                if let Ok(result) = receiver.try_recv() {
                    *loaded = match result {
                        Ok(things) => Loaded::Ready(things),
                        Err(why) => Loaded::Failed(why),
                    };
                    done = true;
                }
            }
        }
        done
    }

    /// The chosen model's textures: read away from the window when it is first chosen, then made the window's own.
    fn pictures(&mut self, ctx: &egui::Context, model: &str, game: Option<PathBuf>) -> &Pictures {
        if self.pictures.as_ref().is_none_or(|(name, _)| name != model) {
            let (sender, receiver) = channel();
            let path = model.to_string();
            std::thread::spawn(move || {
                let read = || -> anyhow::Result<Vec<explore::Picture>> {
                    let Some(game) = game else { anyhow::bail!(say!("LumaLink.Explore.NoGame")) };
                    explore::model_textures(&game, &path, PICTURE_SIDE)
                };
                let _ = sender.send(read().map_err(|e| format!("{e:#}")));
            });
            self.pictures = Some((model.to_string(), Pictures::Working(receiver)));
        }
        let (name, pictures) = self.pictures.as_mut().expect("set above");
        if let Pictures::Working(receiver) = pictures {
            match receiver.try_recv() {
                Ok(Ok(read)) => {
                    let made = read
                        .into_iter()
                        .enumerate()
                        .map(|(at, p)| {
                            let image = egui::ColorImage::from_rgba_unmultiplied([p.shown[0] as usize, p.shown[1] as usize], &p.rgba);
                            // One smaller than its cell is drawn larger texel by texel, so it stays sharp.
                            let small = p.width.max(p.height) < PICTURE_SIDE;
                            let options = if small { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR };
                            let texture = ctx.load_texture(format!("explore-{name}-{at}"), image, options);
                            (p.name, [p.width, p.height], texture)
                        })
                        .collect();
                    *pictures = Pictures::Ready(made);
                }
                Ok(Err(why)) => *pictures = Pictures::Failed(why),
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        pictures
    }

    /// Reads `kind` from `game` away from the window: table columns named from the target's self-description, and
    /// messages in `language` where the game has it.
    fn start(&mut self, kind: Category, game: Option<PathBuf>, names: Option<PathBuf>, language: String) {
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let read = || -> anyhow::Result<Vec<Thing>> {
                if kind == Category::Functions {
                    // What a mod can call is the SDK's and LumaKit's, not the game's.
                    let sdk = lumalink_core::jobs::sdk_folder(None, names.as_deref());
                    return explore::functions(sdk.as_deref(), explore::kit_interface(names.as_deref()).as_deref());
                }
                let Some(game) = game else { anyhow::bail!(say!("LumaLink.Explore.NoGame")) };
                let mut columns = ColumnNames::none();
                if kind == Category::Tables {
                    if let Some(file) = names.map(|n| n.join("smg_game.luma-self.json")).filter(|f| f.is_file()) {
                        columns = ColumnNames::from_self_description(&std::fs::read(&file)?, &file)?;
                    }
                    columns.add_store_names(&game)?;
                }
                let language = match kind {
                    Category::Galaxies | Category::Messages => explore::message_language(&game, &language),
                    _ => None,
                };
                explore::items(kind, &game, &columns, language.as_deref())
            };
            let _ = sender.send(read().map_err(|e| format!("{e:#}")));
        });
        self.loaded.insert(kind, Loaded::Working(receiver));
    }
}

impl App {
    /// Opens the explorer, from the mod folder whose screen asked for it (or from Settings).
    pub(crate) fn open_explorer(&mut self, from: Option<(u64, PathBuf)>) {
        self.explorer = Some(Explorer::new(from));
        self.chosen = None;
        self.view = View::Explorer;
    }

    /// Back from the explorer: to the mod it was opened from, else Settings.
    pub(super) fn leave_explorer(&mut self) {
        if let Some(ex) = self.explorer.as_mut() {
            ex.stop();
        }
        let from = self.explorer.take().and_then(|e| e.from).map(|(id, _)| id);
        self.view = if from.is_some() { View::Home } else { View::Settings };
        self.chosen = from;
    }

    pub(super) fn explorer_screen(&mut self, ui: &mut egui::Ui, m: &Measure) {
        let game = self.game.clone().or_else(|| self.session.game());
        let ctx = ui.ctx().clone();
        let names = self.session.names();
        let inputs = self.inputs();
        let Some(ex) = self.explorer.as_mut() else {
            self.view = View::Settings;
            return;
        };
        if ex.poll() {
            ui.ctx().request_repaint();
        }
        if ex.music.is_some() {
            // A track being read is started, and one that ends is said to, without the mouse moving.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        if !ex.loaded.contains_key(&ex.kind) {
            ex.start(ex.kind, game.clone(), names, text::language().to_string());
        }
        let area = m.area;
        let painter = ui.painter().clone();
        let header = Rect::from_min_size(m.full.min, vec2(m.full.width(), (m.bar * 0.56).round()));
        chrome::header(&painter, header);
        // The title in the header's width in every language, cut when even that is too little.
        let title = chrome::fitted(&painter, &say!("LumaLink.Explore.Title"), chrome::bold((header.height() * 0.36).round()), INK, area.width() - 2.0 * m.margin, 1, Align::LEFT);
        painter.galley(pos2(area.left() + m.margin, header.center().y - title.size().y / 2.0), title, INK);

        // The kinds and the search, under the header, on as many rows as the width needs: the search on the kinds' last
        // row when there is room for it, else on a row of its own. In a narrow window the kinds are one list to open,
        // which leaves the room under it to the things.
        let side = m.margin;
        let width = area.width() - 2.0 * side;
        ex.stacked = width < STACKED_BELOW;
        let bottom = m.bar_top() - m.gap;
        let strip = Rect::from_min_max(pos2(area.left() + side, header.bottom() + m.gap), pos2(area.left() + side + width, bottom));
        let mut strip_ui = ui.new_child(UiBuilder::new().max_rect(strip));
        strip_ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.y = m.gap / 2.0;
            let mut picked = None;
            if ex.stacked {
                // The kind's name at the largest size from 16 down to 12 that leaves Search its least beside it (a
                // long name, such as Dutch "Sterrenstelsels", would put Search on a row of its own).
                let s = ui.spacing();
                // The button's icon and padding, and the gap and spacing before Search.
                let chrome = s.icon_spacing + s.icon_width + 2.0 * s.button_padding.x + m.gap + 2.0 * s.item_spacing.x;
                let room = width - SEARCH_STACKED - chrome;
                let words = ex.kind.word();
                let size = (12..=16).rev().map(|n| n as f32).find(|n| ui.fonts(|f| f.layout_no_wrap(words.clone(), egui::FontId::proportional(*n), BLUE_INK).size().x) <= room).unwrap_or(12.0);
                let open = ui.memory(|m| m.any_popup_open());
                // The list as tall as the room under its button: egui's own 200 points showed four of the seven kinds
                // and hid the rest under a scroll a player does not see. Its rows closer than the page's.
                let room = ui.ctx().screen_rect().bottom() - ui.next_widget_position().y - ui.spacing().interact_size.y - 8.0;
                let combo = egui::ComboBox::from_id_salt("explore-kind").height(room.max(ui.spacing().combo_height)).selected_text(RichText::new(words).size(size).color(BLUE_INK)).show_ui(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.spacing_mut().interact_size.y = 28.0;
                    for kind in Category::ALL {
                        if ui.selectable_label(ex.kind == kind, RichText::new(kind.word()).size(16.0)).clicked() {
                            picked = Some(kind);
                        }
                    }
                });
                // Esc closed the list: the focus goes back to its button, so the keyboard carries on from there.
                if open && !ui.memory(|m| m.any_popup_open()) && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    combo.response.request_focus();
                }
            } else {
                for kind in Category::ALL {
                    let words = RichText::new(kind.word()).size(16.0).color(if ex.kind == kind { BLUE_INK } else { INK });
                    if ui.selectable_label(ex.kind == kind, words).clicked() {
                        picked = Some(kind);
                    }
                }
            }
            if let Some(kind) = picked.filter(|k| *k != ex.kind) {
                ex.kind = kind;
                ex.chosen = None;
                ex.said = None;
            }
            ui.add_space(m.gap);
            // Beside the drop-down the box may be narrower than beside the tabs: the one row leaves the list its room.
            let least = if ex.stacked { SEARCH_STACKED } else { 140.0 };
            let room = ui.available_size_before_wrap().x;
            let search_width = if room >= least {
                room
            } else {
                ui.end_row();
                width
            };
            // The box is its text's width and its margins.
            let margin = egui::Margin::symmetric(6, 4);
            let search = egui::TextEdit::singleline(&mut ex.search).hint_text(say!("LumaLink.Explore.Search")).margin(margin).desired_width(search_width - margin.sum().x - 1.0);
            ui.add(search);
        });

        // The list at the left, the chosen thing at the right; in a narrow window, the one or the other in the whole
        // width.
        let top = strip_ui.min_rect().bottom() + m.gap;
        let mut chosen_thing: Option<Thing> = match ex.loaded.get(&ex.kind) {
            Some(Loaded::Ready(things)) => ex.chosen.as_ref().and_then(|name| things.iter().find(|t| &t.name == name)).cloned(),
            _ => None,
        };
        let showing_detail = ex.stacked && chosen_thing.is_some();
        let (list, detail) = if ex.stacked {
            let whole = Rect::from_min_max(pos2(strip.left(), top), pos2(strip.right(), bottom.max(top)));
            (whole, whole)
        } else {
            let list_width = (width * 0.56).round();
            let list = Rect::from_min_max(pos2(strip.left(), top), pos2(strip.left() + list_width, bottom.max(top)));
            (list, Rect::from_min_max(pos2(list.right() + 2.0 * m.gap, top), pos2(strip.right(), bottom.max(top))))
        };
        let list_width = list.width();
        #[cfg(test)]
        LIST_AT.with(|at| at.set(list));
        let mut list_ui = ui.new_child(UiBuilder::new().max_rect(list));
        match ex.loaded.get(&ex.kind) {
            _ if showing_detail => {}
            None | Some(Loaded::Working(_)) => {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                list_ui.label(RichText::new(say!("LumaLink.Explore.Reading")).size(15.0).color(SOFT));
            }
            Some(Loaded::Failed(why)) => {
                list_ui.add(Label::new(RichText::new(why.as_str()).size(15.0).color(RED)).wrap());
            }
            Some(Loaded::Ready(things)) => {
                let matching: Vec<&Thing> = things.iter().filter(|t| t.matches(&ex.search)).collect();
                let shown = matching.len().min(MOST_SHOWN);
                let count = if shown < matching.len() {
                    say!("LumaLink.Explore.More", shown = shown, count = matching.len())
                } else {
                    say!("LumaLink.Explore.Count", count = matching.len())
                };
                // In a short window a row is its name alone (what it is is on its card) and the count is left out, so
                // that at least two rows show.
                let short = list_ui.available_height() < 2.0 * 64.0 + 2.0 * m.gap + 24.0;
                if !short {
                    list_ui.label(RichText::new(count).size(14.0).color(SOFT));
                    list_ui.add_space(m.gap / 2.0);
                }
                let row = vec2(list_width - 12.0, if short { 34.0 } else { 64.0 });
                list_ui.spacing_mut().item_spacing.y = m.gap / 2.0;
                egui::ScrollArea::vertical().id_salt(("explore", ex.kind as u8)).auto_shrink([false, false]).show_rows(&mut list_ui, row.y, shown, |ui, range| {
                    for at in range {
                        let thing = matching[at];
                        let here = ex.chosen.as_deref() == Some(thing.name.as_str());
                        let end = if here { End::Chosen } else { End::Nothing };
                        let detail = if short { None } else { Some(thing.detail.as_str()) };
                        if chrome::row(ui, row, Id::new(("explore-row", ex.kind as u8, at)), &thing.name, detail, end, true).clicked() {
                            ex.chosen = Some(thing.name.clone());
                            ex.said = None;
                        }
                    }
                });
                chosen_thing = ex.chosen.as_ref().and_then(|name| things.iter().find(|t| &t.name == name)).cloned();
            }
        }

        // The chosen thing: its name, what it is and more, Copy, and a table's patch in the mod.
        let mut detail_ui = ui.new_child(UiBuilder::new().max_rect(detail));
        let mut patch = None;
        let model = chosen_thing.as_ref().filter(|_| ex.kind == Category::Models).map(|t| t.name.clone());
        match &chosen_thing {
            None if ex.stacked => {}
            None => {
                detail_ui.add(Label::new(RichText::new(say!("LumaLink.Explore.Pick")).size(15.0).color(SOFT)).wrap());
            }
            Some(thing) => {
                // The card scrolls as one page when it is taller than its room (a short or narrow window).
                let stacked = ex.stacked;
                egui::ScrollArea::vertical().id_salt(("explore-detail", ex.kind as u8)).max_height(detail.height()).auto_shrink([false, true]).show(&mut detail_ui, |ui| {
                chrome::card().show(ui, |ui| {
                    ui.set_width(detail.width() - 44.0);
                    ui.add(Label::new(RichText::new(&thing.name).font(chrome::bold(18.0)).color(INK)).wrap());
                    ui.add(Label::new(RichText::new(&thing.detail).size(15.0).color(SOFT)).wrap());
                    // What the last button did, under the name where it is always seen (MODQA-050: below the list it
                    // fell past the card's edge).
                    let mut said_height = 0.0;
                    let failed = ex.music.as_ref().filter(|(name, _)| thing.music.as_ref() == Some(name)).and_then(|(_, m)| match m {
                        Music::Failed(why) => Some((why.clone(), RED)),
                        _ => None,
                    });
                    for (words, color) in failed.iter().chain(ex.said.iter()) {
                        ui.add_space(m.gap / 2.0);
                        let shown = ui.add(Label::new(RichText::new(words.as_str()).size(14.0).color(*color)).wrap());
                        said_height += shown.rect.height() + m.gap / 2.0;
                    }
                    let entries = thing.entries_for(&ex.search);
                    if !thing.more.is_empty() || !entries.is_empty() || model.is_some() {
                        ui.add_space(m.gap / 2.0);
                        egui::ScrollArea::vertical().id_salt("explore-more").max_height(if stacked { f32::INFINITY } else { (detail.height() - 170.0 - said_height).max(PICTURE_SIDE as f32) }).show(ui, |ui| {
                            if let Some(model) = &model {
                                ui.label(RichText::new(say!("LumaLink.Explore.Textures")).size(14.0).color(SOFT));
                                match ex.pictures(&ctx, model, game.clone()) {
                                    Pictures::Working(_) => {
                                        ui.label(RichText::new(say!("LumaLink.Explore.Reading")).size(14.0).color(SOFT));
                                    }
                                    Pictures::Failed(why) => {
                                        ui.add(Label::new(RichText::new(why.as_str()).size(14.0).color(RED)).wrap());
                                    }
                                    Pictures::Ready(made) if made.is_empty() => {
                                        ui.label(RichText::new(say!("LumaLink.Explore.NoTextures")).size(14.0).color(SOFT));
                                    }
                                    Pictures::Ready(made) => {
                                        ui.horizontal_wrapped(|ui| {
                                            for (name, [width, height], texture) in made {
                                                let side = PICTURE_SIDE as f32;
                                                let size = texture.size_vec2();
                                                let fit = size * (side / size.x.max(size.y));
                                                let (cell, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
                                                let painter = ui.painter();
                                                chrome::checkers(painter, Rect::from_center_size(cell.center(), fit));
                                                painter.image(texture.id(), Rect::from_center_size(cell.center(), fit), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                                                response.on_hover_text(format!("{name}\n{width} × {height}"));
                                            }
                                        });
                                    }
                                }
                                ui.add_space(m.gap / 2.0);
                            }
                            for line in &thing.more {
                                ui.add(Label::new(RichText::new(line).size(14.0).color(INK)).wrap());
                            }
                            // A service's functions or a LumaKit module's declarations: each as a mod writes it, and
                            // what it does under it.
                            for (said, does) in &entries {
                                ui.add_space(m.gap / 3.0);
                                ui.add(Label::new(RichText::new(said.as_str()).monospace().size(13.5).color(BLUE_INK)).wrap());
                                if !does.is_empty() {
                                    ui.add(Label::new(RichText::new(does.as_str()).size(13.5).color(SOFT)).wrap());
                                }
                            }
                        });
                    }
                    ui.add_space(m.gap / 2.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(say!("LumaLink.Explore.Copy")).clicked() {
                            ui.ctx().copy_text(thing.name.clone());
                            ex.said = Some((say!("LumaLink.Explore.Copied", name = thing.name), GREEN));
                        }
                        if let Some(track) = thing.music.as_ref().filter(|_| crate::music::CAN_PLAY) {
                            let this = ex.music.as_ref().filter(|(name, _)| name == track).map(|(_, m)| m);
                            let (reading, playing) = (matches!(this, Some(Music::Reading(_))), matches!(this, Some(Music::Playing(_))));
                            if reading {
                                ui.add_enabled(false, egui::Button::new(say!("LumaLink.Explore.Reading")));
                            } else if playing {
                                if ui.button(say!("LumaLink.Explore.Stop")).clicked() {
                                    ex.stop();
                                }
                            } else if ui.button(say!("LumaLink.Explore.Play")).clicked() {
                                ex.play(track, game.clone());
                            }
                        }
                        if let (Some(table), Some((_, folder))) = (&thing.table, &ex.from) {
                            if ui.button(say!("LumaLink.Explore.Patch", name = name_of(folder))).clicked() {
                                patch = Some((table.clone(), folder.clone()));
                            }
                        }
                    });
                });
                });
            }
        }
        if let Some((table, folder)) = patch {
            let part = lumalink_core::add::Part::Patch { at: table, layer: "base".into() };
            ex.said = Some(match lumalink_core::add::add(&folder, &part, &inputs) {
                Ok(lumalink_core::add::Added::Done { lines, .. }) => (lines.join("\n"), GREEN),
                Ok(lumalink_core::add::Added::Refused { errors }) => (errors.iter().map(jobs::finding_line).collect::<Vec<_>>().join("\n"), RED),
                Err(e) => (format!("{e:#}"), RED),
            });
        }

        // The bar: Back at its left.
        chrome::bar(&painter, m.full, m.bar_top(), 0.0, &[]);
        let size = m.big_button();
        let back = Rect::from_min_size(pos2(area.left() + m.margin, m.bar_middle() - size.y / 2.0), size);
        if chrome::big_button(ui, back, Id::new("back"), &say!("LumaLink.Window.Back"), true).clicked() && !self.explorer.as_mut().is_some_and(Explorer::back_to_list) {
            self.leave_explorer();
        }
    }
}
