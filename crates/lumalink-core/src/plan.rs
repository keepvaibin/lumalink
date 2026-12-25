// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Decides where every file of a mod goes, and says why for each thing it does not use.

use crate::game_store::GameStore;
use crate::known_patches;
use crate::say;
use crate::layout::{self, Layout, PatchFile};
use crate::riivolution::{self, Disc, FilePatch, FolderPatch, MemoryPatch};
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// One file the mod sets.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlannedFile {
    pub disc: String,
    pub host: PathBuf,
}

/// How serious a note is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Level {
    /// Information only.
    Info,
    /// Part of the mod does not reach the game.
    Lost,
    /// The mod cannot be used.
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Note {
    pub level: Level,
    pub text: String,
}

/// A code patch with no native version.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UnknownCode {
    /// In the first release (RMGE01): where the game's functions are known.
    pub address: u32,
    pub bytes: usize,
    pub kind: &'static str,
    /// The release the patch is for (its disc id's fourth letter), and the address as the patch gives it.
    #[serde(skip)]
    pub release: char,
    #[serde(skip)]
    pub own: u32,
    /// What the mod writes, and what the game has there (the patch's `original`, else the imported game's program).
    #[serde(skip)]
    pub value: Vec<u8>,
    #[serde(skip)]
    pub original: Vec<u8>,
    /// The code it comes from, as the mod names it.
    #[serde(skip)]
    pub code: CodeName,
}

/// Where a code change comes from: the code's name (empty when the list names none), and the code list file it is
/// in (empty for a code of Dolphin's game settings, which name each code).
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct CodeName {
    pub code: String,
    pub list: String,
}

impl CodeName {
    pub fn is_empty(&self) -> bool {
        self.code.is_empty() && self.list.is_empty()
    }
}

/// When a layer is used. Empty: always.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct When {
    pub version: Vec<char>,
    pub option: BTreeMap<String, Vec<String>>,
}

/// A part of a mod used only sometimes.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Layer {
    pub name: String,
    pub when: When,
    pub files: BTreeMap<String, PlannedFile>,
    pub switches: BTreeMap<u32, u32>,
    pub object_changes: Vec<known_patches::ObjectChangeRow>,
    pub comet_limits: Vec<known_patches::CometLimitRow>,
    pub player_constants: crate::player_constants::Constants,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct OptionChoice {
    pub id: String,
    pub name: String,
}

/// Something the player chooses in the game.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PlayerOption {
    pub id: String,
    pub name: String,
    pub default: String,
    pub choices: Vec<OptionChoice>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Plan {
    pub game_id: String,
    /// What is always used, by the lower-case path.
    pub files: BTreeMap<String, PlannedFile>,
    /// The switches always on.
    pub native_patches: BTreeMap<u32, u32>,
    /// Rows of the game's progression a mod's patches set.
    pub event_flags: Vec<known_patches::EventFlagRow>,
    /// Each dome's comets a mod's patches set.
    pub comet_schedule: BTreeMap<u32, Vec<known_patches::CometRow>>,
    pub object_changes: Vec<known_patches::ObjectChangeRow>,
    pub comet_limits: Vec<known_patches::CometLimitRow>,
    pub player_constants: crate::player_constants::Constants,
    /// What is used only for some versions of the game or some of the player's choices.
    pub layers: Vec<Layer>,
    pub options: Vec<PlayerOption>,
    pub notes: Vec<Note>,
    /// The mod's files that only the player's game can place, when none was given: each goes where the game has a file
    /// of its name.
    pub needs_game: Vec<String>,
    pub known_patches: Vec<String>,
    pub unknown_code: Vec<UnknownCode>,
    /// Codes the mod names that are popular ones with no native form yet: name and what it does (a LumaLink row).
    pub named_codes: Vec<(String, String)>,
    pub save_folder: Option<PathBuf>,
    pub save_clone: bool,
    /// The id a patch names when it is for another game (`SB4E01`, or the three letters of one).
    pub for_another_game: Option<String>,
    /// It adds a galaxy: its saves have to be its own, since a save's shape follows the galaxy list.
    pub adds_galaxy: bool,
    /// The galaxies it adds, by their folder names.
    pub new_galaxies: Vec<String>,
}

/// A language's HOME menu layout (`UsEnglish/LayoutData/HomeButton.arc`), which console_only names by its
/// store path.
fn is_language_home_menu(disc: &str) -> bool {
    disc.to_ascii_lowercase().ends_with("/layoutdata/homebutton.arc")
}

impl Plan {
    fn note(&mut self, level: Level, text: impl Into<String>) {
        self.notes.push(Note { level, text: text.into() });
    }

    fn set(&mut self, disc: &str, host: &Path) {
        let disc = if disc.starts_with('/') { disc.to_string() } else { format!("/{disc}") };
        if crate::source::safe_relative(disc.trim_start_matches('/')).is_none() {
            self.note(Level::Lost, say!("LumaLink.Convert.NotAPlace", path = disc));
            return;
        }
        if disc.to_ascii_lowercase().starts_with("/nebuladata/") && !disc.eq_ignore_ascii_case("/NebulaData/GalaxyInfoTable.bcsv") {
            self.note(Level::Lost, say!("LumaLink.Plan.NebulaTables", path = disc));
            return;
        }
        // A console's own files (banner, HOME menu, module list): Nebula has none of those.
        if nebula_import::cook::console_only(disc.trim_start_matches('/')) || is_language_home_menu(&disc) {
            self.note(Level::Info, say!("LumaLink.Plan.ConsoleOnly", path = disc));
            return;
        }
        // Keyed as the store names it: two of the mod's paths may be one place in the game (a zone's archive both at
        // StageData/ and in a galaxy's folder). The game reads the one where its own file is, the shallower.
        let key = format!("/{}", nebula_import::cook::store::store_path(disc.trim_start_matches('/')).to_ascii_lowercase());
        if let Some(have) = self.files.get(&key) {
            if !have.disc.eq_ignore_ascii_case(&disc) {
                let depth = |path: &str| path.matches('/').count();
                let (kept, dropped) = if depth(&have.disc) <= depth(&disc) { (have.disc.clone(), disc.clone()) } else { (disc.clone(), have.disc.clone()) };
                self.note(Level::Info, say!("LumaLink.Plan.SameFile", path = dropped, kept = kept));
                if kept != disc {
                    return;
                }
            }
        }
        self.files.insert(key, PlannedFile { disc, host: host.to_path_buf() });
    }

    /// An empty file where the game's own is empty too (`AudioRes/Waves/B109take_0.aw`, which mods that copy the
    /// whole wave folder carry) changes nothing. `empty_in_game` says, by lower-case path without the leading slash.
    fn leave_out_empty_as_in_game(&mut self, empty_in_game: &dyn Fn(&str) -> bool) {
        let empty = |file: &PlannedFile| fs::metadata(&file.host).is_ok_and(|m| m.is_file() && m.len() == 0) && empty_in_game(&file.disc.trim_start_matches('/').to_ascii_lowercase());
        let mut left = Vec::new();
        self.files.retain(|_, file| {
            let keep = !empty(file);
            if !keep {
                left.push(file.disc.clone());
            }
            keep
        });
        for layer in &mut self.layers {
            layer.files.retain(|_, file| {
                let keep = !empty(file);
                if !keep {
                    left.push(file.disc.clone());
                }
                keep
            });
        }
        left.sort();
        left.dedup();
        for disc in left {
            self.note(Level::Info, say!("LumaLink.Plan.EmptyAsGame", path = disc));
        }
    }

    /// A language folder's file the player's disc does not have (a US mod's `UsEnglish/...` on a PAL disc) is used
    /// where the disc keeps that language (`EuEnglish/...`), else, when the mod gives none of the disc's languages that
    /// file, for the disc's first language that has it (`JpJapanese/...` on a Japanese disc), each with a note.
    /// `in_game` says by lower-case path without the leading slash.
    fn language_fallback(&mut self, in_game: &dyn Fn(&str) -> bool) {
        let mut said = Vec::new();
        Self::fallback_in(&mut self.files, in_game, &mut said);
        for layer in &mut self.layers {
            Self::fallback_in(&mut layer.files, in_game, &mut said);
        }
        for note in said {
            self.note(Level::Info, note);
        }
    }

    fn fallback_in(files: &mut BTreeMap<String, PlannedFile>, in_game: &dyn Fn(&str) -> bool, said: &mut Vec<String>) {
        const SAME: [(&str, &str); 3] = [("UsEnglish", "EuEnglish"), ("UsFrench", "EuFrench"), ("UsSpanish", "EuSpanish")];
        let split = |disc: &str| -> Option<(&'static str, String)> {
            let body = disc.trim_start_matches('/');
            let (first, rest) = body.split_once('/')?;
            let folder = crate::layout::LANGUAGE_FOLDERS.iter().find(|f| f.eq_ignore_ascii_case(first))?;
            Some((folder, rest.to_string()))
        };
        let lower = |folder: &str, rest: &str| format!("{folder}/{rest}").to_ascii_lowercase();
        // English first, so an English file wins a place over another language's.
        let mut missing: Vec<(String, &'static str, String)> = files
            .iter()
            .filter_map(|(key, f)| split(&f.disc).map(|(folder, rest)| (key.clone(), folder, rest)))
            .filter(|(_, folder, rest)| !in_game(&lower(folder, rest)))
            .collect();
        missing.sort_by_key(|(_, folder, _)| (!folder.ends_with("English"), crate::layout::LANGUAGE_FOLDERS.iter().position(|f| f == folder)));
        for (key, folder, rest) in missing {
            let gives = |files: &BTreeMap<String, PlannedFile>, to: &str| files.contains_key(&format!("/{}", nebula_import::cook::store::store_path(&format!("{to}/{rest}")).to_ascii_lowercase()));
            let same = SAME.iter().find_map(|(a, b)| if *a == folder { Some(*b) } else if *b == folder { Some(*a) } else { None });
            let to = match same.filter(|to| in_game(&lower(to, &rest))) {
                Some(to) if !gives(files, to) => Some((to, true)),
                Some(_) => None,
                None => {
                    let theirs: Vec<&str> = crate::layout::LANGUAGE_FOLDERS.iter().copied().filter(|l| in_game(&lower(l, &rest))).collect();
                    (!theirs.iter().any(|l| gives(files, l))).then(|| theirs.first().map(|l| (*l, false))).flatten()
                }
            };
            let Some((to, same_language)) = to else { continue };
            let Some(mut file) = files.remove(&key) else { continue };
            let from = file.disc.clone();
            file.disc = format!("/{to}/{rest}");
            said.push(if same_language {
                say!("LumaLink.Plan.LanguageSame", path = from, to = file.disc)
            } else {
                say!("LumaLink.Plan.LanguageOther", path = from, to = file.disc)
            });
            files.insert(format!("/{}", nebula_import::cook::store::store_path(file.disc.trim_start_matches('/')).to_ascii_lowercase()), file);
        }
    }

    pub fn blocked(&self) -> bool {
        self.notes.iter().any(|n| n.level == Level::Blocked)
    }

    /// How many different files it can set, across everything.
    pub fn file_count(&self) -> usize {
        let mut all: std::collections::BTreeSet<&String> = self.files.keys().collect();
        for layer in &self.layers {
            all.extend(layer.files.keys());
        }
        all.len()
    }
}

/// A relative path in a mod to a file, in any case. `..` may not leave the root.
fn resolve(sd_root: &Path, patch_root: &Path, relative: &str) -> Option<PathBuf> {
    let relative = relative.replace('\\', "/");
    let start = if relative.starts_with('/') { sd_root } else { patch_root };
    let mut result = start.to_path_buf();
    let mut depth = 0usize;
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                depth = depth.checked_sub(1)?;
                result.pop();
            }
            part => {
                if part.contains(':') {
                    return None;
                }
                depth += 1;
                let exact = result.join(part);
                let next = if fs::symlink_metadata(&exact).is_ok() {
                    exact
                } else {
                    let found = fs::read_dir(&result).ok().and_then(|entries| {
                        entries
                            .filter_map(Result::ok)
                            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))
                            .map(|e| e.path())
                    });
                    found.unwrap_or(exact)
                };
                // A link (a junction too) may lead anywhere, out of the mod: a path through one is no path in it.
                if fs::symlink_metadata(&next).is_ok_and(|m| m.file_type().is_symlink()) {
                    return None;
                }
                result = next;
            }
        }
    }
    Some(result)
}

