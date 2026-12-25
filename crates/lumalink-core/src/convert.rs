// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! A published mod (a Riivolution pack, a folder laid out as the disc, loose files, a texture pack, a Gecko
//! list...) written as a mod folder in the one form: `luma.json`, each layer's
//! `files/<game path>`, a texture pack's textures in `layers/base/textures/` (decision 3), and the rules of the game the
//! Wii mod set in memory as code that sets them again with the game service (rows_code). Nothing goes into
//! `pre_standard`.
//! The plan (plan.rs) decides where every file goes; this writes it. Each file is first cooked as the game cooks it, so
//! one the game cannot use is named with its reason and left out only when the maker accepts it.

use crate::game_store::GameStore;
use crate::layout::Layout;
use crate::plan::{Layer, Level, Note, Plan, PlannedFile, When};
use crate::say;
use anyhow::{bail, Context, Result};
use nebula_import::cook::overlay::{self, Change};
use nebula_import::cook::overlay_patches::PlanPatches;
use nebula_import::cook::{refuse, Stats};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// What the maker says that the mod itself does not.
#[derive(Clone, Debug, Default)]
pub struct Given {
    /// The mod's name, in place of the pack's title or the file's name.
    pub name: Option<String>,
    /// Who made it, in place of the pack's authors.
    pub authors: Vec<String>,
    /// Write the mod without the files the game cannot use.
    pub accept_losses: bool,
    /// The player's own disc (an image or an extracted folder): the bytes a patch that writes part of a file is applied
    /// to, and the program code patches are compared with.
    pub base: Option<std::path::PathBuf>,
}

/// The line that ends a conversion: what was written, and what to do next (MODQA-017: a code list that is all code
/// to write again is not checked and packed first, but written as LumaScript).
pub fn done_line(folder: &Path, converted: &Converted) -> String {
    if converted.files == 0 && converted.textures == 0 && converted.code_stubs > 0 {
        return say!("LumaLink.Convert.DoneCode", folder = folder.display(), file = crate::code_stubs::FILE);
    }
    say!("LumaLink.Convert.Done", folder = folder.display(), files = converted.files, textures = converted.textures)
}

/// What came of a conversion.
#[derive(Clone, Debug, Default)]
pub struct Converted {
    pub id: String,
    /// Files written under the layers' `files/`.
    pub files: usize,
    /// Textures written under `layers/base/textures/`.
    pub textures: usize,
    /// Files the game cannot use, each with why: left out.
    pub left_out: Vec<(String, String)>,
    /// What the plan and the writing found to say.
    pub notes: Vec<Note>,
    /// Code changes written out for the modder (code_stubs), and the game's numbers the mod's code sets
    /// (numbers_code).
    pub code_stubs: usize,
    pub numbers: usize,
    /// The rules of the game the mod's code sets with the game service (rows_code).
    pub rows: usize,
}

/// A conversion that would leave files out, refused until the maker accepts it (`Given::accept_losses`).
#[derive(Debug)]
pub struct Losses(pub Vec<(String, String)>);

impl std::fmt::Display for Losses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", say!("LumaLink.Convert.Losses", count = self.0.len()))
    }
}

impl std::error::Error for Losses {}

/// A conversion that has nothing to write until the player's game is there: the mod's files stand without their
/// folders, and only the game says where files of their names go. The mod is not refused. Who shows it says how the
/// game is given there (the window's Settings, or `lumalink import` and `--game`).
#[derive(Debug)]
pub struct NeedsGame(pub String);

/// The names of a list said in one line; the rest is "...".
const NAMES_SAID: usize = 5;

impl NeedsGame {
    fn of(input: &Path, files: &[String]) -> Self {
        let mut names = files.iter().take(NAMES_SAID).cloned().collect::<Vec<_>>().join(", ");
        if files.len() > NAMES_SAID {
            names.push_str(", ...");
        }
        NeedsGame(say!("LumaLink.Convert.NeedsGame", path = input.display(), files = names))
    }
}

impl std::fmt::Display for NeedsGame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NeedsGame {}

/// The form's key (manifest key_ok: 1 to 64 of a-z, 0-9, '-', '.', '_', starting with a letter) for a name of the
/// previous engine's (an option's or a choice's id, a layer's name).
pub fn key_of(raw: &str) -> String {
    let mut key: String = raw
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_') { c } else { '-' })
        .collect();
    if !key.starts_with(|c: char| c.is_ascii_lowercase()) {
        key.insert_str(0, "o-");
    }
    key.truncate(64);
    key
}

/// The form's mod id (3 to 64 of a-z, 0-9, '-', '.', starting with a letter) from the plan's (`plan::mod_id`).
pub fn id_of(name: &str) -> String {
    let mut id = crate::plan::mod_id(name).replace('_', "-");
    if !id.starts_with(|c: char| c.is_ascii_lowercase()) {
        id.insert_str(0, "mod-");
    }
    if id.len() < 3 {
        id.push_str("-mod");
    }
    id.truncate(64);
    id.trim_end_matches('-').to_string()
}

/// Keys given out, and for each key asked for again the number its next `-n` is tried from (N-4053: each search
/// started at 2, the square of the repeats).
#[derive(Default)]
struct Taken {
    keys: BTreeSet<String>,
    next: BTreeMap<String, usize>,
}

impl Taken {
    /// A key not given out: `key`, else `key-2`, `key-3`..., the key cut so that each stays 64 characters (manifest
    /// key_ok; N-4053: cut at 60, the thousandth was 65). Keys are ASCII (key_of).
    fn free(&mut self, key: String) -> String {
        if !self.keys.contains(&key) {
            return key;
        }
        let n = self.next.entry(key.clone()).or_insert(2);
        loop {
            let suffix = format!("-{n}");
            let candidate = format!("{}{suffix}", &key[..key.len().min(64 - suffix.len())]);
            if !self.keys.contains(&candidate) {
                return candidate;
            }
            *n += 1;
        }
    }

    fn take(&mut self, key: String) {
        self.keys.insert(key);
    }
}

/// The release a version letter of the previous engine stands for (the disc id's fourth letter), when the form has it
/// as a region (luma_validate::REGIONS: the Korean disc, RMGK01, from format 1.1).
fn region_of(letter: char) -> Option<&'static str> {
    let id = match letter.to_ascii_uppercase() {
        'E' => "RMGE01",
        'P' => "RMGP01",
        'J' => "RMGJ01",
        'K' => "RMGK01",
        _ => return None,
    };
    luma_validate::REGIONS.iter().copied().find(|r| *r == id)
}

/// The plan's options and choices under the form's keys, and the map from the plan's ids to them.
struct Keys {
    options: BTreeMap<String, (String, BTreeMap<String, String>)>,
}

impl Keys {
    fn of(plan: &Plan) -> Keys {
        let mut options = BTreeMap::new();
        let mut taken = Taken::default();
        for option in &plan.options {
            let key = taken.free(key_of(&option.id));
            taken.take(key.clone());
            let mut values = BTreeMap::new();
            let mut used = Taken::default();
            for choice in &option.choices {
                let value = used.free(key_of(&choice.id));
                used.take(value.clone());
                values.insert(choice.id.clone(), value);
            }
            options.insert(option.id.clone(), (key, values));
        }
        Keys { options }
    }

    fn options(&self, plan: &Plan) -> Vec<Value> {
        plan.options
            .iter()
            .map(|option| {
                let (key, values) = &self.options[&option.id];
                let list: Vec<&String> = option.choices.iter().map(|c| &values[&c.id]).collect();
                let names: Map<String, Value> = option.choices.iter().map(|c| (values[&c.id].clone(), Value::from(line(&c.name, &c.id)))).collect();
                let default = values.get(&option.default).or_else(|| list.first().copied()).cloned().unwrap_or_default();
                json!({ "key": key, "kind": "choice", "name": line(&option.name, &option.id), "default": default, "values": list, "value_names": names })
            })
            .collect()
    }