fn join(a: &str, b: &str) -> String {
    let a = a.trim_end_matches('/');
    let b = b.trim_start_matches('/');
    match (a.is_empty(), b.is_empty()) {
        (true, _) => format!("/{b}"),
        (_, true) => a.to_string(),
        _ => format!("{a}/{b}"),
    }
}

/// Every version of the game, by the letter in its id.
const VERSION_LETTERS: [char; 6] = ['E', 'P', 'J', 'K', 'W', 'C'];

/// What the game's id in a package says: this game, whichever version.
pub const ANY_VERSION: &str = "RMG";

/// The version a patch file was written for, when it names only one.
fn version_named(target: &riivolution::Target, game_id: &str) -> String {
    if target.accepts(game_id) {
        return game_id.to_string();
    }
    let letter = target.game.as_deref().and_then(|g| g.chars().nth(3)).or_else(|| target.regions.first().and_then(|r| r.chars().next()));
    letter.map_or_else(|| game_id.to_string(), |l| format!("RMG{l}01"))
}

/// A name for people from a file's name: words apart, and capitals if it has none at all.
pub fn nice_name(raw: &str) -> String {
    let spaced = raw.replace(['_', '-'], " ");
    let mut out = String::new();
    let mut last = ' ';
    for c in spaced.chars() {
        if c.is_uppercase() && last.is_lowercase() {
            out.push(' ');
        }
        out.push(c);
        last = c;
    }
    let words: Vec<&str> = out.split_whitespace().collect();
    if out.chars().any(char::is_uppercase) {
        return words.join(" ");
    }
    words
        .iter()
        .map(|word| {
            if word.chars().any(|c| c.is_ascii_digit()) {
                return (*word).to_string();
            }
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A name and the version at its end, if it has one: "Kaizo V2.1" is Kaizo, version 2.1.
pub fn split_version(name: &str) -> (String, Option<String>) {
    if let Some((before, last)) = name.rsplit_once(' ') {
        let digits = last.strip_prefix(['v', 'V']).unwrap_or(last);
        let named = last.len() != digits.len() || digits.contains('.');
        if named && !digits.is_empty() && digits.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())) {
            return (before.trim().to_string(), Some(digits.to_string()));
        }
    }
    (name.to_string(), None)
}

/// A name as an id: lower case letters and digits, with `-` between words.
pub fn slug(name: &str) -> String {
    let mut id = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if !id.ends_with('-') && !id.is_empty() {
            id.push('-');
        }
    }
    let mut id = id.trim_end_matches('-').to_string();
    id.truncate(58);
    let id = id.trim_end_matches('-').to_string();
    if id.is_empty() {
        "mod".to_string()
    } else if reserved_id(&id) {
        format!("{id}-mod")
    } else {
        id
    }
}

/// A mod's id from its name. Letters outside ASCII make no part of an id, so a name with any gets a mark of the whole
/// name too: two mods named in Japanese are two mods, not one replacing the other.
pub fn mod_id(name: &str) -> String {
    let id = slug(name);
    if !name.chars().any(|c| c.is_alphanumeric() && !c.is_ascii()) {
        return id;
    }
    // the same on every system and in every build.
    let mark = name.bytes().fold(0x811c_9dc5u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    let mut head = id;
    head.truncate(49);
    let head = head.trim_end_matches('-');
    format!("{head}-{mark:08x}")
}

/// `id`, or the first of `id-2`, `id-3`... that `taken` doesn't hold.
fn unused(id: String, taken: impl Fn(&str) -> bool) -> String {
    if !taken(&id) {
        return id;
    }
    (2..).map(|n| format!("{id}-{n}")).find(|candidate| !taken(candidate)).unwrap_or(id)
}

/// Names Windows keeps for itself, which no folder can have.
pub(crate) fn reserved_id(id: &str) -> bool {
    matches!(id, "con" | "prn" | "aux" | "nul") || (id.len() == 4 && (id.starts_with("com") || id.starts_with("lpt")) && id.as_bytes()[3].is_ascii_digit())
}

struct Builder<'a> {
    plan: Plan,
    store: Option<&'a GameStore>,
    spare: known_patches::SpareMemory,
    comet_hook: Option<u32>,
    /// The version of the game the patch being read was written for. Every table here is the first release's: others are read through `region_map`.
    version: char,
    /// The code being read, as the mod names it (empty for a patch): what it leaves on the list carries it.
    naming: CodeName,
    /// The code each part of `spare` came from, in its order; and the comet hook's.
    spare_names: Vec<CodeName>,
    comet_name: CodeName,
}

/// The game's own program, to compare a mod's with: `--base`, or beside the imported game.
static BASE_PROGRAM: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// A program file (main.dol) to compare a mod's with.
pub fn set_base_program(path: Option<std::path::PathBuf>) {
    *BASE_PROGRAM.lock().unwrap_or_else(|e| e.into_inner()) = path;
}

fn base_program(store: Option<&GameStore>) -> Option<Vec<u8>> {
    if let Some(path) = BASE_PROGRAM.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return fs::read(path).ok();
    }
    if let Some(folder) = store.and_then(|s| s.path.parent()) {
        if let Ok(bytes) = fs::read(folder.join("game-inputs").join("sys").join("main.dol")) {
            return Some(bytes);
        }
    }
    // The disc named with --base: its own program.
    crate::source::base_program().map(|(_, dol)| dol)
}

/// The bytes a partial `<file>` takes from its external file: `length` from `fileoffset` (0: to the end).
fn written_length(external: &[u8], file_offset: u64, length: u64) -> u64 {
    let rest = (external.len() as u64).saturating_sub(file_offset);
    if length == 0 { rest } else { length.min(rest) }
}

/// Riivolution's partial `<file>`: `length` bytes (0: the rest) of `external` from `file_offset`, written at `offset` of
/// the disc's file `base`. With `resize` (Riivolution's default) the file ends where the written bytes end; without it
/// the file keeps its size, and bytes that would pass its end are not written. None when `file_offset` is past the
/// external file's end, or the length asks for more than it holds (Riivolution reads nothing then).
pub fn splice(base: &[u8], external: &[u8], offset: u64, file_offset: u64, length: u64, resize: bool) -> Option<Vec<u8>> {
    let start = usize::try_from(file_offset).ok().filter(|s| *s <= external.len())?;
    let take = if length == 0 { external.len() - start } else { usize::try_from(length).ok().filter(|l| start + l <= external.len())? };
    let at = usize::try_from(offset).ok()?;
    let end = at.checked_add(take)?;
    let mut out = base.to_vec();
    if resize {
        out.resize(end, 0);
        out[at..end].copy_from_slice(&external[start..start + take]);
    } else if at < out.len() {
        let stop = end.min(out.len());
        out[at..stop].copy_from_slice(&external[start..start + (stop - at)]);
    }
    Some(out)
}

/// Where the files made by partial patches are written while a conversion runs (`set_work`): the conversion copies
/// them into the mod. Without one, a folder of this process under the system's temporary folder.
static SPLICED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The folder for the files partial patches make, for this conversion (None after it).
pub fn set_work(folder: Option<PathBuf>) {
    *SPLICED.lock().unwrap_or_else(|e| e.into_inner()) = folder;
}

fn spliced_file(disc: &str, bytes: &[u8]) -> Result<PathBuf> {
    let root = SPLICED.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| std::env::temp_dir().join(format!("lumalink-spliced-{}", std::process::id())));
    let relative = crate::source::safe_relative(disc.trim_start_matches('/')).with_context(|| say!("LumaLink.Convert.NotAPlace", path = disc))?;
    let file = root.join(relative);
    fs::create_dir_all(file.parent().unwrap_or(&root)).with_context(|| say!("LumaLink.CannotMake", path = root.display()))?;
    fs::write(&file, bytes).with_context(|| say!("LumaLink.CannotMake", path = file.display()))?;
    Ok(file)
}

/// What the game has where each code patch writes, from the imported game's program when the patch is for its release.
fn game_instructions(unknown: &mut [UnknownCode], store: Option<&GameStore>) {
    if !unknown.iter().any(|u| u.original.is_empty() && !u.value.is_empty() && matches!(u.kind, "memory" | "code file")) {
        return;
    }
    // The release is the imported game's; with none, the one of the disc named with --base.
    let (release, program) = match store {
        Some(store) => (store.game_id.chars().nth(3), base_program(Some(store))),
        None => match crate::source::base_program() {
            Some((id, dol)) => (id.chars().nth(3), Some(dol)),
            None => return,
        },
    };
    let (Some(release), Some(program)) = (release, program) else {
        return;
    };
    for u in unknown.iter_mut().filter(|u| u.original.is_empty() && !u.value.is_empty() && matches!(u.kind, "memory" | "code file") && u.release == release) {
        if let Some(bytes) = crate::gecko::program_bytes(&program, u.own | 0x8000_0000, u.value.len()) {
            u.original = bytes.to_vec();
        }
    }
}