    /// The layer's `when` in the form; Err with the note when it stands for nothing the form can choose.
    fn when(&self, layer: &str, when: &When) -> std::result::Result<Option<Value>, Note> {
        let mut out = Map::new();
        if !when.version.is_empty() {
            let regions: BTreeSet<&str> = when.version.iter().filter_map(|l| region_of(*l)).collect();
            if regions.is_empty() {
                return Err(Note { level: Level::Lost, text: say!("LumaLink.Convert.RegionNone", layer = layer) });
            }
            if regions.len() < luma_validate::REGIONS.len() {
                out.insert("region".into(), json!(regions.into_iter().collect::<Vec<_>>()));
            }
        }
        if !when.option.is_empty() {
            let mut options = Map::new();
            for (id, choices) in &when.option {
                let Some((key, values)) = self.options.get(id) else { continue };
                let chosen: Vec<&String> = choices.iter().filter_map(|c| values.get(c)).collect();
                options.insert(key.clone(), json!(chosen));
            }
            out.insert("option".into(), Value::Object(options));
        }
        Ok((!out.is_empty()).then_some(Value::Object(out)))
    }
}

/// The lowest form the manifest needs, so an older Nebula still takes a converted mod that needs nothing newer:
/// "1.1" when it uses a key 1.1 adds or names the Korean disc (CONTRACT-M1-M2 3), else "1.0".
fn format_needed(fields: &[(&str, Value)]) -> &'static str {
    const KEYS_1_1: [&str; 6] = ["description", "banner", "credits", "categories", "tags", "save_mode"];
    let korean = |v: &Value| v.to_string().contains("RMGK01");
    if fields.iter().any(|(k, v)| KEYS_1_1.contains(k) || korean(v)) {
        "1.1"
    } else {
        "1.0"
    }
}

/// One line of 1 to 64 characters players read (manifest line_ok): the name, else the id it stands for.
fn line(name: &str, fallback: &str) -> String {
    let one: String = name.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(64).collect();
    if one.is_empty() {
        fallback.chars().take(64).collect()
    } else {
        one
    }
}

/// A layer's recognised patches as the game's numbers its code sets.
fn layer_numbers(switches: &BTreeMap<u32, u32>) -> Vec<(&'static str, f64)> {
    switches.iter().filter_map(|(id, number)| crate::known_patches::number(*id, *number)).collect()
}

/// A layer as written: its form name, its `when`, its files and the previous engine's rows.
type OutLayer<'a> = (String, Option<Value>, &'a BTreeMap<String, PlannedFile>, &'a Layer);

/// Files left out: (game path, why).
type LeftOut = Vec<(String, String)>;

fn changes(files: &BTreeMap<String, PlannedFile>) -> Vec<Change> {
    files
        .values()
        .filter(|f| stream_file(f.disc.trim_start_matches('/')).is_none())
        .map(|f| Change { path: f.disc.trim_start_matches('/').to_string(), source: f.host.clone(), merge: false })
        .collect()
}

/// A Wii mod's music: `AudioRes/Stream/<name>.<ending>`, a WAV, FLAC, Ogg Vorbis, BRSTM, BCSTM or BFSTM file (name,
/// ending). The game plays only its own stream form from that folder; a stream sound in the mod's assets plays the file,
/// with its loop, and with `replace` takes the place of the game's track of that name.
fn stream_file(relative: &str) -> Option<(&str, &str)> {
    let folder = "audiores/stream/";
    let rest = relative.get(folder.len()..).filter(|_| relative.get(..folder.len()).is_some_and(|f| f.eq_ignore_ascii_case(folder)))?;
    let (name, ending) = rest.rsplit_once('.')?;
    let sound = nebula_import::cook::modern_audio::is_stream_source(rest) || ending.eq_ignore_ascii_case("flac");
    (sound && !name.is_empty() && !rest.contains('/')).then_some((name, ending))
}

/// A Wii mod's music as a stream sound: its layer, the game path it came from, the file and its description in
/// `assets/`, and what the cook made of it (channels, rate, frames, loop).
struct StreamSound {
    layer: String,
    path: String,
    host: std::path::PathBuf,
    file: String,
    name: String,
    json: Value,
    channels: u32,
    rate: u32,
    frames: u32,
    loop_points: Option<(u32, u32)>,
}

/// The layers' music files as stream sounds, each cooked as the game will cook it; and the ones the cook refuses, as
/// (file, why) pairs, left out as files the cook refuses are.
fn stream_sounds(layers: &[OutLayer], store: Option<&GameStore>) -> Result<(Vec<StreamSound>, LeftOut)> {
    use nebula_import::cook::{budget, sound_effect, store as game_store};
    let (mut made, mut losses) = (Vec::new(), Vec::new());
    let game_stream = |name: &str| store.map(|s| game_store::has_file(&s.path, &format!("AudioRes/Stream/{name}.ast")).unwrap_or(false));
    for (layer, _, files, _) in layers {
        for file in files.values() {
            let relative = file.disc.trim_start_matches('/');
            let Some((name, ending)) = stream_file(relative) else { continue };
            let file_name = format!("{name}.{}", ending.to_ascii_lowercase());
            if crate::source::safe_relative(&file_name).is_none() {
                bail!(say!("LumaLink.Convert.NotAPlace", path = relative));
            }
            let bytes = fs::read(&file.host).with_context(|| say!("LumaLink.CannotRead", path = file.host.display()))?;
            let mut json = json!({ "kind": "stream", "file": file_name });
            if game_stream(name) == Some(true) {
                json["replace"] = Value::from(name);
            }
            let source = |wanted: &str| (wanted == file_name).then(|| bytes.clone());
            let none = |_: &str| None;
            let around = sound_effect::Around { file: &source, game_sound: &none, game_stream: &game_stream, game_sequence: &none };
            let cooked = {
                let _scope = budget::scope(budget::MOD_FILE);
                let _reading = refuse::reading();
                let cooked = sound_effect::cook_sound(&serde_json::to_vec(&json)?, &around);
                refuse::take_notes();
                cooked
            };
            match cooked {
                Ok((files_made, facts)) => {
                    // The stream's header (sound_stream::nstr): channels, rate, frames, looped, loop start, loop end.
                    let header = files_made.first().map(|(_, b)| b.as_slice()).unwrap_or_default();
                    let at = |i: usize| header.get(i * 4..i * 4 + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                    made.push(StreamSound {
                        layer: layer.clone(),
                        path: relative.to_string(),
                        host: file.host.clone(),
                        file: file_name,
                        name: name.to_string(),
                        json,
                        channels: facts.channels,
                        rate: at(2),
                        frames: at(3),
                        loop_points: facts.looped.then(|| (at(5), at(6))),
                    });
                }
                Err(error) => losses.push((relative.to_string(), format!("{error:#}"))),
            }
        }
    }
    Ok((made, losses))
}

/// Writes a stream sound into its layer's assets, and says what it is.
fn write_stream(stream: &StreamSound, building: &Path, notes: &mut Vec<Note>) -> Result<()> {
    let assets = building.join("layers").join(&stream.layer).join("assets");
    fs::create_dir_all(&assets)?;
    let target = assets.join(&stream.file);
    fs::copy(&stream.host, &target).with_context(|| say!("LumaLink.CannotMake", path = target.display()))?;
    let description = assets.join(format!("{}.sound.json", stream.name));
    fs::write(&description, serde_json::to_vec_pretty(&stream.json)?).with_context(|| say!("LumaLink.CannotMake", path = description.display()))?;
    let looping = match stream.loop_points {
        Some((start, end)) => say!("LumaLink.Convert.StreamLoop", start = start, end = end),
        None => say!("LumaLink.Convert.StreamOnce"),
    };
    let (path, name, channels, rate, frames) = (&stream.path, &stream.name, stream.channels, stream.rate, stream.frames);
    let text = if stream.json.get("replace").is_some() {
        say!("LumaLink.Convert.StreamReplaces", path = path, name = name, channels = channels, rate = rate, frames = frames, looping = looping)
    } else {
        say!("LumaLink.Convert.StreamOwn", path = path, name = name, channels = channels, rate = rate, frames = frames, looping = looping)
    };
    notes.push(Note { level: Level::Info, text });
    Ok(())
}

/// Cooks every layer as the game will, to find the files it cannot use: (file, why) pairs.
fn cook_check(layers: &[(String, Vec<Change>)], game_id: &str, store: Option<&GameStore>, scratch: &Path) -> Result<Vec<(String, String)>> {
    // One at a time: the cook's notes and facts are the whole program's.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // What the cook notes and records of each file is taken here: the files it refuses are the list it returns.
    let _reading = refuse::reading();
    let mut failed = Vec::new();
    // A whole file at a path the player's game does not have, of a kind the game finds only at its own paths (a
    // Korean or Chinese disc's language folder, which no release Nebula takes has): the validator refuses it (L302),
    // so it is named and left out here, as a file the cook cannot use is. A source form is the cook's to judge.
    if let Some(store) = store {
        use luma_validate::Store as _;
        let pak = nebula_import::store_view::PakStore::open(&store.path).with_context(|| say!("LumaLink.CannotRead", path = store.path.display()))?;
        for (_, changes) in layers {
            for c in changes {
                let lower = c.path.trim_start_matches('/').to_ascii_lowercase();
                let source = luma_validate::SOURCE_ENDINGS.iter().any(|e| lower.ends_with(e));
                if !source && pak.path(&lower).is_none() && !pak.may_be_new(&lower) {
                    let path = c.path.trim_start_matches('/');
                    failed.push((path.to_string(), say!("LumaLink.Convert.NotInGame", path = path)));
                }
            }
        }
    }
    fs::create_dir_all(scratch)?;
    for (name, changes) in layers.iter().filter(|(_, c)| !c.is_empty()) {
        let mut stats = Stats::default();
        let mut facts = Vec::new();
        let out = scratch.join(format!("{name}.pak"));
        match overlay::write_overlay(game_id, changes, &PlanPatches::default(), store.map(|s| s.path.as_path()), &out, &mut facts, &mut stats) {
            Ok(bad) => failed.extend(bad),
            Err(error) => {
                let why = say!("LumaLink.Convert.LayerFailed", why = format!("{error:#}"));
                failed.extend(changes.iter().map(|c| (c.path.clone(), why.clone())));
            }
        }
        refuse::take_notes();
        refuse::take_facts();
    }
    let _ = fs::remove_dir_all(scratch);
    // A path named twice (left out above, then by the cook too) is said once, with its first reason.
    let mut seen = BTreeSet::new();
    failed.retain(|(path, _)| seen.insert(path.clone()));
    Ok(failed)
}

/// A layer's whole game tables as patches by key (or whole rows, for a table named by place) in `patches` (L303: the
/// one form does not replace a table that has rows); the paths written so (or the game's own, left out), which are not
/// copied as files. A file that reads as no table stays a file, for the validator to name.
fn table_patches(files: &BTreeMap<String, PlannedFile>, failed: &BTreeSet<String>, store: &GameStore, patches: &Path, notes: &mut Vec<Note>) -> Result<BTreeSet<String>> {
    use crate::table_patch::{patch_of, read_table};
    let mut done = BTreeSet::new();
    let mut pak = None;
    for file in files.values() {
        let relative = file.disc.trim_start_matches('/');
        if failed.contains(relative) {
            continue;
        }
        if pak.is_none() {
            pak = Some(nebula_import::store_view::PakStore::open(&store.path).with_context(|| say!("LumaLink.CannotRead", path = store.path.display()))?);
        }
        // A damaged table of the game stops the conversion (named), never passes as "no table".
        let Some(game) = pak.as_ref().map(|p| p.table_ir(relative)).transpose()?.flatten() else { continue };
        let bytes = fs::read(&file.host).with_context(|| say!("LumaLink.CannotRead", path = file.host.display()))?;
        let Ok(mods) = read_table(&bytes) else { continue };
        let patched = match patch_of(relative, &game, &mods, &crate::inspect::ColumnNames::none()) {
            Ok(p) => p,
            Err(why) => {
                notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.TableNotPatched", path = relative, why = why) });
                done.insert(relative.to_string());
                continue;
            }
        };
        done.insert(relative.to_string());
        let Some(patch) = &patched.patch else {
            notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.TableSame", path = relative) });
            continue;
        };
        let Some(safe) = crate::source::safe_relative(relative) else {
            bail!(say!("LumaLink.Convert.NotAPlace", path = relative));
        };
        let target = patches.join(format!("{}.json", safe.display()));
        fs::create_dir_all(target.parent().unwrap_or(patches))?;
        fs::write(&target, serde_json::to_vec_pretty(patch)?).with_context(|| say!("LumaLink.CannotMake", path = target.display()))?;
        let text = if patch.get("rows").is_some() {
            say!("LumaLink.Convert.TableRows", path = relative)
        } else {
            say!("LumaLink.Convert.TablePatched", path = relative, set = patched.set, added = patched.added, removed = patched.removed)
        };
        notes.push(Note { level: Level::Info, text });
        if !patched.lost_columns.is_empty() {
            notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.TableColumnsLost", path = relative, columns = patched.lost_columns.join(", ")) });
        }
        if !patched.repeated.is_empty() {
            notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.TableRepeated", path = relative, keys = patched.repeated.join("; ")) });
        }
    }
    Ok(done)
}

/// A layer's whole message files (`<Language>/MessageData/Message.arc`) as messages merges in `merge` (L303: a file with
/// rows is never replaced), so another mod's lines in the same files stay: the lines each changes, in its language's
/// merge, and its new lines in `MessageData/messages.json` for every language (English words where a language has none
/// of the mod's). Each is applied as the game applies it before it is kept, and a line that does not come back as the
/// mod has it is named. The paths done so, which are not copied as files. A file that reads as no message archive, or a
/// language the game lacks, stays a file, for the validator to name.
fn message_merges(files: &BTreeMap<String, PlannedFile>, failed: &BTreeSet<String>, store: &GameStore, merge: &Path, notes: &mut Vec<Note>) -> Result<BTreeSet<String>> {
    use crate::messages::{self, Archive};
    use nebula_import::cook::store as game_store;
    struct Found {
        language: String,
        path: String,
        mods: messages::Lines,
        game_file: Vec<u8>,
        game_ids: Vec<u8>,
        made: messages::Merge,
    }
    let mut done = BTreeSet::new();
    let mut found = Vec::new();
    for file in files.values() {
        let relative = file.disc.trim_start_matches('/');
        let Some(language) = messages::archive_language(relative).filter(|_| !failed.contains(relative)) else { continue };
        let bytes = fs::read(&file.host).with_context(|| say!("LumaLink.CannotRead", path = file.host.display()))?;
        let Ok(Archive::Lines(mods)) = messages::read_archive(&bytes) else { continue };
        let Ok(game_files) = game_store::read_folder(&store.path, &format!("{language}/MessageData/Message")) else { continue };
        let find = |name: &str| game_files.iter().find(|(p, _)| p.eq_ignore_ascii_case(name)).map(|(_, b)| b.clone());
        let (Some(game_file), Some(game_ids)) = (find("message.bmg"), find("messageid.tbl")) else { continue };
        let game = messages::read_lines(&game_file, &game_ids)?;
        done.insert(relative.to_string());
        // A file with flows of its own (one with none leaves the game's as they are) that differ from the game's.
        if mods.nodes > 0 && (mods.nodes, mods.branches) != (game.nodes, game.branches) {
            notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.MessagesFlows", path = relative) });
        }
        let made = messages::merge_of(&game, &mods);
        found.push(Found { language, path: relative.to_string(), mods, game_file, game_ids, made });
    }
    // English first: its words are the new lines' default.
    found.sort_by_key(|f| !f.language.to_ascii_lowercase().ends_with("english"));
    let languages: Vec<(&str, &[messages::NewLine])> = found.iter().map(|f| (f.language.as_str(), f.made.added.as_slice())).collect();
    let new_lines = messages::new_lines_json(&languages);
    let new_count = new_lines["lines"].as_object().map_or(0, Map::len);
    let mut new_json = (new_count > 0).then(|| serde_json::to_vec_pretty(&new_lines)).transpose()?;
    const NEW_PATH: &str = "MessageData/messages.json";
    // The new lines alone, in each language the mod has a file for: one the game refuses is left out whole.
    if let Some(json) = &new_json {
        if let Some(error) = found.iter().find_map(|f| messages::lines_not_kept(&f.game_file, &f.game_ids, &[json], &f.language, &f.mods).err()) {
            notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.MessagesRefused", path = NEW_PATH, why = format!("{error:#}")) });
            new_json = None;
        }
    }
    for f in &found {
        let changed = (!f.made.changed.is_empty()).then(|| serde_json::to_vec_pretty(&messages::lines_json(&f.made.changed))).transpose()?;
        if changed.is_none() && f.made.added.is_empty() {
            notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.MessagesSame", path = f.path) });
            continue;
        }
        let jsons: Vec<&[u8]> = changed.iter().chain(new_json.iter()).map(Vec::as_slice).collect();
        match messages::lines_not_kept(&f.game_file, &f.game_ids, &jsons, &f.language, &f.mods) {
            Ok(0) => {}
            Ok(count) => notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.MessagesNotKept", path = f.path, count = count) }),
            Err(error) => {
                notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.MessagesRefused", path = f.path, why = format!("{error:#}")) });
                continue;
            }
        }
        if let Some(json) = &changed {
            let Some(safe) = crate::source::safe_relative(&f.path) else {
                bail!(say!("LumaLink.Convert.NotAPlace", path = f.path));
            };
            let target = merge.join(safe).join("message.bmg.json");
            fs::create_dir_all(target.parent().unwrap_or(merge))?;
            fs::write(&target, json).with_context(|| say!("LumaLink.CannotMake", path = target.display()))?;
        }
        let added = if new_json.is_some() { f.made.added.len() } else { 0 };
        notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.MessagesMerged", path = f.path, changed = f.made.changed.len(), added = added) });
    }
    if let Some(json) = &new_json {
        let target = merge.join(NEW_PATH);
        fs::create_dir_all(target.parent().unwrap_or(merge))?;
        fs::write(&target, json).with_context(|| say!("LumaLink.CannotMake", path = target.display()))?;
        let language = found.first().map(|f| f.language.as_str()).unwrap_or_default();
        notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.MessagesNew", count = new_count, language = language) });
    }
    Ok(done)
}

/// The layers' message archives with no ids (no messageid.tbl): in the game such a file stands for all of its
/// language's lines, of which it could find none. (file, why) pairs, left out as files the cook refuses are.
fn message_losses(layers: &[OutLayer]) -> Result<LeftOut> {
    let mut out = Vec::new();
    for (_, _, files, _) in layers {
        for file in files.values() {
            let relative = file.disc.trim_start_matches('/');
            if crate::messages::archive_language(relative).is_none() {
                continue;
            }
            let bytes = fs::read(&file.host).with_context(|| say!("LumaLink.CannotRead", path = file.host.display()))?;
            if let Ok(crate::messages::Archive::NoIds(words)) = crate::messages::read_archive(&bytes) {
                let shown: Vec<String> = words.iter().filter(|w| !w.is_empty()).take(5).map(|w| w.chars().take(60).collect()).collect();
                out.push((relative.to_string(), say!("LumaLink.Convert.MessagesNoIds", words = shown.join(" / "))));
            }
        }
    }
    Ok(out)
}

/// Copies a layer's files the game can use to `<folder>/layers/<layer>/files/<game path>`; the count written.
fn copy_files(files: &BTreeMap<String, PlannedFile>, failed: &BTreeSet<String>, folder: &Path, layer: &str) -> Result<usize> {
    let mut written = 0;
    for file in files.values() {
        let relative = file.disc.trim_start_matches('/');
        if failed.contains(relative) {
            continue;
        }
        let Some(safe) = crate::source::safe_relative(relative) else {
            bail!(say!("LumaLink.Convert.NotAPlace", path = relative));
        };
        let target = folder.join("layers").join(layer).join("files").join(safe);
        fs::create_dir_all(target.parent().unwrap_or(folder))?;
        fs::copy(&file.host, &target).with_context(|| say!("LumaLink.CannotRead", path = file.host.display()))?;
        written += 1;
    }
    Ok(written)
}

/// A texture of a pack the game can take: a `.png` or `.dds`, not a note, not in a folder of another game's.
/// A pack's file the conversion reads: a Dolphin texture of any kind (texture_pack says which it leaves out), or a PNG or
/// DDS of the pack's own naming; not the logo, and nothing under another game's folder.
fn texture_wanted(path: &Path, roots: &[std::path::PathBuf]) -> bool {
    let file = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let dolphin = file.starts_with("tex1_");
    if !(dolphin || file.ends_with(".png") || file.ends_with(".dds")) || file == "logo.png" {
        return false;
    }
    let root = roots.iter().find(|r| path.starts_with(r));
    let relative = root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path);
    !relative.components().any(|part| crate::layout::is_other_game_folder(&part.as_os_str().to_string_lossy()))
}

/// luma.json's text: the form's keys in luma-format 4's order, each value as JSON.
fn manifest_text(fields: &[(&str, Value)]) -> String {
    let lines: Vec<String> = fields
        .iter()
        .map(|(k, v)| {
            let value = serde_json::to_string_pretty(v).expect("JSON").replace('\n', "\n  ");
            format!("  \"{k}\": {value}")
        })
        .collect();
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

/// Writes the mod at `input` as a new mod folder `folder` in the one form.
pub fn convert(input: &Path, folder: &Path, store: Option<&GameStore>, given: &Given) -> Result<Converted> {
    if folder.exists() {
        bail!(say!("LumaLink.AlreadyThere", path = folder.display()));
    }
    if let Some(base) = &given.base {
        crate::source::check_base_game(base)?;
    }
    let game_id = store.map_or(crate::plan::ANY_VERSION, |s| s.game_id.as_str());
    let work = tempfile::tempdir()?;
    // The player's own bytes for partial patches and the program: the disc named, else the imported game's record.
    if let Some(store) = store {
        crate::source::base_from_store(&store.path);
    }
    if given.base.is_some() {
        crate::source::set_base_game(given.base.clone());
    }
    crate::plan::set_work(Some(work.path().join("spliced")));
    let root = crate::source::open(input, work.path());
    let built = root.and_then(|root| {
        let mut layout = Layout::of(&root);
        // Resource packs inside the mod: unpacked, and read with the texture pack (their textures first).
        if !layout.resource_packs.is_empty() {
            let mut also = Vec::new();
            for (index, archive) in layout.resource_packs.iter().enumerate() {
                let folder = crate::source::open(archive, &work.path().join("resource-packs").join(index.to_string()))?;
                let shown = archive.strip_prefix(&root).unwrap_or(archive).to_string_lossy().replace('\\', "/");
                also.push((folder, format!("{shown}/")));
            }
            layout.pack = crate::texture_pack::scan_with(&root, &also);
        }
        let plan = crate::plan::build(&layout, game_id, store)?;
        Ok((layout, plan))
    });
    let finished = built.and_then(|(layout, plan)| made_from(input, folder, &layout, &plan, store, given));
    crate::plan::set_work(None);
    crate::source::clear_base(store.is_some(), given.base.is_some());
    finished
}

/// The mod folder written from the plan, staged beside it and renamed into place.
fn made_from(input: &Path, folder: &Path, layout: &Layout, plan: &Plan, store: Option<&GameStore>, given: &Given) -> Result<Converted> {
    // The folders above it that are not there yet are made, as `new` makes them, and taken away again when no mod
    // comes of it (N-4069: the staging folder beside it was made in a parent that was not there, a bare system error).
    let parent = folder.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let missing: Vec<&Path> = parent.ancestors().take_while(|p| !p.as_os_str().is_empty() && !p.exists()).collect();
    fs::create_dir_all(parent).with_context(|| say!("LumaLink.CannotMake", path = parent.display()))?;
    let made = (|| {
        let staging = tempfile::tempdir_in(parent).with_context(|| say!("LumaLink.CannotMake", path = folder.display()))?;
        let mut out = write(input, layout, plan, store, staging.path(), given)?;
        // The report, with every note: the plan's first, as the caller gets them.
        out.notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.Report", file = crate::convert_report::FILE) });
        let notes: Vec<Note> = plan.notes.iter().chain(&out.notes).cloned().collect();
        let manifest: Value = fs::read(staging.path().join("luma.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let from = input.file_name().map_or_else(|| input.display().to_string(), |n| n.to_string_lossy().into_owned());
        let report = staging.path().join(crate::convert_report::FILE);
        fs::create_dir_all(staging.path().join("source"))?;
        fs::write(&report, crate::convert_report::text(&from, &manifest, &out, &notes)).with_context(|| say!("LumaLink.CannotMake", path = report.display()))?;
        fs::rename(staging.path(), folder).or_else(|_| copy_tree(staging.path(), folder)).with_context(|| say!("LumaLink.CannotMake", path = folder.display()))?;
        Ok(out)
    })();
    let mut out = match made {
        Ok(out) => out,
        Err(error) => {
            for p in missing {
                let _ = fs::remove_dir(p);
            }
            return Err(error);
        }
    };
    out.notes.splice(0..0, plan.notes.iter().cloned());
    Ok(out)
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(from) {
        let entry = entry?;
        let target = to.join(entry.path().strip_prefix(from)?);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// The folder's contents, written into `building` (empty).
pub fn write(input: &Path, layout: &Layout, plan: &Plan, store: Option<&GameStore>, building: &Path, given: &Given) -> Result<Converted> {
    let mut out = Converted::default();
    let keys = Keys::of(plan);
    // The cook's store names a disc: the player's, or the first release's when no game is given (nothing is read from it).
    let game_id = store.map_or("RMGE01", |s| s.game_id.as_str());

    // Layers: base, then the plan's, under the form's names.
    let mut names = Taken::default();
    names.take("base".to_string());
    let mut layers: Vec<OutLayer> = Vec::new();
    let mut numbers: Vec<crate::numbers_code::LayerNumbers> = Vec::new();
    let base = Layer { object_changes: plan.object_changes.clone(), comet_limits: plan.comet_limits.clone(), player_constants: plan.player_constants.clone(), ..Layer::default() };
    layers.push(("base".into(), None, &plan.files, &base));
    numbers.push(crate::numbers_code::LayerNumbers { layer: "base".into(), when: None, numbers: layer_numbers(&plan.native_patches) });
    for layer in &plan.layers {
        let name = names.free(key_of(&layer.name));
        match keys.when(&name, &layer.when) {
            Ok(when) => {
                names.take(name.clone());
                numbers.push(crate::numbers_code::LayerNumbers { layer: name.clone(), when: when.clone(), numbers: layer_numbers(&layer.switches) });
                layers.push((name, when, &layer.files, layer));
            }
            Err(note) => out.notes.push(note),
        }
    }

    // The files the game cannot use, found by cooking each layer as it will.
    let jobs: Vec<(String, Vec<Change>)> = layers.iter().map(|(n, _, files, _)| (n.clone(), changes(files))).collect();
    let mut failed = cook_check(&jobs, game_id, store, &building.join(".checking"))?;
    let (streams, stream_losses) = stream_sounds(&layers, store)?;
    for loss in message_losses(&layers)?.into_iter().chain(stream_losses) {
        if !failed.iter().any(|(path, _)| *path == loss.0) {
            failed.push(loss);
        }
    }
    if !failed.is_empty() && !given.accept_losses {
        return Err(Losses(failed).into());
    }
    let failed_paths: BTreeSet<String> = failed.iter().map(|(p, _)| p.clone()).collect();
    out.left_out = failed;
    for (name, _, files, _) in &layers {
        let mut skip = failed_paths.clone();
        if let Some(store) = store {
            skip.extend(table_patches(files, &failed_paths, store, &building.join("layers").join(name).join("patches"), &mut out.notes)?);
            skip.extend(message_merges(files, &failed_paths, store, &building.join("layers").join(name).join("merge"), &mut out.notes)?);
        }
        skip.extend(streams.iter().filter(|s| s.layer == *name).map(|s| s.path.clone()));
        out.files += copy_files(files, &skip, building, name)?;
        for stream in streams.iter().filter(|s| s.layer == *name) {
            write_stream(stream, building, &mut out.notes)?;
        }
    }

    // A texture pack: its textures under the game's names, in the base layer (decision 3).
    let pack = layout.pack.as_ref();
    if let Some(pack) = pack {
        let names = store.map(|s| crate::texture_pack::store_names(&s.path)).unwrap_or_default();
        // A resource pack's textures before the loose ones, as when Dolphin installs the pack.
        let mut roots: Vec<(std::path::PathBuf, String)> = pack.also.clone();
        roots.push((pack.folder.clone(), String::new()));
        let folders: Vec<std::path::PathBuf> = roots.iter().map(|(f, _)| f.clone()).collect();
        let made = crate::texture_pack::convert_into(&roots, &names, &building.join("layers/base/textures"), move |p| texture_wanted(p, &folders))?;
        if !made.left_out.is_empty() && !given.accept_losses {
            return Err(Losses(made.left_out).into());
        }
        out.textures = made.written;
        out.left_out.extend(made.left_out);
        if !made.kept.is_empty() {
            out.notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.TexturesKept", count = made.kept.len()) });
        }
        if !made.shadowed.is_empty() {
            out.notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.TexturesShadowed", count = made.shadowed.len()) });
        }
    }

    // The rules the Wii mod set in the game's tables: the whole mod's, and each layer's. The mod's code sets them again.
    let mod_rows = crate::rows_code::ModRows { galaxies: &plan.new_galaxies, event_flags: &plan.event_flags, comet_schedule: Some(&plan.comet_schedule) };
    let layer_rows: Vec<crate::rows_code::LayerRows> = layers
        .iter()
        .map(|(n, when, _, l)| crate::rows_code::LayerRows { layer: n.clone(), when: when.clone(), object_changes: &l.object_changes, comet_limits: &l.comet_limits, player_constants: &l.player_constants })
        .collect();
    let has_code = crate::rows_code::any(&mod_rows, &layer_rows) || numbers.iter().any(|l| !l.numbers.is_empty());
    // A mod that adds galaxies, or brought a save of its own, plays on a save of its own (luma.json 1.1 save_mode).
    let save_mode = (plan.save_folder.is_some() || plan.adds_galaxy).then_some(if plan.save_clone { "copy" } else { "own" });
    if save_mode.is_some() && plan.save_folder.as_ref().is_some_and(|s| s.is_dir()) {
        out.notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.SaveFiles") });
    }

    // A layer with nothing in it is left out of the list (the validator wants each listed layer's folder); its rules,
    // if any, are in the code, which tests its `when` itself.
    let listed: Vec<Value> = layers
        .iter()
        .filter(|(n, _, _, _)| building.join("layers").join(n).is_dir())
        .map(|(n, when, _, _)| match when {
            Some(when) => json!({ "name": n, "when": when }),
            None => json!({ "name": n }),
        })
        .collect();
    // A code list whose codes are all to write again still gives the modder their starting points (MODQA-017).
    let has_stubs = !plan.unknown_code.is_empty() || !plan.named_codes.is_empty();
    if listed.is_empty() && !has_code && !has_stubs {
        // A Riivolution pack for another disc, or a texture pack of another game's names only.
        let other = plan.for_another_game.clone().or_else(|| pack.filter(|p| p.textures == 0).and_then(|p| p.other_games.keys().next().cloned()));
        if let Some(other) = other {
            bail!(say!("LumaLink.Convert.OtherGame", path = input.display(), game = other));
        }
        // Files that only wait for the player's game are no files the game cannot use.
        let waits = (!plan.needs_game.is_empty()).then(|| NeedsGame::of(input, &plan.needs_game));
        // Every file was left out: each is said with what left it out (a layer the cook could not write, say), not
        // only that nothing remains.
        let mut said = waits.as_ref().map_or_else(|| say!("LumaLink.Convert.Nothing", path = input.display()), |w| w.0.clone());
        for (path, why) in &out.left_out {
            said.push_str("\n  ");
            said.push_str(&say!("LumaLink.Convert.LeftOut", path = path, why = why));
        }
        if waits.is_some() {
            return Err(NeedsGame(said).into());
        }
        bail!(said);
    }

    // About the mod.
    let file_name = crate::source::mod_name(input);
    let shown = given
        .name
        .clone()
        .or_else(|| pack.map(|p| p.title.clone()).filter(|t| !t.trim().is_empty()))
        .or_else(|| layout.preset_name.clone())
        .unwrap_or(file_name);
    let name = line(&shown, "mod");
    out.id = id_of(&name);
    // The code patches with no setting: each with its game function and a hook to start from, for the modder.
    if let Some((text, count)) = crate::code_stubs::text(&name, &plan.unknown_code, &plan.named_codes) {
        let path = building.join(crate::code_stubs::FILE);
        fs::create_dir_all(building.join("source"))?;
        fs::write(&path, text).with_context(|| say!("LumaLink.CannotMake", path = path.display()))?;
        out.notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.CodeStubs", count = count, file = crate::code_stubs::FILE) });
        out.code_stubs = count;
    }
    // The code patches that are the game's numbers: the mod's code sets them.
    let made = crate::numbers_code::text(&name, &numbers);
    for layer in &made.untested {
        out.notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.NumbersUntested", layer = layer) });
    }
    if let Some(program) = &made.program {
        let path = building.join(crate::numbers_code::FILE);
        fs::create_dir_all(building.join("source"))?;
        fs::write(&path, program).with_context(|| say!("LumaLink.CannotMake", path = path.display()))?;
        out.notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.NumbersCode", count = made.count, file = crate::numbers_code::FILE) });
        out.numbers = made.count;
    }
    // The rules of the game the Wii mod set: the mod's code sets them with the game service at its start.
    let rows_made = crate::rows_code::text(&name, &mod_rows, &layer_rows);
    for layer in &rows_made.untested {
        out.notes.push(Note { level: Level::Lost, text: say!("LumaLink.Convert.RowsUntested", layer = layer) });
    }
    if let Some(program) = &rows_made.program {
        let path = building.join(crate::rows_code::FILE);
        fs::create_dir_all(building.join("source"))?;
        fs::write(&path, program).with_context(|| say!("LumaLink.CannotMake", path = path.display()))?;
        out.notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.RowsCode", count = rows_made.count, file = crate::rows_code::FILE) });
        out.rows = rows_made.count;
    }
    let summary = pack
        .map(|p| p.description.lines().next().unwrap_or("").trim().chars().take(200).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| name.clone());
    let mut authors: Vec<String> = if given.authors.is_empty() { pack.map(|p| p.authors.clone()).unwrap_or_default() } else { given.authors.clone() };
    authors.retain(|a| !a.trim().is_empty());
    authors.truncate(16);
    if authors.is_empty() {
        authors.push(say!("LumaLink.Convert.AuthorUnknown"));
        out.notes.push(Note { level: Level::Info, text: say!("LumaLink.Convert.NoAuthors") });
    }
    let version = pack.map(|p| p.version.trim().to_string()).filter(|v| luma_validate::semver::Version::parse(v).is_some()).unwrap_or_else(|| "1.0.0".to_string());
    let mut fields: Vec<(&str, Value)> = vec![
        ("format", "1.0".into()),
        ("id", out.id.clone().into()),
        ("version", version.into()),
        ("name", name.into()),
        ("summary", summary.into()),
        ("authors", authors.into()),
        ("game", json!({ "id": "RMG" })),
        ("nebula", format!(">={}", crate::targets::floor()).into()),
    ];
    if let Some(home) = pack.map(|p| p.homepage.clone()).filter(|h| h.starts_with("https://")) {
        fields.push(("links", json!({ "home": home })));
    }
    if let Some(logo) = pack.and_then(|p| p.logo.as_ref()) {
        fs::create_dir_all(building.join("media"))?;
        if fs::copy(logo, building.join("media/icon.png")).is_ok() {
            fields.push(("icon", "media/icon.png".into()));
        }
    }
    if !plan.options.is_empty() {
        fields.push(("options", Value::Array(keys.options(plan))));
    }
    fields.push(("layers", Value::Array(listed)));
    // After the 1.0 keys, in the format's order.
    if let Some(mode) = save_mode {
        fields.push(("save_mode", mode.into()));
    }
    let format = format_needed(&fields);
    fields[0].1 = format.into();
    fs::write(building.join("luma.json"), manifest_text(&fields))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, relative: &str, bytes: &[u8]) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// A 16-bit mono WAV at 32000 Hz of `frames` frames, with a `smpl` loop from `start` to `last` (inclusive).
    fn wav(frames: u32, start: u32, last: u32) -> Vec<u8> {
        let mut fmt = Vec::new();
        for (value, width) in [(1u32, 2), (1, 2), (32000, 4), (64000, 4), (2, 2), (16, 2)] {
            fmt.extend(&value.to_le_bytes()[..width]);
        }
        let data: Vec<u8> = (0..frames).flat_map(|i| (((i % 64) as i16 - 32) * 400).to_le_bytes()).collect();
        let mut smpl = vec![0u8; 36];
        smpl[28..32].copy_from_slice(&1u32.to_le_bytes());
        for value in [0u32, 0, start, last, 0, 0] {
            smpl.extend(value.to_le_bytes());
        }
        let mut body = b"WAVE".to_vec();
        for (kind, chunk) in [(b"fmt ", fmt), (b"data", data), (b"smpl", smpl)] {
            body.extend(kind);
            body.extend((chunk.len() as u32).to_le_bytes());
            body.extend(chunk);
        }
        let mut out = b"RIFF".to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    /// A Wii mod's music in the game's stream folder becomes a stream sound in the mod's assets, its loop kept to the
    /// frame; one the cook can't read is a loss like any other.
    #[test]
    fn a_wii_mods_music_becomes_a_stream_sound_with_its_loop() {
        assert_eq!(stream_file("AudioRes/Stream/Song.brstm"), Some(("Song", "brstm")));
        assert_eq!(stream_file("audiores/stream/Song.FLAC"), Some(("Song", "FLAC")));
        assert_eq!(stream_file("AudioRes/Stream/Song.ast"), None, "the game's own form stays a file");
        assert_eq!(stream_file("AudioRes/Stream/more/Song.wav"), None);
        assert_eq!(stream_file("AudioRes/Seqs/Song.wav"), None);
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Music");
        put(&source, "files/AudioRes/Stream/QaLoop.wav", &wav(4000, 1000, 2999));
        let folder = dir.path().join("out");
        let given = Given { authors: vec!["Someone".into()], ..Given::default() };
        let done = convert(&source, &folder, None, &given).unwrap();
        let assets = folder.join("layers/base/assets");
        assert_eq!(fs::read(assets.join("QaLoop.wav")).unwrap(), wav(4000, 1000, 2999));
        let description: Value = serde_json::from_slice(&fs::read(assets.join("QaLoop.sound.json")).unwrap()).unwrap();
        assert_eq!(description, json!({ "kind": "stream", "file": "QaLoop.wav" }));
        assert!(!folder.join("layers/base/files/AudioRes").exists(), "not also a file the game can't use");
        let said: Vec<&str> = done.notes.iter().map(|n| n.text.as_str()).collect();
        let loop_note = say!("LumaLink.Convert.StreamLoop", start = 1000, end = 3000);
        assert!(said.iter().any(|t| t.contains("AudioRes/Stream/QaLoop.wav") && t.contains(&loop_note)), "{said:?}");
        let report = luma_validate::validate(&luma_validate::Input {
            source: luma_validate::Source::Folder(&folder),
            game: None,
            installed: &[],
            platforms: &luma_validate::PLATFORMS,
            options: None,
            position: None,
        });
        let errors: Vec<_> = report.findings.iter().filter(|f| f.level == luma_validate::Level::Error).collect();
        assert!(errors.is_empty(), "{errors:?}");
        // A loop past the music's end: the cook refuses it, so convert names it and writes nothing.
        put(&source, "files/AudioRes/Stream/Broken.wav", &wav(4000, 1000, 5000));
        let error = convert(&source, &dir.path().join("out2"), None, &given).unwrap_err();
        let Some(Losses(lost)) = error.downcast_ref::<Losses>() else { panic!("{error:#}") };
        assert_eq!(lost.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["AudioRes/Stream/Broken.wav"]);
        assert!(!dir.path().join("out2").exists());
    }

    #[test]
    fn keys_and_ids_are_the_forms() {
        assert_eq!(key_of("Hard Mode!"), "hard-mode-");
        assert_eq!(key_of("2x"), "o-2x");
        assert_eq!(id_of("HD"), "hd-mod");
        assert_eq!(id_of("2D Mario"), "mod-2d-mario");
        // N-4053: a key given out again and again stays 64 characters, each one other.
        let mut taken = Taken::default();
        let long = key_of(&"a".repeat(70));
        for _ in 0..1_200 {
            let key = taken.free(long.clone());
            assert!(key.len() <= 64 && !taken.keys.contains(&key), "{key}");
            taken.take(key);
        }
        assert!(taken.keys.contains(&format!("{}-1200", "a".repeat(59))));
        let key = key_of("Ünïcode");
        assert!(key.starts_with(|c: char| c.is_ascii_lowercase()) && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-._".contains(&b)), "{key}");
    }

    #[test]
    fn a_riivolution_pack_becomes_the_one_form_and_the_validator_passes_it() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Pack");
        put(&source, "riivolution/pack.xml", br#"<wiidisc version="1"><id game="RMG"/><options><section name="Pack">
  <option name="Look"><choice name="Night Sky"><patch id="night"/></choice><choice name="Day"><patch id="day"/></choice></option></section></options>
  <patch id="night"><file disc="/StageData/note.txt.bin" external="/Pack/note.txt.bin" create="true"/></patch>
  <patch id="day"><file disc="/StageData/day.txt.bin" external="/Pack/note.txt.bin" create="true"/></patch></wiidisc>"#);
        put(&source, "Pack/note.txt.bin", b"hello");
        let folder = dir.path().join("out");
        let given = Given { authors: vec!["Someone".into()], accept_losses: true, ..Given::default() };
        let done = convert(&source, &folder, None, &given).unwrap();
        let text = fs::read_to_string(folder.join("luma.json")).unwrap();
        let manifest: Value = serde_json::from_str(&text).unwrap();
        assert!(manifest.get("save_mode").is_none() && manifest.pointer("/pre_standard/save").is_none(), "{text}");
        assert_eq!(format_needed(&[("format", "1.0".into()), ("save_mode", "own".into())]), "1.1");
        // Nothing 1.1 adds: the older form, which every Nebula 2 reads.
        assert_eq!(manifest["format"], "1.0", "{text}");
        assert_eq!(format_needed(&[("format", "1.0".into()), ("layers", json!([{"name": "kr", "when": {"region": ["RMGK01"]}}]))]), "1.1");
        assert_eq!(manifest["authors"], json!(["Someone"]));
        assert_eq!(manifest["nebula"], json!(format!(">={}", crate::targets::floor())));
        assert_eq!(manifest["options"][0]["kind"], "choice", "{text}");
        let report = luma_validate::validate(&luma_validate::Input {
            source: luma_validate::Source::Folder(&folder),
            game: None,
            installed: &[],
            platforms: &luma_validate::PLATFORMS,
            options: None,
            position: None,
        });
        let errors: Vec<_> = report.findings.iter().filter(|f| f.level == luma_validate::Level::Error).collect();
        assert!(errors.is_empty(), "{errors:?}\n{text}\n{:?}", done.left_out);
    }

    /// A `<file>` that writes part of a disc file (offset, fileoffset, length, resize="false") is applied to the
    /// player's own bytes of it, from the disc named with `--base`, and the result is set whole. Without the game's
    /// bytes it is named as lost, with how to give them.
    #[test]
    fn a_patch_of_part_of_a_file_is_applied_to_the_games_own_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Pack");
        put(&source, "riivolution/pack.xml", br#"<wiidisc version="1"><id game="RMG"/><options><section name="Pack">
  <option name="On"><choice name="Enabled"><patch id="on"/></choice></option></section></options>
  <patch id="on"><file disc="/StageData/Part.bin" external="/Pack/new.bin" offset="2" fileoffset="1" length="3" resize="false"/></patch></wiidisc>"#);
        put(&source, "Pack/new.bin", b"xABCx");
        let disc = dir.path().join("disc");
        put(&disc, "sys/main.dol", b"program");
        put(&disc, "files/StageData/Part.bin", b"0123456789");
        let given = Given { authors: vec!["Someone".into()], accept_losses: true, base: Some(disc.clone()), ..Given::default() };
        let folder = dir.path().join("out");
        let done = convert(&source, &folder, None, &given).unwrap();
        assert_eq!(fs::read(folder.join("layers/base/files/StageData/Part.bin")).unwrap(), b"01ABC56789", "{:?}", done.notes);
        assert!(done.notes.iter().any(|n| n.text == say!("LumaLink.Plan.PatchedPart", path = "/StageData/Part.bin", bytes = 3, offset = "0x2")), "{:?}", done.notes);
        // The report names it too, beside the mod's source.
        let report = fs::read_to_string(folder.join(crate::convert_report::FILE)).unwrap();
        assert!(report.contains("/StageData/Part.bin: 3 "), "{report}");
        assert!(report.starts_with(&format!("# {}", say!("LumaLink.Report.Title", name = "Pack"))), "{report}");
        // No disc named and no imported game: lost, with what to do.
        let given = Given { authors: vec!["Someone".into()], accept_losses: true, ..Given::default() };
        put(&source, "Pack/whole.bin", b"whole");
        fs::write(source.join("riivolution/pack.xml"), br#"<wiidisc version="1"><id game="RMG"/><options><section name="Pack">
  <option name="On"><choice name="Enabled"><patch id="on"/></choice></option></section></options>
  <patch id="on"><file disc="/StageData/Part.bin" external="/Pack/new.bin" offset="2" fileoffset="1" length="3" resize="false"/>
  <file disc="/StageData/note.txt.bin" external="/Pack/whole.bin" create="true"/></patch></wiidisc>"#).unwrap();
        let done = convert(&source, &dir.path().join("out2"), None, &given).unwrap();
        assert!(done.notes.iter().any(|n| n.level == Level::Lost && n.text == say!("LumaLink.Plan.PartNoBase", path = "/StageData/Part.bin")), "{:?}", done.notes);
        // MODQA-019: a --base that can't be read stops the conversion before anything is written.
        let given = Given { authors: vec!["Someone".into()], accept_losses: true, base: Some(dir.path().join("no-disc.iso")), ..Given::default() };
        let error = convert(&source, &dir.path().join("out3"), None, &given).unwrap_err();
        assert!(format!("{error:#}").contains(&say!("LumaLink.Source.NotThisGame", path = dir.path().join("no-disc.iso").display())), "{error:#}");
        assert!(!dir.path().join("out3").exists());
        let given = Given { authors: vec!["Someone".into()], accept_losses: true, base: Some(source.join("Pack")), ..Given::default() };
        assert!(convert(&source, &dir.path().join("out4"), None, &given).is_err(), "a folder that isn't a game");
    }

    #[test]
    fn splices_follow_riivolution() {
        use crate::plan::splice;
        // resize="false": the file keeps its size; bytes past its end are not written.
        assert_eq!(splice(b"0123456789", b"xABCx", 2, 1, 3, false).unwrap(), b"01ABC56789");
        assert_eq!(splice(b"0123", b"ABCDEF", 2, 0, 0, false).unwrap(), b"01AB");
        // resize (Riivolution's default): the file ends where the written bytes end.
        assert_eq!(splice(b"0123456789", b"AB", 4, 0, 0, true).unwrap(), b"0123AB");
        assert_eq!(splice(b"01", b"AB", 4, 0, 0, true).unwrap(), b"01\0\0AB");
        // A length past the external file's end, or a fileoffset past it: nothing.
        assert!(splice(b"0123", b"AB", 0, 0, 3, false).is_none());
        assert!(splice(b"0123", b"AB", 0, 3, 0, false).is_none());
        // Zero bytes from the very end: the file as it was.
        assert_eq!(splice(b"0123", b"AB", 1, 2, 0, false).unwrap(), b"0123");
    }

    #[test]
    fn a_file_the_cook_refuses_is_left_out_and_what_the_cook_said_of_it_is_taken() {
        // An empty wave archive (as the corpus's Peach and Rosalina mods ship one): the cook refuses it and records the
        // refusal; the check takes what it records, so nothing is left on the thread for a later cook to find.
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Pack");
        put(&source, "riivolution/pack.xml", br#"<wiidisc version="1"><id game="RMG"/><options><section name="Pack">
  <option name="On"><choice name="Enabled"><patch id="on"/></choice></option></section></options>
  <patch id="on"><folder external="/Pack/AudioRes" disc="/AudioRes" recursive="true" create="true"/>
  <file disc="/StageData/note.txt.bin" external="/Pack/note.txt.bin" create="true"/></patch></wiidisc>"#);
        put(&source, "Pack/AudioRes/Waves/Empty_0.aw", b"");
        put(&source, "Pack/note.txt.bin", b"hello");
        let folder = dir.path().join("out");
        let given = Given { authors: vec!["Someone".into()], accept_losses: true, ..Given::default() };
        let done = convert(&source, &folder, None, &given).unwrap();
        let left: Vec<&str> = done.left_out.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(left, ["AudioRes/Waves/Empty_0.aw"], "{:?}", done.left_out);
        assert!(!folder.join("layers/base/files/AudioRes/Waves/Empty_0.aw").exists());
        assert!(folder.join("layers/base/files/StageData/note.txt.bin").is_file());
        assert!(refuse::take_facts().is_empty() && refuse::take_notes().is_empty());
        // When that file is all there is, what left it out is said with "nothing can be used".
        fs::remove_file(source.join("Pack/note.txt.bin")).unwrap();
        fs::write(source.join("riivolution/pack.xml"), br#"<wiidisc version="1"><id game="RMG"/><options><section name="Pack">
  <option name="On"><choice name="Enabled"><patch id="on"/></choice></option></section></options>
  <patch id="on"><folder external="/Pack/AudioRes" disc="/AudioRes" recursive="true" create="true"/></patch></wiidisc>"#).unwrap();
        let error = convert(&source, &dir.path().join("none"), None, &given).unwrap_err().to_string();
        assert!(error.contains(&say!("LumaLink.Convert.LeftOut", path = "AudioRes/Waves/Empty_0.aw", why = "")) && error.contains(&done.left_out[0].1), "{error}");
        assert!(!dir.path().join("none").exists());
        // N-4069: the folders above it that were made for it are taken away again.
        assert!(convert(&source, &dir.path().join("x/y/none"), None, &given).is_err());
        assert!(!dir.path().join("x").exists());
    }

    /// An archive of loose files with no game given is not refused: the conversion waits for the player's game and names
    /// the files. Said only of files a game may have by themselves: an archive with none, and one whose files the game
    /// given has none of, still have nothing the game can use.
    #[test]
    fn loose_files_wait_for_the_game_and_are_not_refused() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let archive = |name: &str, files: &[&str]| {
            let path = dir.path().join(name);
            let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            for file in files {
                zip.start_file(*file, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(b"made up").unwrap();
            }
            zip.finish().unwrap();
            path
        };
        let given = Given { authors: vec!["Someone".into()], accept_losses: true, ..Given::default() };
        let out = dir.path().join("out");
        // Its archives alone at the top, in a folder of the mod's own, or in `files` without the disc's folders.
        for (name, files, said) in [
            ("top.zip", &["Kuribo.arc", "Peach.arc", "readme.txt"][..], "Kuribo.arc, Peach.arc"),
            ("own.zip", &["My Mod/Kuribo.arc", "My Mod/preview.png"], "Kuribo.arc"),
            ("files.zip", &["files/Kuribo.arc"], "Kuribo.arc"),
            ("many.zip", &["a.arc", "b.szs", "c.ast", "d.aw", "e.thp", "f.arc", "g.arc"], "a.arc, b.szs, c.ast, d.aw, e.thp, ..."),
        ] {
            let mod_file = archive(name, files);
            let error = convert(&mod_file, &out, None, &given).unwrap_err();
            let needs = error.downcast_ref::<NeedsGame>().unwrap_or_else(|| panic!("{name}: {error:#}"));
            assert_eq!(needs.to_string(), say!("LumaLink.Convert.NeedsGame", path = mod_file.display(), files = said), "{name}");
            assert!(!out.exists());
        }
        // Nothing of use at all, with no game either: the mod has nothing for any game.
        let nothing = archive("nothing.zip", &["readme.txt", "preview.png", "song.mp3"]);
        let error = convert(&nothing, &out, None, &given).unwrap_err();
        assert!(error.downcast_ref::<NeedsGame>().is_none(), "{error:#}");
        assert_eq!(error.to_string(), say!("LumaLink.Convert.Nothing", path = nothing.display()));
        // The game given, with no file of these names: nothing of the mod can be used.
        let source = dir.path().join("Strange");
        put(&source, "NotInTheGame.arc", b"made up");
        let game = GameStore::from_paths("RMGE01", &["ObjectData", "ObjectData/Kuribo.arc"]);
        let layout = Layout::of(&source);
        let plan = crate::plan::build(&layout, "RMGE01", Some(&game)).unwrap();
        let error = made_from(&source, &out, &layout, &plan, None, &given).map(|_| ()).unwrap_err();
        assert!(error.downcast_ref::<NeedsGame>().is_none(), "{error:#}");
        assert_eq!(error.to_string(), say!("LumaLink.Convert.Nothing", path = source.display()));
    }

    /// Loose files beside properly placed ones, with no game given: the placed ones are converted, and each loose one is
    /// named with what it waits for; it is never written beside the disc's folders, where the game reads nothing.
    #[test]
    fn loose_files_beside_placed_ones_are_named_and_the_rest_converts() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Mixed");
        put(&source, "StageData/note.txt.bin", b"hello");
        put(&source, "Kuribo.arc", b"made up");
        let given = Given { authors: vec!["Someone".into()], accept_losses: true, ..Given::default() };
        let out = dir.path().join("out");
        let done = convert(&source, &out, None, &given).unwrap();
        assert!(done.notes.iter().any(|n| n.level == Level::Lost && n.text == say!("LumaLink.Plan.LooseFile", name = "Kuribo.arc")), "{:?}", done.notes);
        assert!(out.join("layers/base/files/StageData/note.txt.bin").is_file());
        assert!(!out.join("layers/base/files/Kuribo.arc").exists());
    }

    /// N-4069: a mod is converted into a folder whose parent is not there yet, as `new` makes one. Before, the staging
    /// folder beside it could not be made: the system's bare error.
    #[test]
    fn a_mod_is_converted_where_its_parent_is_not_there_yet() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Pack");
        put(&source, "riivolution/pack.xml", br#"<wiidisc version="1"><id game="RMG"/><options><section name="Pack">
  <option name="On"><choice name="Enabled"><patch id="on"/></choice></option></section></options>
  <patch id="on"><file disc="/StageData/note.txt.bin" external="/Pack/note.txt.bin" create="true"/></patch></wiidisc>"#);
        put(&source, "Pack/note.txt.bin", b"hello");
        let folder = dir.path().join("mods/more/out");
        let given = Given { authors: vec!["Someone".into()], accept_losses: true, ..Given::default() };
        convert(&source, &folder, None, &given).unwrap();
        assert!(folder.join("luma.json").is_file() && folder.join("layers/base/files/StageData/note.txt.bin").is_file());
        assert_eq!(fs::read_dir(dir.path().join("mods/more")).unwrap().count(), 1, "nothing left beside it");
    }
}