impl Builder<'_> {
    fn file(&mut self, sd_root: &Path, patch_root: &Path, f: &FilePatch) {
        let Some(host) = resolve(sd_root, patch_root, &f.external).filter(|h| h.is_file()) else {
            self.plan.note(Level::Lost, say!("LumaLink.Plan.NotInMod", path = f.external, disc = f.disc));
            return;
        };
        if f.offset != 0 || f.file_offset != 0 || f.length != 0 || !f.resize {
            self.part(sd_root, patch_root, &host, f);
            return;
        }
        if f.disc.eq_ignore_ascii_case("main.dol") || f.disc.eq_ignore_ascii_case("/main.dol") {
            self.changed_program(sd_root, patch_root, &host);
            return;
        }
        if f.disc.starts_with('/') {
            if let Some(store) = self.store {
                if !f.create && !store.has(&f.disc) {
                    self.plan.note(Level::Lost, say!("LumaLink.Plan.NoSuchFile", path = f.disc));
                    return;
                }
            }
            self.plan.set(&f.disc, &host);
            return;
        }
        self.by_name(&f.disc, &host, say!("LumaLink.Plan.NoFolder", name = f.disc));
    }

    /// A file known by its name alone: it goes to every file of that name in the game. With no game given `waits` says
    /// that it needs one, and the plan keeps its name (`Plan::needs_game`).
    fn by_name(&mut self, name: &str, host: &Path, waits: String) {
        let Some(store) = self.store else {
            self.needs_game(name, waits);
            return;
        };
        let paths = store.named(name);
        if paths.is_empty() {
            self.plan.note(Level::Lost, say!("LumaLink.Plan.NoFileNamed", name = name));
        }
        for path in paths {
            self.plan.set(&path, host);
        }
    }

    /// No game was given to look for `name` in: `waits` is said, unless the file is of a kind no game has by itself.
    fn needs_game(&mut self, name: &str, waits: String) {
        if !layout::is_game_file(name) {
            self.plan.note(Level::Lost, say!("LumaLink.Plan.NoFileNamed", name = name));
            return;
        }
        if !self.plan.needs_game.iter().any(|n| n == name) {
            self.plan.needs_game.push(name.to_string());
        }
        self.plan.note(Level::Lost, waits);
    }

    fn folder(&mut self, sd_root: &Path, patch_root: &Path, folder: &FolderPatch, disc: &str, external: &str) {
        let Some(directory) = resolve(sd_root, patch_root, external).filter(|d| d.is_dir()) else {
            // Patches often list folders the download doesn't bring. Riivolution skips those too.
            return;
        };
        let Ok(entries) = fs::read_dir(&directory) else {
            self.plan.note(Level::Lost, say!("LumaLink.CannotRead", path = external));
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            // A link is left out, as in an archive: one to a folder above it would never end.
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() {
                self.plan.note(Level::Info, say!("LumaLink.Plan.Link", path = join(external, &name)));
                continue;
            }
            if kind.is_dir() {
                if folder.recursive {
                    self.folder(sd_root, patch_root, folder, &join(disc, &name), &join(external, &name));
                }
                continue;
            }
            self.file(
                sd_root,
                patch_root,
                &FilePatch {
                    disc: join(disc, &name),
                    external: join(external, &name),
                    resize: folder.resize,
                    create: true,
                    length: folder.length,
                    ..Default::default()
                },
            );
        }
    }

    /// A whole main.dol in a mod: what it changes, against the game's own.
    /// A `<file>` that writes part of a disc file (`offset`, `fileoffset`, `length`, `resize="false"`): applied to the
    /// game's own bytes of that file (source::original_file) and set whole, as the game cooks a replaced file. Into the
    /// program, its writes are read as a changed program's are.
    fn part(&mut self, sd_root: &Path, patch_root: &Path, host: &Path, f: &FilePatch) {
        let Ok(external) = fs::read(host) else {
            self.plan.note(Level::Lost, say!("LumaLink.Plan.NotInMod", path = f.external, disc = f.disc));
            return;
        };
        if f.disc.trim_start_matches('/').eq_ignore_ascii_case("main.dol") {
            let Some(original) = base_program(self.store) else {
                self.plan.note(Level::Lost, say!("LumaLink.Plan.NeedsBase"));
                return;
            };
            match splice(&original, &external, f.offset, f.file_offset, f.length, f.resize) {
                Some(changed) => match crate::gecko::program_changes(&changed, &original) {
                    Some(writes) => self.writes(sd_root, patch_root, writes),
                    None => self.plan.note(Level::Lost, say!("LumaLink.Plan.NotAProgram")),
                },
                None => self.plan.note(Level::Lost, say!("LumaLink.Plan.PartPastEnd", path = f.disc, file = f.external)),
            }
            return;
        }
        let paths = if f.disc.starts_with('/') {
            vec![f.disc.clone()]
        } else {
            match self.store {
                Some(store) => store.named(&f.disc),
                None => Vec::new(),
            }
        };
        if paths.is_empty() {
            match self.store {
                Some(_) => self.plan.note(Level::Lost, say!("LumaLink.Plan.NoFileNamed", name = f.disc)),
                None => self.needs_game(&f.disc, say!("LumaLink.Plan.NoFolder", name = f.disc)),
            }
            return;
        }
        for path in paths {
            let base = match crate::source::original_file(&path) {
                Ok(Some(bytes)) => bytes,
                // A new file the patch makes from nothing.
                Ok(None) if f.create && self.store.is_none_or(|s| !s.has(&path)) => Vec::new(),
                // Neither the game given nor the disc named has a file of that name (MODQA-019: a Galaxy 2 path).
                Ok(None) if self.store.is_some_and(|s| !s.has(&path)) || crate::source::base_game_given() => {
                    self.plan.note(Level::Lost, say!("LumaLink.Plan.NoSuchFile", path = path));
                    continue;
                }
                // The game given has the file, but as the import made it (cooked), not the disc's bytes.
                Ok(None) if self.store.is_some() => {
                    self.plan.note(Level::Lost, say!("LumaLink.Plan.PartCooked", path = path));
                    continue;
                }
                Ok(None) => {
                    self.plan.note(Level::Lost, say!("LumaLink.Plan.PartNoBase", path = path));
                    continue;
                }
                Err(error) => {
                    self.plan.note(Level::Lost, say!("LumaLink.Plan.PartNoBase", path = path));
                    self.plan.note(Level::Info, format!("{error:#}"));
                    continue;
                }
            };
            let Some(bytes) = splice(&base, &external, f.offset, f.file_offset, f.length, f.resize) else {
                self.plan.note(Level::Lost, say!("LumaLink.Plan.PartPastEnd", path = path, file = f.external));
                continue;
            };
            let written = spliced_file(&path, &bytes);
            match written {
                Ok(file) => {
                    let count = written_length(&external, f.file_offset, f.length);
                    self.plan.note(Level::Info, say!("LumaLink.Plan.PatchedPart", path = path, bytes = count, offset = format!("0x{:X}", f.offset)));
                    self.plan.set(&path, &file);
                }
                Err(error) => self.plan.note(Level::Lost, format!("{error:#}")),
            }
        }
    }

    fn changed_program(&mut self, sd_root: &Path, patch_root: &Path, host: &Path) {
        let Some(changed) = fs::read(host).ok() else {
            return;
        };
        let Some(original) = base_program(self.store) else {
            self.plan.note(Level::Lost, say!("LumaLink.Plan.NeedsBase"));
            return;
        };
        match crate::gecko::program_changes(&changed, &original) {
            Some(writes) => self.writes(sd_root, patch_root, writes),
            None => self.plan.note(Level::Lost, say!("LumaLink.Plan.NotAProgram")),
        }
    }

    /// A plain write from anywhere: a code list, or a changed program.
    fn writes(&mut self, sd_root: &Path, patch_root: &Path, writes: Vec<(u32, Vec<u8>)>) {
        for (offset, value) in writes {
            let patch = MemoryPatch { offset, value, ..Default::default() };
            self.memory(sd_root, patch_root, &patch);
        }
    }

    fn memory(&mut self, sd_root: &Path, patch_root: &Path, patch: &MemoryPatch) {
        // Addresses and the pointers in tables, as the first release has them.
        let moved;
        let own = patch.offset;
        let patch = if self.version == 'E' || !matches!(self.version, 'P' | 'J' | 'K') {
            patch
        } else {
            let mut one = patch.clone();
            one.offset = crate::region_map::to_first_release(patch.offset, self.version);
            if known_patches::is_table(one.offset) {
                one.value = crate::region_map::pointers_to_first_release(&patch.value, self.version);
            }
            moved = one;
            &moved
        };
        // A code list in a file: each write in it is read like a patch's.
        if patch.ocarina && !patch.value_file.is_empty() {
            if let Some(bytes) = resolve(sd_root, patch_root, &patch.value_file).filter(|f| f.is_file()).and_then(|f| fs::read(f).ok()) {
                let list = crate::gecko::from_gct(&bytes);
                let before = std::mem::replace(&mut self.naming, CodeName { code: String::new(), list: patch.value_file.trim_start_matches('/').to_string() });
                for _ in 0..list.other {
                    self.plan.unknown_code.push(UnknownCode { kind: "code list", code: self.naming.clone(), ..Default::default() });
                }
                self.writes(sd_root, patch_root, list.writes);
                self.naming = before;
                return;
            }
        }
        // Tables in the Wii program that Nebula keeps as data.
        if !patch.ocarina && !patch.value_file.is_empty() {
            let file = resolve(sd_root, patch_root, &patch.value_file).filter(|f| f.is_file());
            let address = patch.offset | 0x8000_0000;
            if let Some(file) = file {
                if address == known_patches::GALAXY_TABLE {
                    self.plan.set("/NebulaData/GalaxyInfoTable.bcsv", &file);
                    self.plan.known_patches.push("LumaLink.Patch.GalaxyMap".to_string());
                    return;
                }
                if address == known_patches::EVENT_FLAG_TABLE {
                    if let Some(rows) = fs::read(&file).ok().and_then(|bytes| known_patches::event_flag_table(&bytes)) {
                        self.plan.event_flags = rows;
                        self.plan.known_patches.push("LumaLink.Patch.HungryLumas".to_string());
                        return;
                    }
                }
            }
        }
        // A value kept in a file says the same as one in the patch.
        let from_file = if !patch.ocarina && !patch.search && !patch.value_file.is_empty() {
            resolve(sd_root, patch_root, &patch.value_file).filter(|f| f.is_file()).and_then(|f| fs::read(f).ok())
        } else {
            None
        };
        let value: &[u8] = from_file.as_deref().unwrap_or(&patch.value);
        if !patch.search && !patch.ocarina && !value.is_empty() {
            if let Some(found) = known_patches::setting(patch.offset, value) {
                self.plan.native_patches.insert(found.id, found.value);
                self.said(found.what);
                return;
            }
            if let Some(found) = crate::player_constants::write(patch.offset, value) {
                crate::player_constants::merge(&mut self.plan.player_constants, found);
                self.said("LumaLink.Patch.PlayerMoves");
                return;
            }
            if let Some(changes) = known_patches::object_table_write(patch.offset, value) {
                self.plan.object_changes.extend(changes);
                self.said("LumaLink.Patch.ObjectTable");
                return;
            }
            if let Some(change) = known_patches::treasure_box_write(patch.offset, value) {
                self.plan.object_changes.push(change);
                self.said("LumaLink.Patch.TreasureBoxes");
                return;
            }
            if let Some(change) = known_patches::display_model_write(patch.offset, value) {
                self.plan.object_changes.push(change);
                self.said("LumaLink.Patch.CollectModels");
                return;
            }
            if let Some(target) = known_patches::comet_limit_hook(patch.offset, value) {
                self.comet_hook = Some(target);
                self.comet_name.clone_from(&self.naming);
                return;
            }
            if known_patches::is_spare_memory(patch.offset) {
                self.spare.parts.push((patch.offset | 0x8000_0000, value.to_vec()));
                self.spare_names.push(self.naming.clone());
                return;
            }
        }
        if !patch.search && !patch.ocarina && patch.value_file.is_empty() {
            if let Some((dome, rows)) = known_patches::comet_table(patch.offset, &patch.value) {
                self.plan.comet_schedule.insert(dome, rows);
                if !self.plan.known_patches.iter().any(|w| w == "LumaLink.Patch.CometSchedule") {
                    self.plan.known_patches.push("LumaLink.Patch.CometSchedule".to_string());
                }
                return;
            }
        }
        if patch.ocarina || !patch.value_file.is_empty() {
            let kind = if patch.ocarina { "code list" } else { "code file" };
            let value = from_file.unwrap_or_default();
            self.plan.unknown_code.push(UnknownCode { address: patch.offset, bytes: 0, kind, release: self.version, own, value, original: patch.original.clone(), code: self.naming.clone() });
            return;
        }
        if patch.search {
            let (release, value, original) = (self.version, patch.value.clone(), patch.original.clone());
            self.plan.unknown_code.push(UnknownCode { address: patch.offset, bytes: patch.value.len(), kind: "search", release, own, value, original, code: self.naming.clone() });
            return;
        }
        let (release, value, original) = (self.version, patch.value.clone(), patch.original.clone());
        self.plan.unknown_code.push(UnknownCode { address: patch.offset, bytes: patch.value.len(), kind: "memory", release, own, value, original, code: self.naming.clone() });
    }

    /// Dolphin's game settings (`GameSettings/<id>.ini`): every code by its name, as a setting of Nebula's, a code to
    /// write again, or its writes read as a patch's; a code that is off, and each of Dolphin's own settings, named as
    /// not converted. A popular code's memory writes mean nothing to the native game, so they are never a patch: those
    /// of a code to write again are listed for its code-patches.lum, under its name (MODQA-017).
    fn dolphin_settings(&mut self, root: &Path, file: &str, text: &str) {
        let mut left = crate::gecko::LIST_BYTES;
        for one in crate::gecko::ini_codes(text) {
            if !one.enabled {
                self.plan.note(Level::Info, say!("LumaLink.Gecko.Off", code = one.name, file = file));
                continue;
            }
            if let Some(known) = crate::gecko::known_code(&one.name) {
                self.advise(&one.name, known);
                if matches!(known.route, crate::gecko::Route::Example(_)) {
                    self.naming = CodeName { code: one.name.clone(), list: String::new() };
                    match one.kind {
                        crate::gecko::CodeKind::Gecko => {
                            let list = crate::gecko::from_pairs(&one.pairs, &mut left);
                            self.listed_writes(list.writes);
                        }
                        crate::gecko::CodeKind::OnFrame => self.listed_writes(one.writes),
                        crate::gecko::CodeKind::ActionReplay => {}
                    }
                    self.naming = CodeName::default();
                }
                continue;
            }
            self.naming = CodeName { code: one.name.clone(), list: String::new() };
            match one.kind {
                crate::gecko::CodeKind::ActionReplay => self.plan.note(Level::Lost, say!("LumaLink.Gecko.ActionReplay", code = one.name)),
                crate::gecko::CodeKind::OnFrame => self.writes(root, root, one.writes),
                crate::gecko::CodeKind::Gecko => {
                    let list = crate::gecko::from_pairs(&one.pairs, &mut left);
                    for _ in 0..list.other {
                        self.plan.unknown_code.push(UnknownCode { kind: "code list", code: self.naming.clone(), ..Default::default() });
                    }
                    self.writes(root, root, list.writes);
                }
            }
            self.naming = CodeName::default();
        }
        for (section, key, value) in crate::gecko::ini_settings(text) {
            let text = match crate::gecko::dolphin_setting(&section, &key) {
                Some(setting) => say!("LumaLink.Gecko.DolphinToSetting", section = section, key = key, value = value, setting = crate::text::say(setting, &[])),
                None => say!("LumaLink.Gecko.DolphinSetting", section = section, key = key, value = value),
            };
            self.plan.note(Level::Info, text);
        }
    }

    /// The writes of a code to write again as mod code, listed in code-patches.lum each with the game function it
    /// changes and a hook to start from (MODQA-017); never read as a patch, since the code is written again whole.
    fn listed_writes(&mut self, writes: Vec<(u32, Vec<u8>)>) {
        for (own, value) in writes {
            // A code both in the settings and in a code list: its writes once.
            if self.plan.unknown_code.iter().any(|u| u.own == own && u.value == value && u.code.code == self.naming.code) {
                continue;
            }
            let address = if matches!(self.version, 'P' | 'J' | 'K') { crate::region_map::to_first_release(own, self.version) } else { own };
            self.plan.unknown_code.push(UnknownCode { address, bytes: value.len(), kind: "memory", release: self.version, own, value, original: Vec::new(), code: self.naming.clone() });
        }
    }

    /// A popular code, known by its name: what Nebula does in its place, said once however many files carry it.
    fn advise(&mut self, name: &str, known: crate::gecko::KnownCode) {
        let advice = known.advice(name);
        if self.plan.notes.iter().any(|n| n.text == advice) {
            return;
        }
        self.plan.note(Level::Lost, advice);
        if let crate::gecko::Route::Example(_) = known.route {
            self.plan.named_codes.push((name.to_string(), known.what.to_string()));
        }
    }

    fn said(&mut self, what: &str) {
        if !self.plan.known_patches.iter().any(|w| w == what) {
            self.plan.known_patches.push(what.to_string());
        }
    }

    /// What a mod's code in spare memory comes to. Whatever isn't understood stays on the list of code changes.
    fn read_spare_memory(&mut self) {
        // Each write by its place in the list: two writes to one address are two, each with its own bytes (N-4073: each
        // was found again by its address and size, so the later write was listed with the first one's bytes).
        let mut left: Vec<usize> = (0..self.spare.parts.len()).collect();
        if let Some(target) = self.comet_hook.take() {
            match self.spare.comet_limits(target) {
                Some((rows, used)) => {
                    self.plan.comet_limits.extend(rows);
                    self.said("LumaLink.Patch.CometLimits");
                    let parts = &self.spare.parts;
                    left.retain(|&i| {
                        let (at, size) = (parts[i].0, parts[i].1.len() as u32);
                        !used.iter().any(|(u, length)| *u >= at && *u < at.wrapping_add(size) && *length > 0)
                    });
                }
                None => self.plan.unknown_code.push(UnknownCode { address: target, bytes: 4, kind: "memory", release: self.version, own: target, code: self.comet_name.clone(), ..Default::default() }),
            }
        }
        for i in left {
            let (at, value) = self.spare.parts[i].clone();
            let code = self.spare_names.get(i).cloned().unwrap_or_default();
            self.plan.unknown_code.push(UnknownCode { address: at, bytes: value.len(), kind: "memory", release: self.version, own: at, value, original: Vec::new(), code });
        }
    }

    /// What one choice of one option does, on its own.
    fn fragment(&self, disc: &Disc, section: usize, option: usize, choice: usize, file: &PatchFile, game_id: &str) -> Plan {
        // That choice's patches alone (N-4054: the whole pack was copied for each choice to make it the only one).
        let mut part = Builder { plan: Plan::default(), store: self.store, spare: known_patches::SpareMemory::default(), comet_hook: None, version: 'E', naming: CodeName::default(), spare_names: Vec::new(), comet_name: CodeName::default() };
        for patch in disc.choice_patches(section, option, choice, game_id) {
            let patch_root = if patch.root.is_empty() {
                file.xml.parent().unwrap_or(&file.sd_root).to_path_buf()
            } else {
                resolve(&file.sd_root, file.xml.parent().unwrap_or(&file.sd_root), &patch.root).unwrap_or_else(|| file.sd_root.clone())
            };
            for f in &patch.files {
                part.file(&file.sd_root, &patch_root, f);
            }
            for f in &patch.folders {
                let disc_path = if f.disc.is_empty() { "/".to_string() } else { f.disc.clone() };
                part.folder(&file.sd_root, &patch_root, f, &disc_path, &f.external);
            }
            for memory in &patch.memory {
                part.memory(&file.sd_root, &patch_root, memory);
            }
            for save in &patch.saves {
                if let Some(folder) = resolve(&file.sd_root, &patch_root, &save.external) {
                    part.plan.save_folder = Some(folder);
                    part.plan.save_clone = save.clone;
                }
            }
        }
        part.read_spare_memory();
        part.plan
    }

    /// What a part says about itself goes in the plan; its files and switches go where the caller puts them.
    fn take_notes(&mut self, part: &Plan) {
        for note in &part.notes {
            if !self.plan.notes.contains(note) {
                self.plan.notes.push(note.clone());
            }
        }
        for name in &part.needs_game {
            if !self.plan.needs_game.contains(name) {
                self.plan.needs_game.push(name.clone());
            }
        }
        for what in &part.known_patches {
            if !self.plan.known_patches.contains(what) {
                self.plan.known_patches.push(what.clone());
            }
        }
        self.plan.unknown_code.extend(part.unknown_code.iter().cloned());
        if !part.event_flags.is_empty() {
            self.plan.event_flags.clone_from(&part.event_flags);
        }
        for (dome, rows) in &part.comet_schedule {
            self.plan.comet_schedule.insert(*dome, rows.clone());
        }
        if part.save_folder.is_some() {
            self.plan.save_folder.clone_from(&part.save_folder);
            self.plan.save_clone = part.save_clone;
        }
    }

    fn take_always(&mut self, part: Plan) {
        self.take_notes(&part);
        self.plan.files.extend(part.files);
        self.plan.native_patches.extend(part.native_patches);
        crate::player_constants::merge(&mut self.plan.player_constants, part.player_constants);
        self.plan.object_changes.extend(part.object_changes);
        self.plan.comet_limits.extend(part.comet_limits);
    }

    /// A question that only asks which version of the game this is. Nobody needs to answer it: what the versions share is
    /// always used, and what differs goes in layers for those versions. A mod's code patches differ between versions only
    /// in their addresses and Nebula's switches don't depend on the version, so the choice Nebula knows most of says them
    /// all.
    fn region_option(&mut self, disc: &Disc, section: usize, option: usize, file: &PatchFile) {
        let choices = &disc.sections[section].options[option].choices;
        let mut parts: Vec<(char, Plan)> = Vec::new();
        for (i, choice) in choices.iter().enumerate() {
            let letter = riivolution::choice_region(&choice.name).unwrap_or('E');
            let part = self.fragment(disc, section, option, i, file, &format!("RMG{letter}01"));
            parts.push((letter, part));
        }
        // A choice with no code at all knows nothing: it never stands for one whose code is listed.
        let best = parts.iter().max_by_key(|(_, p)| (p.known_patches.len(), !p.unknown_code.is_empty(), std::cmp::Reverse(p.unknown_code.len()))).map(|(_, p)| p.clone());
        if let Some(best) = best {
            self.take_notes(&Plan { known_patches: best.known_patches, unknown_code: best.unknown_code, ..Default::default() });
            self.plan.native_patches.extend(best.native_patches);
            crate::player_constants::merge(&mut self.plan.player_constants, best.player_constants);
            self.plan.object_changes.extend(best.object_changes);
            self.plan.comet_limits.extend(best.comet_limits);
        }
        let same = parts.windows(2).all(|w| w[0].1.files == w[1].1.files);
        let letters: Vec<char> = parts.iter().map(|(l, _)| *l).collect();
        for (index, (letter, mut part)) in parts.into_iter().enumerate() {
            part.known_patches.clear();
            part.unknown_code.clear();
            self.take_notes(&part);
            if same {
                self.plan.files.extend(part.files);
                continue;
            }
            if part.files.is_empty() {
                continue;
            }
            // The first choice also stands for any version the mod didn't think of.
            let mut versions = vec![letter];
            if index == 0 {
                versions.extend(VERSION_LETTERS.iter().copied().filter(|l| !letters.contains(l)));
            }
            self.plan.layers.push(Layer {
                name: format!("version-{}", letter.to_ascii_lowercase()),
                when: When { version: versions, ..Default::default() },
                files: part.files,
                ..Default::default()
            });
        }
    }

    /// An option the player chooses in the game: each choice a layer.
    fn player_option(&mut self, disc: &Disc, section: usize, option: usize, file: &PatchFile, game_id: &str) {
        let entry = &disc.sections[section].options[option];
        let name = entry.name.trim_end_matches(':').trim().to_string();
        let mut id = slug(&name);
        if self.plan.options.iter().any(|o| o.id == id) {
            id = format!("{}-{id}", slug(&disc.sections[section].name));
        }
        // Each option its own id: the game keeps one choice per id, so two sharing one would move together.
        let id = unused(id, |candidate| self.plan.options.iter().any(|o| o.id == candidate));
        let mut choices = vec![OptionChoice { id: "off".to_string(), name: "Off".to_string() }];
        let mut default = "off".to_string();
        // Choices that only differ in where a console keeps its save come to the same here: Nebula keeps saves itself.
        let parts: Vec<Plan> = (0..entry.choices.len()).map(|i| self.fragment(disc, section, option, i, file, game_id)).collect();
        let the_same = parts.len() > 1
            && parts.windows(2).all(|w| {
                w[0].player_constants == w[1].player_constants && w[0].files == w[1].files && w[0].native_patches == w[1].native_patches && w[0].object_changes == w[1].object_changes && w[0].comet_limits == w[1].comet_limits
            });
        for (i, choice) in entry.choices.iter().enumerate() {
            if the_same && i != 0 {
                continue;
            }
            let mut choice_id = slug(&choice.name);
            if choice_id == "off" || choices.iter().any(|c| c.id == choice_id) {
                choice_id = format!("choice-{}", i + 1);
            }
            let mut part = parts[i].clone();
            self.take_notes(&part);
            if entry.selected == i + 1 || (the_same && entry.selected != 0) {
                default.clone_from(&choice_id);
            }
            let when = When { option: BTreeMap::from([(id.clone(), vec![choice_id.clone()])]), ..Default::default() };
            if !part.player_constants.is_empty() || !part.files.is_empty() || !part.native_patches.is_empty() || !part.object_changes.is_empty() || !part.comet_limits.is_empty() {
                self.plan.layers.push(Layer {
                    name: format!("{id}-{choice_id}"),
                    when,
                    files: std::mem::take(&mut part.files),
                    switches: std::mem::take(&mut part.native_patches),
                    object_changes: std::mem::take(&mut part.object_changes),
                    comet_limits: std::mem::take(&mut part.comet_limits),
                    player_constants: std::mem::take(&mut part.player_constants),
                });
            }
            // One choice left: "Off" and the mod's own name for being on.
            let shown = if the_same { "On".to_string() } else { choice.name.clone() };
            choices.push(OptionChoice { id: choice_id, name: shown });
        }
        self.plan.options.push(PlayerOption { id, name, default, choices });
    }

    /// A patch file for one other version of the game, beside one for the version the tables know: only the files it adds, on the same options as the main file.
    fn version_file(&mut self, file: &PatchFile, letter: char) -> Result<()> {
        let game_id = format!("RMG{letter}01");
        let bytes = fs::read(&file.xml)?;
        let Ok(mut disc) = riivolution::parse(&riivolution::decode(&bytes)) else {
            return Ok(());
        };
        let saved = layout::Layout::saved_choices(file, &game_id);
        disc.choose_defaults(&game_id, &saved);
        for section in 0..disc.sections.len() {
            for option in 0..disc.sections[section].options.len() {
                let entry = &disc.sections[section].options[option];
                let first = entry.selected.max(1) - 1;
                if entry.choices.is_empty() {
                    continue;
                }
                let mut part = self.fragment(&disc, section, option, first, file, &game_id);
                // What the main file already brings stays its own; a version's own folders are what's left.
                let main_has = |disc_path: &String| {
                    self.plan.files.contains_key(disc_path) || self.plan.layers.iter().any(|l| l.files.contains_key(disc_path))
                };
                part.files.retain(|path, _| !main_has(path));
                if part.files.is_empty() {
                    continue;
                }
                let name = entry.name.trim_end_matches(':').trim().to_string();
                // The main file's option of the same name: its id may not be the name's own when two names met.
                let mut when = When { version: vec![letter], ..Default::default() };
                if let Some(option) = self.plan.options.iter().find(|o| o.name == name) {
                    let on: Vec<String> = option.choices.iter().filter(|c| c.id != "off").map(|c| c.id.clone()).collect();
                    if !on.is_empty() {
                        when.option.insert(option.id.clone(), on);
                    }
                }
                let layer = unused(format!("version-{}-{}", letter.to_ascii_lowercase(), slug(&name)), |candidate| self.plan.layers.iter().any(|l| l.name == candidate));
                self.plan.layers.push(Layer {
                    name: layer,
                    when,
                    files: part.files,
                    ..Default::default()
                });
            }
        }
        Ok(())
    }

    fn patch_file(&mut self, file: &PatchFile, game_id: &str) -> Result<bool> {
        let name = file.xml.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let bytes = fs::read(&file.xml)?;
        let mut disc: Disc = match riivolution::parse(&riivolution::decode(&bytes)) {
            Ok(disc) => disc,
            Err(error) => {
                // Other XML beside the patches (a tool's settings) is not a patch.
                self.plan.note(Level::Info, say!("LumaLink.Plan.NotUsed", name = name, why = format!("{error:#}")));
                return Ok(false);
            }
        };
        // A mod written with one version in mind still works on the others: their files are the same.
        let wanted = disc.target.game.clone().unwrap_or_default();
        if !wanted.is_empty() && wanted.get(..3).unwrap_or(&wanted) != ANY_VERSION {
            self.plan.for_another_game.get_or_insert(wanted);
            return Ok(false);
        }
        let game_id = version_named(&disc.target, game_id);
        self.version = game_id.chars().nth(3).unwrap_or('E');
        let saved = layout::Layout::saved_choices(file, &game_id);
        disc.choose_defaults(&game_id, &saved);
        let total: usize = disc.sections.iter().map(|s| s.options.len()).sum();
        for section in 0..disc.sections.len() {
            for option in 0..disc.sections[section].options.len() {
                let entry = &disc.sections[section].options[option];
                if entry.asks_for_region() {
                    self.region_option(&disc, section, option, file);
                } else if total == 1 && entry.choices.len() == 1 {
                    // A mod's one switch is the mod itself.
                    let part = self.fragment(&disc, section, option, 0, file, &game_id);
                    self.take_always(part);
                } else {
                    self.player_option(&disc, section, option, file, &game_id);
                }
            }
        }
        Ok(true)
    }

    fn files_root(&mut self, root: &Path, top_level: bool) {
        let Ok(entries) = fs::read_dir(root) else {
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        // Files before folders: a file beside the disc's folders gives way to one of its name inside them.
        entries.sort_by_key(|e| (e.file_type().is_ok_and(|t| t.is_dir()), e.file_name()));
        let whole = FolderPatch { resize: true, create: true, recursive: true, ..Default::default() };
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() {
                self.plan.note(Level::Info, say!("LumaLink.Plan.Link", path = format!("/{name}")));
                continue;
            }
            if kind.is_dir() {
                if !top_level || layout::is_disc_folder(&name) {
                    self.folder(root, root, &whole, &format!("/{name}"), &format!("/{name}"));
                }
            } else if layout::is_game_file(&name) {
                // The disc has its files in its folders, none beside them: this is a loose file.
                self.by_name(&name, &entry.path(), say!("LumaLink.Plan.LooseFile", name = name));
            } else if !layout::is_note(&entry.path()) {
                self.file(root, root, &FilePatch { disc: format!("/{name}"), external: format!("/{name}"), resize: true, create: true, ..Default::default() });
            }
        }
    }
}

/// Whether a game id (`SB4E01`, or its first three letters) is Super Mario Galaxy 2's.
pub fn is_galaxy_2(id: &str) -> bool {
    matches!(id.get(..3), Some("SB4") | Some("SB5"))
}

/// The plan for a mod on this disc. `store`, when given, is the player's imported game; without it some placements cannot
/// be checked and bare file names cannot be placed.
pub fn build(layout: &Layout, game_id: &str, store: Option<&GameStore>) -> Result<Plan> {
    let mut builder = Builder { plan: Plan { game_id: game_id.to_string(), ..Default::default() }, store, spare: known_patches::SpareMemory::default(), comet_hook: None, version: 'E', naming: CodeName::default(), spare_names: Vec::new(), comet_name: CodeName::default() };
    let mut used_patch = false;
    // One file per version of the game is one mod: the file for this version says it all, the others add the files only their versions need.
    let one_version = |file: &PatchFile| -> Option<char> {
        let bytes = fs::read(&file.xml).ok()?;
        let disc = riivolution::parse(&riivolution::decode(&bytes)).ok()?;
        let wanted = disc.target.game.clone().unwrap_or_default();
        if wanted.get(..3).unwrap_or(&wanted) != ANY_VERSION || disc.target.regions.len() != 1 {
            return None;
        }
        disc.target.regions[0].chars().next()
    };
    let this_version = game_id.chars().nth(3);
    let has_this_version = layout.patches.iter().any(|f| one_version(f) == this_version);
    let mut other_versions = Vec::new();
    for file in &layout.patches {
        match one_version(file) {
            Some(letter) if has_this_version && Some(letter) != this_version => other_versions.push((file, letter)),
            _ => used_patch |= builder.patch_file(file, game_id)?,
        }
    }
    for (file, letter) in other_versions {
        builder.version_file(file, letter)?;
    }
    if !used_patch && !layout.patches.is_empty() {
        if let Some(wanted) = builder.plan.for_another_game.clone() {
            builder.plan.note(Level::Blocked, if is_galaxy_2(&wanted) { say!("LumaLink.Plan.ForGalaxy2") } else { say!("LumaLink.Plan.ForOtherGame", game = wanted) });
        }
    }
    if !builder.plan.blocked() {
        if let Some(root) = &layout.files_root {
            builder.files_root(root, root == &layout.root);
        }
        for file in &layout.loose {
            let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            builder.by_name(&name, file, say!("LumaLink.Plan.LooseFile", name = name));
        }
        if builder.plan.for_another_game.is_none() {
            // A code list (.gct) names none of its codes; Dolphin's game settings beside it name the same codes.
            // Each with the settings file and whether the settings have it on.
            let mut named_in_settings: Vec<(String, crate::gecko::CodeList, String, bool)> = Vec::new();
            for code in layout.wii_code.iter().filter(|c| c.extension().is_some_and(|e| e.eq_ignore_ascii_case("ini"))) {
                let ini = code.strip_prefix(&layout.root).unwrap_or(code).to_string_lossy().replace('\\', "/");
                for one in fs::read_to_string(code).map(|text| crate::gecko::ini_codes(&text)).unwrap_or_default() {
                    if one.kind == crate::gecko::CodeKind::Gecko && !one.name.starts_with('[') {
                        let mut left = usize::MAX;
                        let list = crate::gecko::from_pairs(&one.pairs, &mut left);
                        named_in_settings.push((one.name, list, ini.clone(), one.enabled));
                    }
                }
            }
            // A code the settings have off that a code list runs anyway (Dolphin applies a .gct whatever they say).
            let mut on_in_list: Vec<(String, String, String)> = Vec::new();
            for code in &layout.wii_code {
                let name = code.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let lower = name.to_ascii_lowercase();
                // The version a list is for: most are named by the game's id.
                builder.version = name.get(3..4).and_then(|l| l.chars().next()).filter(|l| name.get(..3).is_some_and(|g| g.eq_ignore_ascii_case("RMG")) && matches!(l, 'E' | 'P' | 'J' | 'K')).unwrap_or('E');
                let shown = code.strip_prefix(&layout.root).unwrap_or(code).to_string_lossy().replace('\\', "/");
                if lower.ends_with(".gct") {
                    if let Ok(bytes) = fs::read(code) {
                        let list = crate::gecko::from_gct(&bytes);
                        if !list.writes.is_empty() {
                            for _ in 0..list.other {
                                builder.plan.unknown_code.push(UnknownCode { kind: "code list", code: CodeName { code: String::new(), list: shown.clone() }, ..Default::default() });
                            }
                            // The list names none of its codes: each write by the settings' name for it, counted.
                            let mut by_code: Vec<(String, usize)> = Vec::new();
                            let mut unnamed = 0;
                            for write in list.writes {
                                let named = named_in_settings.iter().find(|(_, list, _, _)| list.writes.contains(&write));
                                match named {
                                    Some((name, _, ini, enabled)) => {
                                        match by_code.iter_mut().find(|(n, _)| n == name) {
                                            Some((_, count)) => *count += 1,
                                            None => by_code.push((name.clone(), 1)),
                                        }
                                        if !enabled && !on_in_list.iter().any(|(n, _, _)| n == name) {
                                            on_in_list.push((name.clone(), ini.clone(), shown.clone()));
                                        }
                                    }
                                    None => unnamed += 1,
                                }
                                let name = named.map(|(name, ..)| name.clone());
                                if let Some((name, known)) = name.as_ref().and_then(|n| crate::gecko::known_code(n).map(|k| (n, k))) {
                                    builder.advise(name, known);
                                    if matches!(known.route, crate::gecko::Route::Example(_)) {
                                        builder.naming = CodeName { code: name.clone(), list: shown.clone() };
                                        builder.listed_writes(vec![write]);
                                    }
                                    continue;
                                }
                                builder.naming = CodeName { code: name.unwrap_or_default(), list: shown.clone() };
                                builder.writes(&layout.root, &layout.root, vec![write]);
                            }
                            builder.naming = CodeName::default();
                            let mut codes: Vec<String> = by_code.iter().map(|(name, count)| say!("LumaLink.Gecko.ListCode", code = name, count = count)).collect();
                            if unnamed > 0 {
                                codes.push(say!("LumaLink.Gecko.ListUnnamed", count = unnamed));
                            }
                            builder.plan.note(Level::Info, say!("LumaLink.Gecko.ListHas", file = shown, count = by_code.iter().map(|(_, c)| c).sum::<usize>() + unnamed, codes = codes.join(", ")));
                            continue;
                        }
                    }
                }
                if lower == "main.dol" {
                    builder.changed_program(&layout.root, &layout.root, code);
                    continue;
                }
                if lower.ends_with(".ini") {
                    if let Ok(text) = fs::read_to_string(code) {
                        builder.dolphin_settings(&layout.root, &shown, &text);
                    }
                    continue;
                }
                builder.plan.note(Level::Lost, say!("LumaLink.Plan.CompiledCode", name = name));
            }
            // A code off in the settings but in a code list: Dolphin runs it, so it is read as on, and the settings'
            // "off, so not converted" is not said of it (MODQA-017).
            for (code, ini, list) in on_in_list {
                let off = say!("LumaLink.Gecko.Off", code = code, file = ini);
                builder.plan.notes.retain(|n| n.text != off);
                builder.plan.note(Level::Info, say!("LumaLink.Gecko.OnInList", code = code, file = ini, list = list));
            }
        }
    }
    if let Some(store) = store {
        let adds = |file: &PlannedFile| {
            let lower = file.disc.to_ascii_lowercase();
            lower.starts_with("/stagedata/") && lower.ends_with("scenario.arc") && !store.has(&file.disc)
        };
        let mut new_galaxies = std::collections::BTreeSet::new();
        for file in builder.plan.files.values().chain(builder.plan.layers.iter().flat_map(|l| l.files.values())) {
            if adds(file) {
                // /StageData/<name>/<name>Scenario.arc
                if let Some(name) = file.disc.rsplit('/').next().and_then(|f| f.get(..f.len().saturating_sub("Scenario.arc".len()))) {
                    new_galaxies.insert(name.to_string());
                }
            }
        }
        builder.plan.adds_galaxy = !new_galaxies.is_empty();
        builder.plan.new_galaxies = new_galaxies.into_iter().collect();
        if builder.plan.adds_galaxy {
            builder.plan.note(Level::Info, say!("LumaLink.Plan.OwnSaves"));
        }
    }
    // Options all off and nothing else would be a mod that does nothing when it's turned on.
    if builder.plan.files.is_empty() && builder.plan.native_patches.is_empty() && builder.plan.options.iter().all(|o| o.default == "off") {
        if let Some(first) = builder.plan.options.first_mut() {
            if let Some(choice) = first.choices.get(1) {
                first.default.clone_from(&choice.id);
            }
        }
    }
    let count = builder.plan.unknown_code.len();
    if count != 0 {
        game_instructions(&mut builder.plan.unknown_code, store);
        // Each code by its name, with how many of its changes are listed; changes no code names are counted together.
        let mut by_code: Vec<(CodeName, usize)> = Vec::new();
        for u in builder.plan.unknown_code.iter().filter(|u| !u.code.is_empty()) {
            match by_code.iter_mut().find(|(c, _)| *c == u.code) {
                Some((_, n)) => *n += 1,
                None => by_code.push((u.code.clone(), 1)),
            }
        }
        let file = crate::code_stubs::FILE;
        for (code, changes) in by_code {
            let text = match (code.code.is_empty(), code.list.is_empty()) {
                (false, true) => say!("LumaLink.Gecko.ToStubs", code = code.code, count = changes, file = file),
                (false, false) => say!("LumaLink.Gecko.ToStubsIn", code = code.code, list = code.list, count = changes, file = file),
                _ => say!("LumaLink.Gecko.ListToStubs", list = code.list, count = changes, file = file),
            };
            // A popular code is said left out once, by what it does; where its changes are listed is a note (MODQA-017).
            let level = if builder.plan.named_codes.iter().any(|(name, _)| *name == code.code) { Level::Info } else { Level::Lost };
            builder.plan.note(level, text);
        }
        let unnamed = builder.plan.unknown_code.iter().filter(|u| u.code.is_empty()).count();
        if unnamed != 0 {
            builder.plan.note(Level::Lost, say!("LumaLink.Plan.CodeChanges", count = unnamed));
        }
    }
    if let Some(pack) = &layout.pack {
        for (game, count) in &pack.other_games {
            if !game_id.starts_with(game.get(..3).unwrap_or(game)) {
                builder.plan.note(Level::Info, say!("LumaLink.Plan.PackOtherGame", count = count, game = game));
            }
        }
    }
    // Language folders the player's disc does not have: the same language of the disc's region, else its own.
    if let Some(store) = store {
        use luma_validate::Store as _;
        if let Ok(pak) = nebula_import::store_view::PakStore::open(&store.path) {
            builder.plan.language_fallback(&|path| pak.path(path).is_some());
        }
    }
    // The game's own sizes: the import's record, else the disc named with --base. Without either an empty file
    // stays, and the package says it is empty.
    if let Ok(original) = crate::source::original_files() {
        builder.plan.leave_out_empty_as_in_game(&|path| original.get(path).is_some_and(|(size, _)| *size == 0));
    }
    if builder.plan.file_count() == 0 && builder.plan.native_patches.is_empty() && builder.plan.player_constants.is_empty() && builder.plan.object_changes.is_empty() && builder.plan.comet_limits.is_empty() && builder.plan.event_flags.is_empty() && layout.pack.as_ref().is_none_or(|p| p.textures == 0) && builder.plan.unknown_code.is_empty() && builder.plan.named_codes.is_empty() && builder.plan.needs_game.is_empty() && !builder.plan.blocked() {
        let other = layout.pack.as_ref().and_then(|p| p.other_games.keys().next().cloned());
        match other {
            Some(game) if is_galaxy_2(&game) => builder.plan.note(Level::Blocked, say!("LumaLink.Plan.TexturesGalaxy2")),
            Some(game) => builder.plan.note(Level::Blocked, say!("LumaLink.Plan.TexturesOtherGame", game = game)),
            None => builder.plan.note(Level::Blocked, say!("LumaLink.Plan.NotAMod")),
        }
    }
    Ok(builder.plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// docs/modding/format/luma.md, section 4's rule for an id: 3 to 64 characters, lowercase letters, digits, `-` and `.`, starting with a
    /// letter, no `..` (the validator holds the rule; this is its statement for the tests of a converted mod's id).
    fn valid_id(id: &str) -> bool {
        (3..=64).contains(&id.len())
            && id.starts_with(|c: char| c.is_ascii_lowercase())
            && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
            && !id.contains("..")
    }

    #[test]
    fn a_patch_cannot_name_a_place_outside_the_game() {
        let mut plan = Plan::default();
        for bad in ["/../../../evil.bin", "/StageData/../../evil.bin", "\\\\server\\evil", "C:/evil.bin", "/a:stream", "/CON"] {
            plan.set(bad, Path::new("x"));
        }
        assert!(plan.files.is_empty(), "{:?}", plan.files.keys().collect::<Vec<_>>());
        plan.set("/StageData/Good.arc", Path::new("x"));
        assert_eq!(plan.files.len(), 1);
    }

    #[test]
    fn two_paths_of_one_game_file_keep_the_one_the_game_reads() {
        let mut plan = Plan::default();
        plan.set("/StageData/CubeBubbleExLv2Galaxy/KoopaBattleVs3BossZone.arc", Path::new("a"));
        plan.set("/StageData/KoopaBattleVs3BossZone.arc", Path::new("b"));
        plan.set("/StageData/Other/KoopaBattleVs3BossZone.arc", Path::new("c"));
        assert_eq!(plan.files.len(), 1);
        let only = plan.files.values().next().unwrap();
        assert_eq!((only.disc.as_str(), only.host.as_path()), ("/StageData/KoopaBattleVs3BossZone.arc", Path::new("b")));
        assert_eq!(plan.notes.len(), 2, "{:?}", plan.notes);
    }

    #[test]
    fn console_files_are_left_out_as_nothing_lost() {
        let mut plan = Plan::default();
        plan.set("/UsEnglish/LayoutData/HomeButton.arc", Path::new("a"));
        plan.set("/opening.bnr", Path::new("b"));
        assert!(plan.files.is_empty());
        assert!(plan.notes.iter().all(|n| n.level == Level::Info), "{:?}", plan.notes);
    }

    #[test]
    fn any_name_makes_an_id_the_game_reads() {
        for name in ["Aux", "CON", "com1", "!!!", "", "A Very Long Name That Goes On And On And On And On And On And On And On And On", "Kaizo: Rebalanced!"] {
            assert!(valid_id(&slug(name)), "{name:?} -> {}", slug(name));
            assert!(valid_id(&mod_id(name)), "{name:?} -> {}", mod_id(name));
        }
    }

    #[test]
    fn names_in_other_letters_are_different_mods() {
        let ids: Vec<String> = ["スーパーマリオ", "マリオギャラクシー", "Café Galaxy", "Cafe Galaxy", "Ñandú ".repeat(20).as_str()].iter().map(|n| mod_id(n)).collect();
        for id in &ids {
            assert!(valid_id(id), "{id}");
        }
        assert_ne!(ids[0], ids[1]);
        assert_ne!(ids[2], ids[3]);
        assert_eq!(ids[3], "cafe-galaxy");
        assert!(ids[0].starts_with("mod-") && ids[2].starts_with("caf-galaxy-"), "{ids:?}");
    }

    /// A mod folder with a link to the folder above it: read once, the link left out, never followed round.
    #[test]
    fn a_link_in_a_mod_folder_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("mod");
        write(&source, "StageData/a.arc", "x");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&source, source.join("StageData/loop"));
        // A junction: the link any Windows user can make.
        #[cfg(windows)]
        let linked = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(source.join("StageData").join("loop"))
            .arg(&source)
            .output()
            .map_err(|e| e.to_string())
            .and_then(|out| if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).to_string()) });
        if linked.is_err() {
            return; // this system lets no one make links
        }
        assert!(source.join("StageData/loop/StageData/a.arc").is_file());
        let plan = build(&Layout::of(&source), "RMGE01", None).unwrap();
        assert_eq!(plan.files.len(), 1, "{:?}", plan.files.keys());
        assert!(plan.notes.iter().any(|n| n.text.contains("a link, left out")), "{:?}", plan.notes);
    }

    #[test]
    fn options_never_share_an_id() {
        assert_eq!(unused("a".to_string(), |_| false), "a");
        assert_eq!(unused("a".to_string(), |c| c == "a" || c == "a-2"), "a-3");
    }

    fn write(root: &Path, relative: &str, text: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    const XML: &str = r#"<wiidisc version="1"><id game="RMG"/><options><section name="M"><option name="Region">
        <choice name="NTSC"><patch id="p"/></choice><choice name="PAL"><patch id="q"/></choice></option></section></options>
        <patch id="p"><folder disc="/StageData" external="/M/stage" create="true"/>
          <file disc="Kuribo.arc" external="/M/k.arc"/>
          <file disc="/ObjectData/New.arc" external="/M/k.arc"/>
          <file disc="/ObjectData/Part.arc" external="/M/k.arc" offset="16"/>
          <file disc="/ObjectData/Gone.arc" external="/M/none.arc" create="true"/>
          <memory offset="0x8039AA2C" value="60000000"/>
          <memory offset="0x8007679C" value="60000000"/>
          <memory offset="0x80000000" value="00000001"/>
          <memory valuefile="code.gct" ocarina="true"/>
          <savegame external="/save"/>
        </patch><patch id="q"><file disc="/PalOnly" external="/M/k.arc" create="true"/></patch></wiidisc>"#;

    fn store() -> GameStore {
        GameStore::from_paths("RMGE01", &["ObjectData", "ObjectData/Kuribo.arc", "StageData", "UsEnglish"])
    }

    #[test]
    fn a_popular_code_is_said_by_what_it_does() {
        let dir = tempfile::tempdir().unwrap();
        let ini = ["[Gecko]", "$Moon Jump [someone]", "C0000000 00000003", "$Hide HUD", "04001000 00000001", "[Gecko_Enabled]", "$Moon Jump"].join("
");
        write(dir.path(), "RMGE01.ini", &ini);
        let store = store();
        let plan = build(&Layout::of(dir.path()), "RMGE01", Some(&store)).unwrap();
        let text: Vec<_> = plan.notes.iter().map(|n| n.text.as_str()).collect();
        assert!(text.iter().any(|t| t.contains("Moon Jump") && t.contains("rise while jump is held") && t.contains("source/")), "{text:?}");
        assert!(!text.iter().any(|t| t.contains("HUD hidden")), "a code that is off says nothing: {text:?}");
        assert!(plan.unknown_code.is_empty(), "{:?}", plan.unknown_code);
    }

    /// MODQA-017: a popular code to write again keeps its writes, each by its code's name, for code-patches.lum to
    /// list under it; none of them is a patch of the mod.
    #[test]
    fn a_popular_codes_writes_are_listed_under_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let ini = ["[Gecko]", "$Moon Jump", "042B0778 38600002", "[Gecko_Enabled]", "$Moon Jump"].join("\n");
        write(dir.path(), "RMGE01.ini", &ini);
        let store = store();
        let plan = build(&Layout::of(dir.path()), "RMGE01", Some(&store)).unwrap();
        assert_eq!(plan.unknown_code.len(), 1, "{:?}", plan.unknown_code);
        let u = &plan.unknown_code[0];
        assert_eq!((u.address | 0x8000_0000, u.own | 0x8000_0000, u.value.as_slice(), u.code.code.as_str(), u.code.list.as_str()), (0x802B_0778, 0x802B_0778, &[0x38, 0x60, 0, 2][..], "Moon Jump", ""));
        assert!(plan.native_patches.is_empty() && plan.known_patches.is_empty(), "{:?} {:?}", plan.native_patches, plan.known_patches);
        // Said left out once (by what it does); where its changes are listed is a note.
        let listed = say!("LumaLink.Gecko.ToStubs", code = "Moon Jump", count = 1, file = crate::code_stubs::FILE);
        assert!(plan.notes.iter().any(|n| n.text == listed && n.level == Level::Info), "{:?}", plan.notes);
        assert_eq!(plan.notes.iter().filter(|n| n.level == Level::Lost && n.text.contains("Moon Jump")).count(), 1, "{:?}", plan.notes);
    }

    /// MODQA-017: a code list names none of its codes; the settings do, so the list's note counts its writes by them,
    /// and a code the settings have off that the list runs is said to be on.
    #[test]
    fn a_code_lists_writes_are_counted_by_the_settings_names() {
        let dir = tempfile::tempdir().unwrap();
        let ini = ["[Gecko]", "$60 FPS", "04001000 00000001", "04001004 00000002", "$Max Star Bits", "04001008 00000003", "[Gecko_Enabled]", "$Max Star Bits"].join("\n");
        write(dir.path(), "RMGE01.ini", &ini);
        let mut gct = vec![0x00, 0xD0, 0xC0, 0xDE, 0x00, 0xD0, 0xC0, 0xDE];
        for (a, v) in [(0x0400_1000u32, 1u32), (0x0400_1004, 2), (0x0400_1008, 3), (0x0400_100C, 4)] {
            gct.extend(a.to_be_bytes());
            gct.extend(v.to_be_bytes());
        }
        gct.extend([0xF0, 0, 0, 0, 0, 0, 0, 0]);
        let path = dir.path().join("codes/RMGE01.gct");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, gct).unwrap();
        let store = store();
        let plan = build(&Layout::of(dir.path()), "RMGE01", Some(&store)).unwrap();
        let text: Vec<_> = plan.notes.iter().map(|n| n.text.as_str()).collect();
        let codes = [say!("LumaLink.Gecko.ListCode", code = "60 FPS", count = 2), say!("LumaLink.Gecko.ListCode", code = "Max Star Bits", count = 1), say!("LumaLink.Gecko.ListUnnamed", count = 1)].join(", ");
        let has = say!("LumaLink.Gecko.ListHas", file = "codes/RMGE01.gct", count = 4, codes = codes);
        assert!(text.contains(&has.as_str()), "{text:?}");
        let on = say!("LumaLink.Gecko.OnInList", code = "60 FPS", file = "RMGE01.ini", list = "codes/RMGE01.gct");
        assert!(text.contains(&on.as_str()), "{text:?}");
        assert!(!text.contains(&say!("LumaLink.Gecko.Off", code = "60 FPS", file = "RMGE01.ini").as_str()), "{text:?}");
        assert!(!text.iter().any(|t| t.contains("Max Star Bits") && t.contains("RMGE01.ini")), "on in the settings: no such note: {text:?}");
    }

    #[test]
    fn an_empty_file_the_game_has_empty_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.aw", "");
        write(dir.path(), "b.aw", "");
        write(dir.path(), "c.aw", "x");
        let mut plan = Plan::default();
        for name in ["a.aw", "b.aw", "c.aw"] {
            plan.set(&format!("/AudioRes/Waves/{name}"), &dir.path().join(name));
        }
        // a.aw and c.aw are empty in the game; b.aw is not, so an empty one is the mod's change (and a loss later).
        plan.leave_out_empty_as_in_game(&|path| path == "audiores/waves/a.aw" || path == "audiores/waves/c.aw");
        let left: Vec<_> = plan.files.values().map(|f| f.disc.as_str()).collect();
        assert_eq!(left, ["/AudioRes/Waves/b.aw", "/AudioRes/Waves/c.aw"]);
        assert!(plan.notes.iter().any(|n| n.level == Level::Info && n.text.starts_with("/AudioRes/Waves/a.aw: empty")), "{:?}", plan.notes);
    }

    /// A US mod's text on a PAL disc goes where PAL keeps English; on a Japanese disc, where it keeps Japanese, unless
    /// the mod gives that itself. A file the disc has stays.
    #[test]
    fn language_folders_fall_back_to_the_discs_own() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "m.arc", "x");
        let host = dir.path().join("m.arc");
        let pal = |p: &str| ["euenglish/messagedata/message.arc", "eugerman/messagedata/message.arc", "stagedata/a.arc"].contains(&p);
        let mut plan = Plan::default();
        plan.set("/UsEnglish/MessageData/Message.arc", &host);
        plan.set("/UsFrench/MessageData/Message.arc", &host);
        plan.set("/EuFrench/MessageData/Message.arc", &host);
        plan.set("/StageData/a.arc", &host);
        plan.language_fallback(&pal);
        let mut discs: Vec<_> = plan.files.values().map(|f| f.disc.as_str()).collect();
        discs.sort();
        // UsFrench's counterpart is the mod's own EuFrench, which stays as the mod gives it (and is lost on this disc,
        // which has no French).
        assert_eq!(discs, ["/EuEnglish/MessageData/Message.arc", "/EuFrench/MessageData/Message.arc", "/StageData/a.arc", "/UsFrench/MessageData/Message.arc"]);
        assert!(plan.notes.iter().any(|n| n.text == say!("LumaLink.Plan.LanguageSame", path = "/UsEnglish/MessageData/Message.arc", to = "/EuEnglish/MessageData/Message.arc")), "{:?}", plan.notes);
        let jp = |p: &str| p == "jpjapanese/messagedata/message.arc";
        let mut plan = Plan::default();
        plan.set("/UsSpanish/MessageData/Message.arc", &host);
        plan.set("/UsEnglish/MessageData/Message.arc", &host);
        plan.language_fallback(&jp);
        let mut discs: Vec<_> = plan.files.values().map(|f| f.disc.as_str()).collect();
        discs.sort();
        assert_eq!(discs, ["/JpJapanese/MessageData/Message.arc", "/UsSpanish/MessageData/Message.arc"], "English wins the one place");
        assert!(plan.notes.iter().any(|n| n.text == say!("LumaLink.Plan.LanguageOther", path = "/UsEnglish/MessageData/Message.arc", to = "/JpJapanese/MessageData/Message.arc")), "{:?}", plan.notes);
        // The mod gives Japanese itself: nothing moves.
        let mut plan = Plan::default();
        plan.set("/UsEnglish/MessageData/Message.arc", &host);
        plan.set("/JpJapanese/MessageData/Message.arc", &host);
        plan.language_fallback(&jp);
        assert!(plan.files.values().any(|f| f.disc == "/UsEnglish/MessageData/Message.arc") && plan.notes.is_empty(), "{:?}", plan.notes);
    }

    #[test]
    fn a_patch_file_places_everything_or_says_why() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "riivolution/m.xml", XML);
        write(dir.path(), "M/stage/a.arc", "x");
        write(dir.path(), "M/stage/Sub/b.arc", "x");
        write(dir.path(), "M/k.arc", "x");
        write(dir.path(), "save/keep.txt", "x");
        let store = store();
        let plan = build(&Layout::of(dir.path()), "RMGE01", Some(&store)).unwrap();
        // NTSC and PAL set different files: a layer for each, and no question.
        assert!(plan.options.is_empty());
        assert_eq!(plan.layers.len(), 2);
        let ntsc = &plan.layers[0];
        assert!(ntsc.when.version.contains(&'E') && ntsc.when.version.contains(&'J'), "{:?}", ntsc.when);
        let mut files: Vec<_> = ntsc.files.values().map(|f| f.disc.as_str()).collect();
        files.sort();
        assert_eq!(files, ["/ObjectData/Kuribo.arc", "/StageData/Sub/b.arc", "/StageData/a.arc"]);
        assert_eq!(plan.layers[1].when.version, ['P']);
        let text: Vec<_> = plan.notes.iter().map(|n| n.text.as_str()).collect();
        assert!(text.iter().any(|t| t.contains("/ObjectData/New.arc") && t.contains("does not create")), "{text:?}");
        // A part of a file the game has no file of (MODQA-019: a path of another game): said so, not "give the bytes".
        assert!(text.iter().any(|t| *t == say!("LumaLink.Plan.NoSuchFile", path = "/ObjectData/Part.arc")), "{text:?}");
        assert!(!text.iter().any(|t| t.contains("/ObjectData/Part.arc") && t.contains("--base")), "{text:?}");
        // The game has it, as its import made it: the disc's bytes are needed, named with --base.
        let cooked = GameStore::from_paths("RMGE01", &["ObjectData", "ObjectData/Kuribo.arc", "ObjectData/Part.arc", "StageData", "UsEnglish"]);
        let plan = build(&Layout::of(dir.path()), "RMGE01", Some(&cooked)).unwrap();
        assert!(plan.notes.iter().any(|n| n.text == say!("LumaLink.Plan.PartCooked", path = "/ObjectData/Part.arc")), "{:?}", plan.notes);
        let plan = build(&Layout::of(dir.path()), "RMGE01", Some(&store)).unwrap();
        let text: Vec<_> = plan.notes.iter().map(|n| n.text.as_str()).collect();
        assert!(text.iter().any(|t| t.contains("/M/none.arc")), "{text:?}");
        // A write that is no setting of the game's is listed as code, whatever its bytes: none is known by them.
        assert!(plan.native_patches.is_empty() && plan.known_patches.is_empty(), "{:?} {:?}", plan.native_patches, plan.known_patches);
        assert_eq!(plan.unknown_code.len(), 4);
        // Each write keeps what it writes and where the patch says, for the list of code changes.
        for u in plan.unknown_code.iter().filter(|u| u.kind == "memory") {
            assert!(u.value.len() == u.bytes && u.bytes != 0 && u.release != '\0' && u.own != 0, "{u:?}");
        }
        assert!(plan.save_folder.is_some());
    }

    const OPTIONS: &str = r#"<wiidisc version="1"><id game="RMG"/><options><section name="M">
        <option name="Lives:"><choice name="Normal"><patch id="a"/></choice><choice name="One health"><patch id="b"/></choice></option>
        <option name="Music"><choice name="New"><patch id="c"/></choice></option></section></options>
        <patch id="a"><file disc="/StageData/A.arc" external="/M/a.arc" create="true"/></patch>
        <patch id="b"><file disc="/StageData/A.arc" external="/M/b.arc" create="true"/></patch>
        <patch id="c"><file disc="/AudioRes/C.arc" external="/M/a.arc" create="true"/></patch></wiidisc>"#;

    #[test]
    fn options_become_the_players_choices() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "riivolution/m.xml", OPTIONS);
        write(dir.path(), "M/a.arc", "a");
        write(dir.path(), "M/b.arc", "b");
        let plan = build(&Layout::of(dir.path()), "RMGP01", None).unwrap();
        assert_eq!(plan.options.len(), 2);
        let lives = &plan.options[0];
        assert_eq!(lives.id, "lives");
        assert_eq!(lives.name, "Lives");
        // Everything off would be a mod that does nothing.
        assert_eq!(lives.default, "normal");
        assert_eq!(lives.choices.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["off", "normal", "one-health"]);
        assert_eq!(plan.layers.len(), 3);
        assert_eq!(plan.layers[1].name, "lives-one-health");
        assert_eq!(plan.layers[1].when.option["lives"], ["one-health"]);
        assert_eq!(plan.file_count(), 2);
    }

    #[test]
    fn versions_with_the_same_files_need_no_layers() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "riivolution/m.xml", r#"<wiidisc version="1"><id game="RMG"/><options><section name="M"><option name="Region">
            <choice name="NTSC"><patch id="a"/></choice><choice name="PAL"><patch id="a"/></choice><choice name="NTSC-J"><patch id="a"/></choice></option></section></options>
            <patch id="a"><file disc="/StageData/A.arc" external="/M/a.arc" create="true"/></patch></wiidisc>"#);
        write(dir.path(), "M/a.arc", "a");
        let plan = build(&Layout::of(dir.path()), "RMGJ01", None).unwrap();
        assert!(plan.layers.is_empty());
        assert!(plan.options.is_empty());
        assert_eq!(plan.files.len(), 1);
    }

    #[test]
    fn a_mod_for_galaxy_2_is_named_as_that() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "riivolution/m.xml", r#"<wiidisc version="1"><id game="SB4"/></wiidisc>"#);
        write(dir.path(), "game/CustomCode/CustomCode_SB4E.bin", "x");
        let plan = build(&Layout::of(dir.path()), "RMGE01", None).unwrap();
        assert!(plan.blocked());
        assert!(plan.notes.iter().any(|n| n.text.contains("Super Mario Galaxy 2")), "{:?}", plan.notes);
    }

    #[test]
    fn names_and_versions_come_from_file_names() {
        assert_eq!(nice_name("KaizoMarioGalaxyRebalanced V2.1"), "Kaizo Mario Galaxy Rebalanced V2.1");
        assert_eq!(nice_name("super_mario_galaxy_the_green_stars_"), "Super Mario Galaxy The Green Stars");
        assert_eq!(nice_name("nmg_v1.6.0"), "Nmg v1.6.0");
        assert_eq!(split_version("Kaizo Mario Galaxy Rebalanced V2.1"), ("Kaizo Mario Galaxy Rebalanced".to_string(), Some("2.1".to_string())));
        assert_eq!(split_version("Nmg v1.6.0"), ("Nmg".to_string(), Some("1.6.0".to_string())));
        assert_eq!(split_version("Galaxy 2"), ("Galaxy 2".to_string(), None));
        assert_eq!(split_version("Green Stars"), ("Green Stars".to_string(), None));
    }

    #[test]
    fn folders_in_any_case_and_one_file_once() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "ObjectData/A.arc", "first");
        write(dir.path(), "objectdata2/a.arc", "x");
        write(dir.path(), "readme.txt", "note");
        write(dir.path(), "preview.png", "note");
        let plan = build(&Layout::of(dir.path()), "RMGE01", None).unwrap();
        assert_eq!(plan.files.len(), 1);
    }

    /// A loose file goes to the game's file of its name, alone or beside the disc's folders, and gives way to one of
    /// its name inside them; with no game it waits for one. A file of a kind no game has by itself never waits.
    #[test]
    fn a_loose_file_goes_where_the_game_has_its_name() {
        let discs = |plan: &Plan| plan.files.values().map(|f| f.disc.clone()).collect::<Vec<_>>();
        let lost = |plan: &Plan| plan.notes.iter().filter(|n| n.level == Level::Lost).map(|n| n.text.clone()).collect::<Vec<_>>();
        let (waits, no_file) = (say!("LumaLink.Plan.LooseFile", name = "Kuribo.arc"), say!("LumaLink.Plan.NoFileNamed", name = "song.mp3"));
        let store = store();
        let alone = tempfile::tempdir().unwrap();
        write(alone.path(), "Kuribo.arc", "loose");
        write(alone.path(), "song.mp3", "x");
        write(alone.path(), "readme.txt", "note");
        let plan = build(&Layout::of(alone.path()), "RMGE01", None).unwrap();
        assert!(plan.files.is_empty() && !plan.blocked(), "{:?}", plan.notes);
        assert_eq!((plan.needs_game.as_slice(), lost(&plan)), (&["Kuribo.arc".to_string()][..], vec![waits.clone(), no_file.clone()]));
        let plan = build(&Layout::of(alone.path()), "RMGE01", Some(&store)).unwrap();
        assert_eq!((discs(&plan), plan.needs_game.len(), lost(&plan)), (vec!["/ObjectData/Kuribo.arc".to_string()], 0, vec![no_file]));

        // Beside the disc's folders, the mod's own top folder over them.
        let beside = tempfile::tempdir().unwrap();
        write(beside.path(), "Mod/ObjectData/A.arc", "x");
        write(beside.path(), "Mod/Kuribo.arc", "loose");
        let plan = build(&Layout::of(beside.path()), "RMGE01", None).unwrap();
        assert_eq!((discs(&plan), plan.needs_game.as_slice(), lost(&plan)), (vec!["/ObjectData/A.arc".to_string()], &["Kuribo.arc".to_string()][..], vec![waits]));
        let plan = build(&Layout::of(beside.path()), "RMGE01", Some(&store)).unwrap();
        assert_eq!((discs(&plan), plan.needs_game.len(), lost(&plan).len()), (vec!["/ObjectData/A.arc".to_string(), "/ObjectData/Kuribo.arc".to_string()], 0, 0));

        // The same name in its folder: that one is the game's, whichever of the two comes first by name.
        let store = GameStore::from_paths("RMGE01", &["ObjectData", "ObjectData/Kuribo.arc", "ObjectData/Peach.arc"]);
        let both = tempfile::tempdir().unwrap();
        for name in ["Kuribo.arc", "Peach.arc"] {
            write(both.path(), name, "loose");
            write(both.path(), &format!("ObjectData/{name}"), "placed");
        }
        let plan = build(&Layout::of(both.path()), "RMGE01", Some(&store)).unwrap();
        assert_eq!(discs(&plan), ["/ObjectData/Kuribo.arc", "/ObjectData/Peach.arc"]);
        assert!(plan.files.values().all(|f| fs::read_to_string(&f.host).unwrap() == "placed"), "{:?}", plan.files);
    }

    /// A Riivolution patch may name a disc file without its folder, whole or a part of it: with no game given it waits
    /// for one as a loose file does, once however many choices name it. Before, a part was said to have no file of its
    /// name in the game, with no game to look in.
    #[test]
    fn a_patchs_file_named_without_its_folder_waits_for_the_game() {
        for how in ["", r#" offset="4" resize="false""#] {
            let dir = tempfile::tempdir().unwrap();
            let xml = format!(
                r#"<wiidisc version="1"><id game="RMG"/><options><section name="M"><option name="Look"><choice name="A"><patch id="p"/></choice><choice name="B"><patch id="p"/></choice></option></section></options>
                <patch id="p"><file disc="Kuribo.arc" external="/M/k.arc"{how}/></patch></wiidisc>"#
            );
            write(dir.path(), "riivolution/m.xml", &xml);
            write(dir.path(), "M/k.arc", "x");
            let plan = build(&Layout::of(dir.path()), "RMGE01", None).unwrap();
            assert_eq!(plan.needs_game, ["Kuribo.arc"], "{how}: {:?}", plan.notes);
            assert!(plan.notes.iter().any(|n| n.level == Level::Lost && n.text == say!("LumaLink.Plan.NoFolder", name = "Kuribo.arc")), "{how}: {:?}", plan.notes);
            assert!(!plan.blocked() && !plan.notes.iter().any(|n| n.text == say!("LumaLink.Plan.NoFileNamed", name = "Kuribo.arc")), "{how}: {:?}", plan.notes);
        }
    }

    #[test]
    fn a_mod_that_adds_a_galaxy_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "StageData/MyGalaxy/MyGalaxyScenario.arc", "x");
        let store = store();
        let plan = build(&Layout::of(dir.path()), "RMGE01", Some(&store)).unwrap();
        assert!(plan.adds_galaxy);
        assert!(plan.notes.iter().any(|n| n.text.contains("own saves")), "{:?}", plan.notes);
    }

    #[test]
    fn a_mod_for_one_version_converts_for_every_version() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "riivolution/m.xml", r#"<wiidisc version="1"><id game="RMGP"/><options><section name="M"><option name="On"><choice name="Yes"><patch id="p"/></choice></option></section></options><patch id="p"><folder disc="/StageData" external="/M/stage" create="true"/></patch></wiidisc>"#);
        write(dir.path(), "M/stage/a.arc", "x");
        let plan = build(&Layout::of(dir.path()), "RMGE01", None).unwrap();
        assert!(!plan.blocked(), "{:?}", plan.notes);
        assert_eq!(plan.files.len(), 1);
    }

    /// N-4073: two writes of a mod's own code to one address are listed each with its own bytes, the later one too.
    /// Before, the later was listed with the first one's bytes, so the listing hid the write that takes effect.
    #[test]
    fn two_writes_to_one_address_are_each_listed_with_their_bytes() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "riivolution/M.xml", r#"<wiidisc version="1"><id game="RMG"/><options><section name="M"><option name="On">
            <choice name="Enabled"><patch id="p"/></choice></option></section></options>
            <patch id="p"><memory offset="0x80001800" value="38600001"/><memory offset="0x80001800" value="38600002"/></patch></wiidisc>"#);
        let plan = build(&Layout::of(dir.path()), "RMGE01", None).unwrap();
        let at: Vec<&Vec<u8>> = plan.unknown_code.iter().filter(|u| u.address == 0x8000_1800).map(|u| &u.value).collect();
        assert_eq!(at, [&vec![0x38, 0x60, 0, 1], &vec![0x38, 0x60, 0, 2]], "{:?}", plan.unknown_code);
    }

    #[test]
    fn compiled_code_is_named_and_the_rest_applies() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "ObjectData/A.arc", "x");
        write(dir.path(), "CustomCode/CustomCode_USA.bin", "x");
        let plan = build(&Layout::of(dir.path()), "RMGE01", None).unwrap();
        assert_eq!(plan.files.len(), 1);
        assert!(plan.notes.iter().any(|n| n.level == Level::Lost && n.text.contains("CustomCode_USA.bin")), "{:?}", plan.notes);
    }

    #[test]
    fn a_pack_for_galaxy_2_is_refused_by_name() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "SB4/Neo/LayoutData/Buttons/a.png", "x");
        write(dir.path(), "readme.txt", "x");
        let plan = build(&Layout::of(dir.path()), "RMGE01", None).unwrap();
        assert!(plan.blocked());
        assert!(plan.notes.iter().any(|n| n.text.contains("Super Mario Galaxy 2")), "{:?}", plan.notes);
    }

    #[test]
    fn a_path_cannot_leave_the_mod() {
        let dir = tempfile::tempdir().unwrap();
        assert!(resolve(dir.path(), dir.path(), "../outside").is_none());
        assert!(resolve(dir.path(), dir.path(), "C:/outside").is_none());
    }

    /// A link in a downloaded mod (zip tools restore them on Linux and macOS) to a folder outside it: a patch that
    /// names the link, or a path through it, takes nothing from outside the mod into the converted `.luma` (M13).
    #[test]
    fn a_path_through_a_link_takes_nothing_from_outside_the_mod() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write(outside.path(), "secret.txt", "private");
        write(outside.path(), "deep/key.txt", "private");
        write(dir.path(), "M/stage/a.arc", "x");
        let link = dir.path().join("M").join("link");
        #[cfg(windows)]
        {
            // A junction: made without the rights a symbolic link needs.
            let made = std::process::Command::new("cmd.exe").arg("/c").arg("mklink").arg("/J").arg(&link).arg(outside.path()).output().unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        assert!(link.join("secret.txt").is_file(), "the link reaches outside");
        // And a link inside a folder that is walked.
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd.exe").arg("/c").arg("mklink").arg("/J").arg(dir.path().join("M").join("stage").join("inner")).arg(outside.path()).output().unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), dir.path().join("M/stage/inner")).unwrap();
        write(
            dir.path(),
            "riivolution/m.xml",
            r#"<wiidisc version="1"><id game="RMG"/><options><section name="M"><option name="On"><choice name="Yes"><patch id="p"/></choice></option></section></options><patch id="p">
            <folder disc="/StageData" external="/M/stage" recursive="true" create="true"/>
            <folder disc="/ObjectData" external="/M/link" recursive="true" create="true"/>
            <folder disc="/LayoutData" external="/M/LINK/deep" create="true"/>
            <file disc="/AudioRes/s.txt" external="/M/link/secret.txt" create="true"/>
            <file disc="/AudioRes/t.txt" external="link/deep/key.txt" create="true"/>
            </patch></wiidisc>"#,
        );
        let plan = build(&Layout::of(dir.path()), "RMGE01", None).unwrap();
        let from_outside: Vec<&PlannedFile> = plan.files.values().filter(|f| fs::read_to_string(&f.host).is_ok_and(|t| t == "private")).collect();
        assert!(from_outside.is_empty(), "{from_outside:?}");
        assert_eq!(plan.files.values().map(|f| f.disc.as_str()).collect::<Vec<_>>(), ["/StageData/a.arc"], "{:?}", plan.notes);

        // A mod that is a disc's files, its `files` folder a link, and one whose Riivolution file is a link: nothing
        // of either is taken.
        let other = tempfile::tempdir().unwrap();
        write(outside.path(), "StageData/secret.arc", "private");
        write(outside.path(), "x.xml", r#"<wiidisc version="1"><id game="RMG"/><options><section name="M"><option name="On"><choice name="Yes"><patch id="p"/></choice></option></section></options><patch id="p"><file disc="/StageData/b.arc" external="/M/b.arc" create="true"/></patch></wiidisc>"#);
        write(other.path(), "M/b.arc", "x");
        fs::create_dir_all(other.path().join("riivolution")).unwrap();
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd.exe").arg("/c").arg("mklink").arg("/J").arg(other.path().join("files")).arg(outside.path()).output().unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
            // A file link needs rights a junction does not: tried, and left out when refused.
            let _ = std::os::windows::fs::symlink_file(outside.path().join("x.xml"), other.path().join("riivolution").join("x.xml"));
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), other.path().join("files")).unwrap();
            std::os::unix::fs::symlink(outside.path().join("x.xml"), other.path().join("riivolution").join("x.xml")).unwrap();
        }
        let layout = Layout::of(other.path());
        assert!(layout.files_root.is_none(), "{:?}", layout.files_root);
        assert!(layout.patches.is_empty(), "{:?}", layout.patches.iter().map(|p| &p.xml).collect::<Vec<_>>());
        if let Ok(plan) = build(&layout, "RMGE01", None) {
            let from_outside: Vec<&PlannedFile> = plan.files.values().filter(|f| fs::read_to_string(&f.host).is_ok_and(|t| t == "private")).collect();
            assert!(from_outside.is_empty(), "{from_outside:?}");
        }
    }
}
