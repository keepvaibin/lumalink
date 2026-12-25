// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Game targets: the Nebula release a mod is made for. A target is that release's mod SDK (its `target.json`, its
//! self-description folder `luma` with the SDK headers in `luma/sdk` and the mods that come with the game in
//! `luma/mods`, and LumaKit's source in `lumakit`), and none of the game: no program, no game module, no shader. The
//! `luma` folder is laid out as an installed Nebula's `versions/<version>/luma`, so every command reads a target as it
//! reads the installed game.
//!
//! The targets, in the order a name is looked for:
//!
//! 1. added ones (`lumalink target add`), under LumaLink's targets folder ([`targets_folder`]): `<id>/target.json`;
//! 2. the ones that come with LumaLink: `targets/<id>/` beside its program, or under `LUMALINK_TARGETS`.
//!
//! An added target with a bundled one's id is used in its place (a newer SDK for the same release).
//!
//! The chosen target: `--target` (or `LUMALINK_TARGET`), else the one chosen in LumaLink's settings
//! (`lumalink target use`), else the newest there is. With none at all (a LumaLink built from source and not
//! installed) the target is this LumaLink's own ([`Target::own`]): its store version and Nebula release, with no SDK
//! of its own, so the installed game's self-description is used as before.
//!
//! Each target has its own game files: `<targets folder>/<id>/game.pak`, prepared from the player's disc by
//! [`import_disc`]. An installed Nebula's game.pak is never written.

use crate::say;
use anyhow::{bail, Context, Result};
use luma_validate::semver::{Range, Version};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// A target's description file.
pub const MANIFEST: &str = "target.json";

include!(concat!(env!("OUT_DIR"), "/nebula_release.rs"));

/// The first Nebula release the chosen target is for (its `min_nebula`): what a new or converted mod's `nebula` range
/// starts at and what a mod's own range is checked against. This LumaLink's own release when no target is there.
pub fn floor() -> String {
    chosen(None).map_or_else(|_| RELEASE.to_string(), |t| t.manifest.min_nebula)
}

/// The mod API of the luma.h this LumaLink builds against (`#define LUMA_API` in Nebula's native/include/luma.h; a
/// test reads it there).
pub const LUMA_API: u32 = 1;

/// `target.json`: schema 2 (CONTRACT-M1-M2 2.1, what Nebula installs write in `luma/` and LumaLink's SDKs carry), or
/// the first form, with no `schema` (LumaLink 1.0's SDKs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// `nebula-<major>.<minor>`: 3 to 64 of a-z, 0-9, '-' and '.', starting with a letter.
    pub id: String,
    /// As people read it: `Nebula 2.0` (schema 2's `display_name`).
    pub name: String,
    /// The Nebula versions it is for, as a range (`>=2.0.0 <3.0.0`; schema 2's `nebula_range`).
    pub nebula: String,
    /// The first Nebula version it is for.
    pub min_nebula: String,
    /// The game store's form of its game files (store_version.inc; schema 2's `store_schema.major`).
    pub store_version: u32,
    /// Additions to that form a reader of it reads all the same (store_minor.inc; schema 2's `store_schema.minor`, 0
    /// in the first form). An installed game is ready for the target when its minor is this or more.
    pub store_minor: u32,
    /// The mod API of its luma.h (the first form's `luma_api`; schema 2's `lumacore_api` major).
    pub luma_api: u32,
    /// The LumaCore line, `1.<highest service minor>` (schema 2).
    pub lumacore_api: Option<String>,
    /// The Nebula release the SDK was made from (schema 2).
    pub bundled_nebula: Option<String>,
    /// The version of the LumaKit in its `mods` (schema 2; none when it has none).
    pub lumakit_version: Option<String>,
    /// The self-description folder, from target.json's own folder: `luma` in LumaLink's SDKs, `.` in an install's
    /// `luma/` (schema 2's `names_dir`). The SDK headers are its `sdk` folder.
    pub names_dir: String,
    /// What the game serves, beside target.json (schema 2's `capabilities_file`).
    pub capabilities_file: Option<String>,
}

/// target.json's schema this LumaLink writes; it reads 2 and the first form.
pub const SCHEMA: u32 = 2;

/// Why a target.json is refused: the field, in the manifest's own words.
fn bad_field(path: &Path, field: &str) -> anyhow::Error {
    anyhow::anyhow!(say!("LumaLink.Target.Bad.Field", path = path.display(), field = field))
}

/// A path in target.json: relative, `/` between its parts, no `..`, `.` alone for target.json's own folder.
fn inner_path(text: &str) -> bool {
    text == "." || (!text.is_empty() && !text.starts_with('/') && !text.contains('\\') && !text.contains(':') && text.split('/').all(|p| !p.is_empty() && p != "." && p != ".."))
}

impl Manifest {
    /// Reads and checks a target.json.
    pub fn read(path: &Path) -> Result<Manifest> {
        let bytes = std::fs::read(path).with_context(|| say!("LumaLink.CannotRead", path = path.display()))?;
        let bad = |why: String| anyhow::anyhow!(say!("LumaLink.Target.Bad.Manifest", path = path.display(), why = why));
        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
        let manifest = match value.get("schema") {
            None => {
                let first: FirstForm = serde_json::from_value(value).map_err(|e| bad(e.to_string()))?;
                Manifest {
                    id: first.id,
                    name: first.name,
                    nebula: first.nebula,
                    min_nebula: first.min_nebula,
                    store_version: first.store_version,
                    store_minor: 0,
                    luma_api: first.luma_api,
                    lumacore_api: None,
                    bundled_nebula: None,
                    lumakit_version: None,
                    names_dir: "luma".into(),
                    capabilities_file: None,
                }
            }
            Some(schema) if schema.as_u64() == Some(u64::from(SCHEMA)) => {
                let two: SchemaTwo = serde_json::from_value(value).map_err(|e| bad(e.to_string()))?;
                let api = two.lumacore_api.split('.').next().and_then(|m| m.parse::<u32>().ok()).filter(|_| two.lumacore_api.split('.').count() == 2 && two.lumacore_api.split('.').all(|p| p.parse::<u32>().is_ok()));
                let Some(luma_api) = api else { return Err(bad_field(path, "lumacore_api")) };
                // The SDK headers are the self-description's `sdk` folder, as every reader of a target finds them.
                let sdk_is_names = Path::new(&two.names_dir).join("sdk") == Path::new(&two.sdk_dir) || (two.names_dir == "." && two.sdk_dir == "sdk");
                if !inner_path(&two.names_dir) {
                    return Err(bad_field(path, "names_dir"));
                }
                if !inner_path(&two.sdk_dir) || !sdk_is_names {
                    return Err(bad_field(path, "sdk_dir"));
                }
                if two.capabilities_file.as_deref().is_some_and(|c| !inner_path(c) || c == ".") {
                    return Err(bad_field(path, "capabilities_file"));
                }
                Manifest {
                    id: two.id,
                    name: two.display_name,
                    nebula: two.nebula_range,
                    min_nebula: two.min_nebula,
                    store_version: two.store_schema.major,
                    store_minor: two.store_schema.minor,
                    luma_api,
                    lumacore_api: Some(two.lumacore_api),
                    bundled_nebula: Some(two.bundled_nebula),
                    lumakit_version: two.lumakit_version,
                    names_dir: two.names_dir,
                    capabilities_file: two.capabilities_file,
                }
            }
            Some(_) => return Err(bad_field(path, "schema")),
        };
        manifest.check(path)?;
        Ok(manifest)
    }

    /// As schema 2 writes it: keys in the contract's order, LF, a final newline. `lumacore_api` and
    /// `bundled_nebula` the first form lacks are its `luma_api`.0 and its `min_nebula`.
    pub fn to_json(&self) -> String {
        let text = |s: &str| serde_json::Value::String(s.to_string()).to_string();
        let lumakit = self.lumakit_version.as_deref().map_or_else(|| "null".to_string(), text);
        let caps = self.capabilities_file.as_deref().map_or_else(|| "null".to_string(), text);
        let sdk = if self.names_dir == "." { "sdk".to_string() } else { format!("{}/sdk", self.names_dir) };
        format!(
            "{{\n  \"schema\": {SCHEMA},\n  \"id\": {},\n  \"display_name\": {},\n  \"nebula_range\": {},\n  \"min_nebula\": {},\n  \"bundled_nebula\": {},\n  \"store_schema\": {{ \"major\": {}, \"minor\": {} }},\n  \"lumacore_api\": {},\n  \"lumakit_version\": {lumakit},\n  \"sdk_dir\": {},\n  \"names_dir\": {},\n  \"capabilities_file\": {caps}\n}}\n",
            text(&self.id),
            text(&self.name),
            text(&self.nebula),
            text(&self.min_nebula),
            text(self.bundled_nebula.as_deref().unwrap_or(&self.min_nebula)),
            self.store_version,
            self.store_minor,
            text(self.lumacore_api.as_deref().unwrap_or(&format!("{}.0", self.luma_api))),
            text(&sdk),
            text(&self.names_dir),
        )
    }

    fn check(&self, path: &Path) -> Result<()> {
        if !id_fits(&self.id) {
            return Err(bad_field(path, "id"));
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 64 || self.name.chars().any(char::is_control) {
            return Err(bad_field(path, "name"));
        }
        let range = Range::parse(&self.nebula).ok_or_else(|| bad_field(path, "nebula"))?;
        let first = Version::parse(&self.min_nebula).ok_or_else(|| bad_field(path, "min_nebula"))?;
        if !range.holds(&first) {
            return Err(bad_field(path, "min_nebula"));
        }
        if self.store_version == 0 {
            return Err(bad_field(path, "store_version"));
        }
        if self.luma_api == 0 {
            return Err(bad_field(path, if self.lumacore_api.is_some() { "lumacore_api" } else { "luma_api" }));
        }
        if let Some(bundled) = &self.bundled_nebula {
            if !Version::parse(bundled).is_some_and(|v| range.holds(&v) && v >= first) {
                return Err(bad_field(path, "bundled_nebula"));
            }
        }
        if self.lumakit_version.as_deref().is_some_and(|k| Version::parse(k).is_none()) {
            return Err(bad_field(path, "lumakit_version"));
        }
        Ok(())
    }

    /// Whether a Nebula version is one this target is for; a version that is not a version (a build's own name) is
    /// left to the store version to judge.
    pub fn holds(&self, nebula: &str) -> bool {
        let (Some(range), Some(first)) = (Range::parse(&self.nebula), Version::parse(&self.min_nebula)) else { return false };
        Version::parse(nebula).is_none_or(|v| range.holds(&v) && v >= first)
    }

    /// Whether a Nebula version is past this target's range (a newer release than it is for).
    pub fn older_than(&self, nebula: &str) -> bool {
        let (Some(range), Some(v)) = (Range::parse(&self.nebula), Version::parse(nebula)) else { return false };
        let first = Version::parse(&self.min_nebula);
        !range.holds(&v) && first.is_some_and(|f| v > f)
    }
}

/// target.json's first form (no `schema`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FirstForm {
    id: String,
    name: String,
    nebula: String,
    min_nebula: String,
    store_version: u32,
    luma_api: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoreSchema {
    major: u32,
    minor: u32,
}

/// target.json schema 2 (CONTRACT-M1-M2 2.1).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SchemaTwo {
    #[allow(dead_code)]
    schema: u32,
    id: String,
    display_name: String,
    nebula_range: String,
    min_nebula: String,
    bundled_nebula: String,
    store_schema: StoreSchema,
    lumacore_api: String,
    lumakit_version: Option<String>,
    sdk_dir: String,
    names_dir: String,
    capabilities_file: Option<String>,
}

/// A target id: 3 to 64 of a-z, 0-9, '-' and '.', starting with a letter, with no ".." and not ending in '.'; a
/// folder name on every system.
fn id_fits(id: &str) -> bool {
    (3..=64).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        && !id.contains("..")
        && !id.ends_with('.')
}

/// Where a target comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Installed with LumaLink.
    Bundled,
    /// Added by the person (`lumalink target add`).
    Added,
    /// This LumaLink's own, with no SDK folder.
    Own,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub manifest: Manifest,
    /// The SDK's folder (target.json, luma, lumakit); none for [`Origin::Own`].
    pub folder: Option<PathBuf>,
    pub origin: Origin,
}

impl Target {
    /// This LumaLink's own target: the Nebula release its validator and cooker come from ([`RELEASE`], the linked
    /// tree's) and the store version its cooker writes, with no SDK folder.
    pub fn own() -> Target {
        let release = Version::parse(RELEASE).expect("the linked tree's release is a version");
        let manifest = Manifest {
            id: format!("nebula-{}.{}", release.major, release.minor),
            name: format!("Nebula {}.{}", release.major, release.minor),
            nebula: format!(">={}.{}.0 <{}.0.0", release.major, release.minor, release.major + 1),
            min_nebula: format!("{}.{}.0", release.major, release.minor),
            store_version: nebula_import::cook::store::VERSION,
            store_minor: nebula_import::cook::store::MINOR,
            luma_api: LUMA_API,
            lumacore_api: None,
            bundled_nebula: None,
            lumakit_version: None,
            names_dir: "luma".into(),
            capabilities_file: None,
        };
        Target { manifest, folder: None, origin: Origin::Own }
    }

    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    /// The SDK's self-description folder (function rows, types, luma/sdk, luma/mods), when it has one.
    pub fn self_description(&self) -> Option<PathBuf> {
        let folder = self.folder.as_ref()?;
        let folder = if self.manifest.names_dir == "." { folder.clone() } else { folder.join(&self.manifest.names_dir) };
        folder.is_dir().then_some(folder)
    }

    /// LumaKit's source for this target, when its SDK has it.
    pub fn kit_source(&self) -> Option<PathBuf> {
        let folder = self.folder.as_ref()?.join("lumakit");
        folder.join("luma.json").is_file().then_some(folder)
    }

    /// Where this target's own game files go (`<targets folder>/<id>/game.pak`); none when the system names no home.
    pub fn game_path(&self) -> Option<PathBuf> {
        Some(targets_folder()?.join(&self.manifest.id).join("game.pak"))
    }

    /// This target's own game files, when they are there and of its store version.
    pub fn imported_game(&self) -> Option<PathBuf> {
        let pak = self.game_path()?;
        (store_version(&pak) == Some(self.manifest.store_version)).then_some(pak)
    }

    /// Whether a name is this target's: its id, its id without `nebula-` (`2.0`), or its name (`Nebula 2.0`).
    pub fn answers_to(&self, asked: &str) -> bool {
        let asked = asked.trim();
        self.manifest.id == asked || self.manifest.id.strip_prefix("nebula-") == Some(asked) || self.manifest.name.eq_ignore_ascii_case(asked)
    }
}

/// The store version a game.pak's header names; none when the file does not open or is no game store.
pub fn store_version(pak: &Path) -> Option<u32> {
    use std::io::Read;
    let mut header = [0u8; 12];
    std::fs::File::open(pak).ok()?.read_exact(&mut header).ok()?;
    (&header[..8] == nebula_import::cook::store::MAGIC).then(|| u32::from_le_bytes(header[8..12].try_into().unwrap()))
}

/// LumaLink's targets folder: the added targets and every target's game files. `LUMALINK_DATA`'s `targets` when it is
/// set; on Linux and the BSDs `$XDG_DATA_HOME/lumalink/targets`, else `~/.local/share/lumalink/targets` (game files are
/// data, not settings); elsewhere `targets` in LumaLink's data folder (`%LOCALAPPDATA%\LumaLink`,
/// `~/Library/Application Support/LumaLink`).
pub fn targets_folder() -> Option<PathBuf> {
    let named = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    if let Some(data) = named("LUMALINK_DATA") {
        return Some(data.join("targets"));
    }
    if cfg!(any(windows, target_vendor = "apple")) {
        return crate::update::data_folder().map(|d| d.join("targets"));
    }
    named("XDG_DATA_HOME")
        .map(|x| x.join("lumalink"))
        .or_else(|| named("HOME").map(|h| h.join(".local").join("share").join("lumalink")))
        .map(|d| d.join("targets"))
}

/// The folder of the targets that come with LumaLink: `LUMALINK_TARGETS`, else `targets` beside its program.
pub fn bundled_folder() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("LUMALINK_TARGETS").map(PathBuf::from).filter(|p| p.is_absolute()) {
        return Some(named);
    }
    Some(std::env::current_exe().ok()?.parent()?.join("targets"))
}

/// The targets in a folder of targets, each `<id>/target.json` that reads and whose id is its folder's name.
fn targets_in(folder: &Path, origin: Origin) -> Vec<Target> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else { return out };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.join(MANIFEST).is_file()).collect();
    folders.sort();
    for f in folders {
        let Ok(manifest) = Manifest::read(&f.join(MANIFEST)) else { continue };
        if f.file_name().is_some_and(|n| n == manifest.id.as_str()) {
            out.push(Target { manifest, folder: Some(f), origin });
        }
    }
    out
}

/// Every target there is, added and bundled (an added one in place of a bundled one of its id), newest first; this
/// LumaLink's own when there is none.
pub fn all() -> Vec<Target> {
    all_in(targets_folder().as_deref(), bundled_folder().as_deref())
}

/// [`all`] with its folders given (tests give private ones).
pub fn all_in(added: Option<&Path>, bundled: Option<&Path>) -> Vec<Target> {
    let mut out: Vec<Target> = added.map(|a| targets_in(a, Origin::Added)).unwrap_or_default();
    for t in bundled.map(|b| targets_in(b, Origin::Bundled)).unwrap_or_default() {
        if !out.iter().any(|o| o.manifest.id == t.manifest.id) {
            out.push(t);
        }
    }
    if out.is_empty() {
        out.push(Target::own());
    }
    let first = |t: &Target| Version::parse(&t.manifest.min_nebula);
    out.sort_by(|a, b| first(b).cmp(&first(a)).then_with(|| a.manifest.id.cmp(&b.manifest.id)));
    out
}

/// The chosen target among `all`: `asked` (`--target`), else `LUMALINK_TARGET`, else the one LumaLink's settings
/// name, else the newest.
pub fn chosen(asked: Option<&str>) -> Result<Target> {
    let env = std::env::var("LUMALINK_TARGET").ok().filter(|v| !v.trim().is_empty());
    let saved = crate::update::Settings::load().target;
    chosen_of(all(), asked.or(env.as_deref()), saved.as_deref())
}

/// [`chosen`] from a list: a name asked for must be one of them; a saved one that is gone is passed over.
pub fn chosen_of(all: Vec<Target>, asked: Option<&str>, saved: Option<&str>) -> Result<Target> {
    if let Some(asked) = asked {
        return find(&all, asked).cloned().with_context(|| unknown(&all, asked));
    }
    if let Some(t) = saved.and_then(|s| find(&all, s)) {
        return Ok(t.clone());
    }
    all.into_iter().next().context("no target")
}

fn find<'a>(all: &'a [Target], asked: &str) -> Option<&'a Target> {
    all.iter().find(|t| t.manifest.id == asked.trim()).or_else(|| all.iter().find(|t| t.answers_to(asked)))
}

fn unknown(all: &[Target], asked: &str) -> String {
    let list: Vec<&str> = all.iter().map(Target::id).collect();
    say!("LumaLink.Target.Unknown", asked = asked, list = list.join(", "))
}

/// Makes `asked` the chosen target in LumaLink's settings.
pub fn use_target(asked: &str) -> Result<Target> {
    let all = all();
    let target = find(&all, asked).cloned().with_context(|| unknown(&all, asked))?;
    let mut settings = crate::update::Settings::load();
    settings.target = Some(target.manifest.id.clone());
    settings.save()?;
    Ok(target)
}

/// Adds a target's SDK (a folder, or a .zip of one: target.json at its top or in its one folder) to LumaLink's targets
/// folder, in place of an added one of its id. Checked first: target.json reads, the self-description holds function
/// rows and luma/sdk/luma.h, and nothing in it is a link or names a path outside it. Nothing is changed when a check
/// fails.
pub fn add(from: &Path) -> Result<Target> {
    let root = targets_folder().with_context(|| say!("LumaLink.Update.NoFolder"))?;
    add_into(from, &root)
}

/// [`add`] into a targets folder given (tests give a private one).
pub fn add_into(from: &Path, root: &Path) -> Result<Target> {
    add_keeping(from, root, bundled_folder().as_deref())
}

/// [`add_into`] with the bundled targets' folder given. An SDK without a dev toolkit (a Nebula's own `luma` folder has
/// none) keeps the one Dev Mode had for its id: the replaced target's, else the bundled target's.
pub fn add_keeping(from: &Path, root: &Path, bundled: Option<&Path>) -> Result<Target> {
    std::fs::create_dir_all(root).with_context(|| root.display().to_string())?;
    let work = tempfile::Builder::new().prefix(".adding-").tempdir_in(root).with_context(|| root.display().to_string())?;
    let unpacked = work.path().join("sdk");
    if from.is_dir() {
        copy_folder(from, &unpacked, &|_| true)?;
    } else {
        unzip(from, &unpacked)?;
    }
    // A zip of the folder: target.json in its one folder.
    let top = if unpacked.join(MANIFEST).is_file() {
        unpacked.clone()
    } else {
        let mut inner = std::fs::read_dir(&unpacked)?.flatten().map(|e| e.path()).filter(|p| p.is_dir());
        match (inner.next(), inner.next()) {
            (Some(one), None) if one.join(MANIFEST).is_file() => one,
            _ => bail!(say!("LumaLink.Target.Bad.NoManifest", path = from.display())),
        }
    };
    let manifest = Manifest::read(&top.join(MANIFEST))?;
    let luma = if manifest.names_dir == "." { top.clone() } else { top.join(&manifest.names_dir) };
    let has_rows = walkdir::WalkDir::new(&luma).into_iter().flatten().any(|e| e.path().extension().is_some_and(|x| x == "rows"));
    if !has_rows {
        bail!(say!("LumaLink.Target.Bad.NoRows", path = from.display()));
    }
    if !luma.join("sdk").join("luma.h").is_file() {
        bail!(say!("LumaLink.Target.Bad.NoSdk", path = from.display()));
    }
    if let Some(game) = game_file_in(&top) {
        bail!(say!("LumaLink.Target.Bad.GameFile", path = from.display(), entry = game));
    }
    let place = root.join(&manifest.id);
    // A dev toolkit the SDK lacks: the replaced target's, else the bundled one of the id, copied before the old folder
    // goes.
    if crate::dev::toolkit(&top).is_none() {
        let had = crate::dev::toolkit(&place).or_else(|| crate::dev::toolkit(&bundled?.join(&manifest.id)));
        if let Some(file) = had {
            let into = top.join(crate::dev::TOOLKIT);
            std::fs::create_dir_all(&into)?;
            std::fs::copy(&file, into.join(file.file_name().unwrap_or_default()))?;
        }
    }
    // The target's game files stay: only its SDK is replaced.
    let kept = place.join("game.pak");
    let kept_pak = work.path().join("game.pak");
    if kept.is_file() {
        std::fs::rename(&kept, &kept_pak)?;
    }
    let replaced = (|| -> Result<()> {
        if place.exists() {
            std::fs::remove_dir_all(&place).with_context(|| place.display().to_string())?;
        }
        std::fs::rename(&top, &place).with_context(|| place.display().to_string())?;
        Ok(())
    })();
    if kept_pak.is_file() {
        std::fs::create_dir_all(&place)?;
        std::fs::rename(&kept_pak, &kept)?;
    }
    replaced?;
    Ok(Target { manifest, folder: Some(place), origin: Origin::Added })
}

/// The installed Nebula's own target (its `luma/target.json`, self-description, SDK headers and shipped mods), added
/// as [`add`] adds an SDK: a Nebula newer than every target this LumaLink has is then a target with no LumaLink update.
pub fn sync() -> Result<Target> {
    let root = targets_folder().with_context(|| say!("LumaLink.Update.NoFolder"))?;
    let installed = crate::installed::Installed::find().with_context(|| say!("LumaLink.Target.Sync.None"))?;
    let luma = installed.self_description().with_context(|| say!("LumaLink.Target.Sync.None"))?;
    sync_from(&luma, &root)
}

/// [`sync`] from an installed Nebula's `luma` folder, into a targets folder given.
pub fn sync_from(luma: &Path, root: &Path) -> Result<Target> {
    let file = luma.join(MANIFEST);
    if !file.is_file() {
        bail!(say!("LumaLink.Target.Sync.Older", path = luma.display()));
    }
    let mut manifest = Manifest::read(&file)?;
    // Laid out as an SDK is: target.json beside the self-description folder, which keeps the install's own folders.
    fn inner(path: &str) -> String {
        if path == "." { "luma".to_string() } else { format!("luma/{path}") }
    }
    manifest.names_dir = inner(&manifest.names_dir);
    manifest.capabilities_file = manifest.capabilities_file.as_deref().map(inner);
    let staged = tempfile::Builder::new().prefix(".syncing-").tempdir_in({
        std::fs::create_dir_all(root).with_context(|| root.display().to_string())?;
        root
    })?;
    let names = staged.path().join(&manifest.names_dir);
    copy_folder(luma, &names, &is_target_file)?;
    std::fs::remove_file(names.join(MANIFEST))?;
    std::fs::write(staged.path().join(MANIFEST), manifest.to_json())?;
    add_into(staged.path(), root)
}

/// The first file in a target that is part of the game itself, which a target never holds: the program, the game
/// module, a renderer, shaders, game files.
pub fn game_file_in(folder: &Path) -> Option<String> {
    for entry in walkdir::WalkDir::new(folder).into_iter().flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if entry.file_type().is_file() && is_game_file(&name) {
            return Some(entry.path().strip_prefix(folder).unwrap_or(entry.path()).display().to_string());
        }
    }
    None
}

/// Whether a file name is one of the game's own: its programs and game module (by name, as a program or library:
/// `smg_game.luma-self.json` is the self-description's), its renderers' shaders, game files, a packaged game.
pub fn is_game_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let (stem, rest) = name.split_once('.').unwrap_or((&name, ""));
    let program = rest.is_empty() || matches!(rest, "exe" | "dll" | "so" | "dylib" | "pdb") || rest.starts_with("so.");
    let game_stem = matches!(stem, "nebula" | "nebulad11" | "nebulavk" | "smg_game" | "smg_game_plain" | "libsmg_game" | "libsmg_game_plain" | "nebula-import" | "nebula_import" | "libnebula_import");
    (game_stem && program) || [".pak", ".cso", ".dxil", ".spv", ".metallib", ".apk", ".ipa", ".appimage"].iter().any(|e| name.ends_with(e))
}

/// Whether a file of a self-description folder (its path inside it) is one a target keeps: the function rows, the
/// JSON descriptions, the bundled mods and the SDK headers. An install's folder also holds the game's build inputs
/// beside the rows (sources and their side files); LumaLink reads none of them, and a target never holds them.
pub fn is_target_file(relative: &Path) -> bool {
    let name = relative.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let in_sdk = relative.components().next().is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("sdk"));
    in_sdk || [".rows", ".json", ".luma"].iter().any(|e| name.ends_with(e))
}

/// `from` into `to`, the files `keep` takes (by their path inside `from`); a link anywhere is refused.
fn copy_folder(from: &Path, to: &Path, keep: &dyn Fn(&Path) -> bool) -> Result<()> {
    for entry in walkdir::WalkDir::new(from).follow_links(false) {
        let entry = entry.with_context(|| say!("LumaLink.CannotRead", path = from.display()))?;
        let relative = entry.path().strip_prefix(from).unwrap_or(entry.path());
        if entry.path_is_symlink() {
            bail!(say!("LumaLink.Target.Bad.Link", path = from.display(), entry = relative.display()));
        }
        let out = to.join(relative);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&out).with_context(|| out.display().to_string())?;
        } else if keep(relative) {
            std::fs::copy(entry.path(), &out).with_context(|| out.display().to_string())?;
        }
    }
    Ok(())
}

/// A .zip unpacked into `to`, each entry's name checked first: none absolute, none with `..`, none a link.
fn unzip(from: &Path, to: &Path) -> Result<()> {
    let file = std::fs::File::open(from).with_context(|| say!("LumaLink.CannotRead", path = from.display()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| anyhow::anyhow!(say!("LumaLink.Target.Bad.NoManifest", path = from.display())))?;
    std::fs::create_dir_all(to)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        let Some(relative) = entry.enclosed_name() else { bail!(say!("LumaLink.Target.Bad.Path", path = from.display(), entry = name)) };
        if entry.is_symlink() {
            bail!(say!("LumaLink.Target.Bad.Link", path = from.display(), entry = name));
        }
        let out = to.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut written = std::fs::File::create(&out).with_context(|| out.display().to_string())?;
        std::io::copy(&mut entry, &mut written).with_context(|| out.display().to_string())?;
    }
    Ok(())
}

/// The chosen target with the installed game against it: where every command takes its game files and self-description
/// from when none is named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub target: Target,
    pub link: crate::installed::GameLink,
}

impl Session {
    /// The target `asked` for (or the chosen one), with the installed game found where the launcher keeps it.
    pub fn find(asked: Option<&str>) -> Result<Session> {
        let target = chosen(asked)?;
        let link = crate::installed::GameLink::find(&target);
        Ok(Session { target, link })
    }

    /// `target` with `found` as the installed game.
    pub fn of(target: Target, found: Option<crate::installed::Installed>) -> Session {
        let link = crate::installed::GameLink::of(&target, found);
        Session { target, link }
    }

    /// The installed game, when it is ready for the target.
    pub fn installed(&self) -> Option<&crate::installed::Installed> {
        self.link.ready()
    }

    /// The game files: the installed Nebula's when it is ready, else the target's own imported ones.
    pub fn game(&self) -> Option<PathBuf> {
        self.installed().map(|f| f.pak.clone()).or_else(|| self.target.imported_game())
    }

    /// The game's self-description: the installed Nebula's when it is ready and has one, else the target's SDK's.
    pub fn names(&self) -> Option<PathBuf> {
        self.installed().and_then(crate::installed::Installed::self_description).or_else(|| self.target.self_description())
    }

    /// The refusal for no game files: the link's words when a Nebula is there but not ready, then what to do.
    pub fn no_game(&self) -> String {
        say!("LumaLink.NoGame", name = self.target.name(), needed = self.target.manifest.min_nebula)
    }

    /// The refusal for no self-description.
    pub fn no_names(&self) -> String {
        say!("LumaLink.NoNames", name = self.target.name(), needed = self.target.manifest.min_nebula)
    }
}

/// What an import made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imported {
    pub pak: PathBuf,
    pub game_id: String,
    pub bytes: u64,
}

/// The player's own disc image (.iso, .rvz, .wbfs and the other images Nebula reads, or an extracted folder)
/// prepared as `target`'s game files, as Nebula's Setup prepares them, by the same importer. The file is written beside
/// its place and put there only when whole: a stopped or failed import changes nothing. `progress` is told the bytes
/// done and the whole; false stops it.
pub fn import_disc(target: &Target, disc: &Path, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<Imported> {
    let pak = target.game_path().with_context(|| say!("LumaLink.Update.NoFolder"))?;
    import_disc_to(target, disc, &pak, progress)
}

fn import_disc_to(target: &Target, disc: &Path, pak: &Path, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<Imported> {
    use nebula_import::cook::store::{MINOR, VERSION};
    if target.manifest.store_version != VERSION || target.manifest.store_minor > MINOR {
        // Game files of another form than this LumaLink's cooker writes: the installed Nebula's importer writes them,
        // when that Nebula serves the target.
        let Some(importer) = crate::installed::Installed::find().filter(|i| serves(i, target)).and_then(|i| i.importer()) else {
            bail!(say!("LumaLink.Import.OtherTarget", name = target.name(), own = Target::own().name()));
        };
        return import_with(&importer, disc, pak, progress);
    }
    let identity = nebula_import::identify_input(disc).map_err(|e| anyhow::anyhow!(say!("LumaLink.Import.NotADisc", disc = disc.display(), why = format!("{e:#}"))))?;
    if !identity.supported {
        bail!(say!("LumaLink.Import.NotSupported", disc = disc.display(), game = identity.game_id));
    }
    let mut partition = nebula_import::Partition::open(disc).map_err(|e| anyhow::anyhow!(say!("LumaLink.Import.NotADisc", disc = disc.display(), why = format!("{e:#}"))))?;
    let mut stopped = false;
    let result = partition.write_cooked_pak(pak, &mut |done, whole| {
        let go = progress(done, whole);
        stopped |= !go;
        go
    });
    match result {
        Ok((bytes, _)) => Ok(Imported { pak: pak.to_path_buf(), game_id: identity.game_id, bytes }),
        Err(_) if stopped => bail!(say!("LumaLink.Import.Stopped")),
        Err(e) => Err(e.context(say!("LumaLink.Import.Failed", disc = disc.display()))),
    }
}

/// Whether `installed` is a Nebula whose own target (its luma/target.json) writes the game files `target` needs: the
/// same store form, and its additions or more.
fn serves(installed: &crate::installed::Installed, target: &Target) -> bool {
    installed.target().is_some_and(|own| own.store_version == target.manifest.store_version && own.store_minor >= target.manifest.store_minor)
}

/// The disc imported by an installed Nebula's importer (`nebula-import import <disc> --output <folder>`, which prints
/// `PROGRESS <done> <whole>` lines), its game.pak then put at `pak`.
pub fn import_with(importer: &Path, disc: &Path, pak: &Path, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<Imported> {
    use std::io::BufRead;
    let identity = nebula_import::identify_input(disc).ok();
    let parent = pak.parent().with_context(|| pak.display().to_string())?;
    std::fs::create_dir_all(parent).with_context(|| parent.display().to_string())?;
    let work = tempfile::Builder::new().prefix(".importing-").tempdir_in(parent).with_context(|| parent.display().to_string())?;
    let content = work.path().join("content");
    let mut child = std::process::Command::new(importer)
        .arg("import")
        .arg(disc)
        .arg("--output")
        .arg(&content)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| say!("LumaLink.Import.Failed", disc = disc.display()))?;
    let stdout = child.stdout.take().expect("piped");
    let mut stopped = false;
    for line in std::io::BufReader::new(stdout).lines().map_while(std::result::Result::ok) {
        let mut parts = line.strip_prefix("PROGRESS ").unwrap_or("").split(' ').map(str::parse::<u64>);
        if let (Some(Ok(done)), Some(Ok(whole))) = (parts.next(), parts.next()) {
            if !progress(done, whole) {
                stopped = true;
                let _ = child.kill();
                break;
            }
        }
    }
    let mut said = String::new();
    if let Some(mut err) = child.stderr.take() {
        use std::io::Read;
        let _ = err.read_to_string(&mut said);
    }
    let status = child.wait().with_context(|| say!("LumaLink.Import.Failed", disc = disc.display()))?;
    if stopped {
        bail!(say!("LumaLink.Import.Stopped"));
    }
    let cooked = content.join("game.pak");
    if !status.success() || !cooked.is_file() {
        return Err(anyhow::anyhow!(said.trim().to_string()).context(say!("LumaLink.Import.Failed", disc = disc.display())));
    }
    std::fs::rename(&cooked, pak).with_context(|| pak.display().to_string())?;
    let bytes = std::fs::metadata(pak).map(|m| m.len()).unwrap_or(0);
    Ok(Imported { pak: pak.to_path_buf(), game_id: identity.map(|i| i.game_id).unwrap_or_default(), bytes })
}

/// Removes `target`'s game files; false when there were none.
pub fn remove_imported(target: &Target) -> Result<bool> {
    let Some(pak) = target.game_path() else { return Ok(false) };
    if !pak.is_file() {
        return Ok(false);
    }
    std::fs::remove_file(&pak).with_context(|| pak.display().to_string())?;
    // The target's folder goes too when nothing else is in it (a bundled target's holds only its game files).
    if let Some(folder) = pak.parent() {
        let _ = std::fs::remove_dir(folder);
    }
    Ok(true)
}

/// LumaLink's own files in its targets folder: every file of each added target (a folder with its target.json, an
/// add left half done in `.adding-*`), and each target's game files with an import left half done. Links are not
/// followed; nothing else there is LumaLink's.
pub fn own_files(targets: &Path) -> Vec<PathBuf> {
    let is_file = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_file());
    let mut out = Vec::new();
    for entry in std::fs::read_dir(targets).into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let folder = entry.path();
        let adding = entry.file_name().to_string_lossy().starts_with(".adding-");
        if adding || is_file(&folder.join(MANIFEST)) {
            out.extend(walkdir::WalkDir::new(&folder).follow_links(false).into_iter().flatten().filter(|e| e.file_type().is_file()).map(walkdir::DirEntry::into_path));
        } else {
            out.extend(["game.pak", ".game.pak.importing"].iter().map(|n| folder.join(n)).filter(|p| is_file(p)));
        }
    }
    out.sort();
    out
}

/// Removes [`own_files`] (LumaLink's uninstall), then each folder that leaves empty, `targets` included. Anything else
/// stays, and so does every folder that holds it.
pub fn remove_own(targets: &Path) {
    let own = own_files(targets);
    let mut folders = std::collections::BTreeSet::new();
    for f in &own {
        let _ = std::fs::remove_file(f);
        folders.extend(f.ancestors().skip(1).take_while(|a| *a != targets).map(Path::to_path_buf));
    }
    // The deepest first, so a folder is empty when its turn comes.
    let mut folders: Vec<PathBuf> = folders.into_iter().collect();
    folders.sort_by_key(|f| std::cmp::Reverse(f.components().count()));
    for f in folders {
        let _ = std::fs::remove_dir(&f);
    }
    let _ = std::fs::remove_dir(targets);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_takes_only_lumalinks_own_target_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("targets");
        // An added target, a bundled target's game files with an import left half done, and someone else's things.
        let added = root.join("nebula-2.1");
        std::fs::create_dir_all(added.join("luma").join("sdk")).unwrap();
        std::fs::write(added.join(MANIFEST), "{}").unwrap();
        std::fs::write(added.join("luma").join("sdk").join("luma.h"), "").unwrap();
        std::fs::write(added.join("game.pak"), "pak").unwrap();
        let bundled = root.join("nebula-2.0");
        std::fs::create_dir_all(&bundled).unwrap();
        std::fs::write(bundled.join("game.pak"), "pak").unwrap();
        std::fs::write(bundled.join(".game.pak.importing"), "half").unwrap();
        let other = root.join("notes");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("mine.txt"), "keep").unwrap();
        std::fs::write(bundled.join("keep.txt"), "keep").unwrap();

        let own = own_files(&root);
        assert_eq!(own.len(), 5, "{own:?}");
        remove_own(&root);
        assert!(!added.exists(), "the added target goes whole");
        assert!(!bundled.join("game.pak").exists() && !bundled.join(".game.pak.importing").exists());
        assert!(bundled.join("keep.txt").is_file() && other.join("mine.txt").is_file(), "others' files stay");
    }

    fn manifest(id: &str, min: &str) -> Manifest {
        Manifest {
            id: id.into(),
            name: format!("Nebula {}", id.trim_start_matches("nebula-")),
            nebula: format!(">={min} <9.0.0"),
            min_nebula: min.into(),
            store_version: 7,
            store_minor: 0,
            luma_api: 1,
            lumacore_api: Some("1.5".into()),
            bundled_nebula: Some(min.into()),
            lumakit_version: Some("1.0.0".into()),
            names_dir: "luma".into(),
            capabilities_file: None,
        }
    }

    fn put(root: &Path, m: &Manifest) -> PathBuf {
        let folder = root.join(&m.id);
        std::fs::create_dir_all(folder.join("luma").join("Game")).unwrap();
        std::fs::create_dir_all(folder.join("luma").join("sdk")).unwrap();
        std::fs::write(folder.join("luma").join("Game").join("a.rows"), "x\n").unwrap();
        std::fs::write(folder.join("luma").join("sdk").join("luma.h"), "/* */\n").unwrap();
        std::fs::write(folder.join(MANIFEST), m.to_json()).unwrap();
        folder
    }

    /// The own target is this LumaLink's release and store version, and its LUMA_API is luma.h's.
    #[test]
    fn the_own_target_is_this_lumalinks_release() {
        let own = Target::own();
        assert_eq!(own.id(), "nebula-2.0");
        assert_eq!(own.name(), "Nebula 2.0");
        assert_eq!(own.manifest.store_version, nebula_import::cook::store::VERSION);
        assert!(own.manifest.holds("2.0.0") && own.manifest.holds("2.4.1") && !own.manifest.holds("2.0.0-beta.1") && !own.manifest.holds("3.0.0"));
        assert!(own.manifest.older_than("3.0.0") && !own.manifest.older_than("2.0.0-beta.1"));
        let luma_h = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nebula/native/include/luma.h")).unwrap();
        let api = luma_h.lines().find_map(|l| l.strip_prefix("#define LUMA_API ")).unwrap().trim().trim_end_matches('u');
        assert_eq!(api.parse::<u32>().unwrap(), LUMA_API);
        own.manifest.check(Path::new("own")).unwrap();
    }

    #[test]
    fn a_manifest_is_checked_field_by_field() {
        let good = manifest("nebula-2.0", "2.0.0");
        good.check(Path::new("t")).unwrap();
        for (field, bad) in [
            ("id", Manifest { id: "../x".into(), ..good.clone() }),
            ("id", Manifest { id: "2.0".into(), ..good.clone() }),
            ("name", Manifest { name: " ".into(), ..good.clone() }),
            ("nebula", Manifest { nebula: "soon".into(), ..good.clone() }),
            ("min_nebula", Manifest { min_nebula: "1.0.0".into(), ..good.clone() }),
            ("store_version", Manifest { store_version: 0, ..good.clone() }),
            ("lumacore_api", Manifest { luma_api: 0, ..good.clone() }),
            ("bundled_nebula", Manifest { bundled_nebula: Some("1.9.0".into()), ..good.clone() }),
            ("lumakit_version", Manifest { lumakit_version: Some("one".into()), ..good.clone() }),
        ] {
            let why = bad.check(Path::new("t")).unwrap_err().to_string();
            assert!(why.contains(field), "{field}: {why}");
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(MANIFEST);
        std::fs::write(&file, r#"{"id":"nebula-2.0","name":"Nebula 2.0","nebula":">=2.0.0 <3.0.0","min_nebula":"2.0.0","store_version":1,"luma_api":1,"extra":1}"#).unwrap();
        assert!(Manifest::read(&file).is_err(), "an unknown field is refused");
        // The first form still reads, as LumaLink 1.0's SDKs have it.
        std::fs::write(&file, r#"{"id":"nebula-2.0","name":"Nebula 2.0","nebula":">=2.0.0 <3.0.0","min_nebula":"2.0.0","store_version":1,"luma_api":1}"#).unwrap();
        let first = Manifest::read(&file).unwrap();
        assert_eq!((first.store_minor, first.names_dir.as_str(), first.lumacore_api.as_deref()), (0, "luma", None));
        // Schema 2 as a Nebula install writes it (luma-validate target_json), and as this LumaLink writes it.
        let install = "{\n  \"schema\": 2,\n  \"id\": \"nebula-2.0\",\n  \"display_name\": \"Nebula 2.0\",\n  \"nebula_range\": \">=2.0.0 <3.0.0\",\n  \"min_nebula\": \"2.0.0\",\n  \"bundled_nebula\": \"2.0.0\",\n  \"store_schema\": { \"major\": 61, \"minor\": 2 },\n  \"lumacore_api\": \"1.5\",\n  \"lumakit_version\": \"1.0.0\",\n  \"sdk_dir\": \"sdk\",\n  \"names_dir\": \".\",\n  \"capabilities_file\": \"capabilities.json\"\n}\n";
        std::fs::write(&file, install).unwrap();
        let two = Manifest::read(&file).unwrap();
        assert_eq!((two.store_version, two.store_minor, two.luma_api, two.names_dir.as_str()), (61, 2, 1, "."));
        assert_eq!(two.to_json(), install, "written as Nebula writes it");
        for (from, to, field) in [
            ("\"names_dir\": \".\"", "\"names_dir\": \"../up\"", "names_dir"),
            ("\"sdk_dir\": \"sdk\"", "\"sdk_dir\": \"headers\"", "sdk_dir"),
            ("\"lumacore_api\": \"1.5\"", "\"lumacore_api\": \"one\"", "lumacore_api"),
            ("\"schema\": 2", "\"schema\": 3", "schema"),
        ] {
            std::fs::write(&file, install.replace(from, to)).unwrap();
            let why = Manifest::read(&file).unwrap_err().to_string();
            assert!(why.contains(field), "{field}: {why}");
        }
    }

    /// Game files of a newer form are written by the installed Nebula's importer: its progress is passed on, its
    /// game.pak put in place; a failed one changes nothing and says the importer's words.
    #[test]
    fn an_installed_importer_writes_game_files_of_its_form() {
        let dir = tempfile::tempdir().unwrap();
        let (disc, pak) = (dir.path().join("disc.iso"), dir.path().join("t").join("game.pak"));
        std::fs::write(&disc, b"not a disc").unwrap();
        #[cfg(windows)]
        let (good, bad, script) = (
            "@echo off\r\necho PROGRESS 0 10\r\nmkdir \"%~4\"\r\necho cooked> \"%~4\\game.pak\"\r\necho PROGRESS 10 10\r\n",
            "@echo off\r\necho the disc is not one 1>&2\r\nexit /b 1\r\n",
            dir.path().join("nebula-import.cmd"),
        );
        #[cfg(not(windows))]
        let (good, bad, script) = (
            "#!/bin/sh\necho PROGRESS 0 10\nmkdir \"$4\"\necho cooked > \"$4/game.pak\"\necho PROGRESS 10 10\n",
            "#!/bin/sh\necho the disc is not one >&2\nexit 1\n",
            dir.path().join("nebula-import"),
        );
        let write = |text: &str| {
            std::fs::write(&script, text).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        };
        write(good);
        let mut seen = Vec::new();
        let done = import_with(&script, &disc, &pak, &mut |d, w| {
            seen.push((d, w));
            true
        })
        .unwrap();
        assert_eq!(seen, [(0, 10), (10, 10)]);
        assert_eq!(std::fs::read_to_string(&pak).unwrap().trim(), "cooked");
        assert_eq!(done.bytes, std::fs::metadata(&pak).unwrap().len());
        assert_eq!(std::fs::read_dir(pak.parent().unwrap()).unwrap().count(), 1, "no work folder left");
        write(bad);
        std::fs::remove_file(&pak).unwrap();
        let why = format!("{:#}", import_with(&script, &disc, &pak, &mut |_, _| true).unwrap_err());
        assert!(why.contains("the disc is not one"), "{why}");
        assert!(!pak.exists());
        assert_eq!(std::fs::read_dir(pak.parent().unwrap()).unwrap().count(), 0);
    }

    /// An installed Nebula's own target (names_dir ".") is added in the SDK's layout, and reads back as one; an
    /// install with no target.json (older than the form) is refused by name.
    #[test]
    fn an_installed_nebulas_target_is_synced() {
        let dir = tempfile::tempdir().unwrap();
        let luma = dir.path().join("versions").join("2.1.0").join("luma");
        std::fs::create_dir_all(luma.join("Game")).unwrap();
        std::fs::create_dir_all(luma.join("sdk")).unwrap();
        std::fs::create_dir_all(luma.join("mods")).unwrap();
        for left in ["a.cpp", "a.cpp.d", "a.cpp.types", "a.cpp.functions"] {
            std::fs::write(luma.join("Game").join(left), "x").unwrap();
        }
        std::fs::write(luma.join("mods").join("lumakit.luma"), "x").unwrap();
        std::fs::write(luma.join("Game").join("a.rows"), "x
").unwrap();
        std::fs::write(luma.join("sdk").join("luma.h"), "/* */
").unwrap();
        std::fs::write(luma.join("capabilities.json"), "{}
").unwrap();
        let root = dir.path().join("targets");
        let why = sync_from(&luma, &root).unwrap_err().to_string();
        assert!(why.contains(&luma.display().to_string()), "{why}");
        let own = Manifest {
            id: "nebula-2.1".into(),
            name: "Nebula 2.1".into(),
            nebula: ">=2.0.0 <3.0.0".into(),
            min_nebula: "2.0.0".into(),
            store_minor: 3,
            bundled_nebula: Some("2.1.0".into()),
            lumacore_api: Some("1.6".into()),
            names_dir: ".".into(),
            capabilities_file: Some("capabilities.json".into()),
            ..manifest("nebula-2.1", "2.0.0")
        };
        std::fs::write(luma.join(MANIFEST), own.to_json()).unwrap();
        let synced = sync_from(&luma, &root).unwrap();
        let folder = root.join("nebula-2.1");
        assert_eq!(synced.folder.as_deref(), Some(folder.as_path()));
        assert_eq!((synced.manifest.names_dir.as_str(), synced.manifest.capabilities_file.as_deref()), ("luma", Some("luma/capabilities.json")));
        assert_eq!(synced.self_description(), Some(folder.join("luma")));
        assert!(folder.join("luma").join("sdk").join("luma.h").is_file() && folder.join("luma").join("capabilities.json").is_file());
        assert!(folder.join("luma").join("Game").join("a.rows").is_file() && folder.join("luma").join("mods").join("lumakit.luma").is_file());
        for left in ["a.cpp", "a.cpp.d", "a.cpp.types", "a.cpp.functions"] {
            assert!(!folder.join("luma").join("Game").join(left).exists(), "the game's build input {left} is no part of a target");
        }
        assert!(!folder.join("luma").join(MANIFEST).exists(), "one target.json, the SDK's");
        let again = Manifest::read(&folder.join(MANIFEST)).unwrap();
        assert_eq!(again, synced.manifest);
        assert_eq!((again.store_minor, again.bundled_nebula.as_deref()), (3, Some("2.1.0")));
        assert_eq!(all_in(Some(&root), None).iter().map(Target::id).collect::<Vec<_>>(), ["nebula-2.1"]);
        // Synced again (a newer patch installed), it replaces itself.
        sync_from(&luma, &root).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).count(), 1);
    }

    /// Added ones come before bundled ones of their id; newest first; a name, a short id or an id finds one; a saved
    /// choice that is gone is passed over; none at all is the own target.
    #[test]
    fn targets_are_found_and_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let (added, bundled) = (dir.path().join("added"), dir.path().join("bundled"));
        put(&bundled, &manifest("nebula-2.0", "2.0.0"));
        put(&bundled, &manifest("nebula-2.1", "2.1.0"));
        let mine = put(&added, &Manifest { name: "Nebula 2.0 (mine)".into(), ..manifest("nebula-2.0", "2.0.0") });
        // A folder whose name is not its id is not a target.
        let other = put(&added, &manifest("nebula-3.0", "3.0.0"));
        std::fs::rename(&other, added.join("elsewhere")).unwrap();
        let all = all_in(Some(&added), Some(&bundled));
        assert_eq!(all.iter().map(Target::id).collect::<Vec<_>>(), ["nebula-2.1", "nebula-2.0"]);
        assert_eq!(all[1].folder.as_deref(), Some(mine.as_path()));
        assert_eq!(all[1].origin, Origin::Added);
        assert_eq!(chosen_of(all.clone(), None, None).unwrap().id(), "nebula-2.1");
        assert_eq!(chosen_of(all.clone(), Some("2.0"), None).unwrap().id(), "nebula-2.0");
        assert_eq!(chosen_of(all.clone(), Some("nebula 2.0 (MINE)"), None).unwrap().id(), "nebula-2.0");
        assert_eq!(chosen_of(all.clone(), None, Some("nebula-2.0")).unwrap().id(), "nebula-2.0");
        assert_eq!(chosen_of(all.clone(), None, Some("nebula-9.9")).unwrap().id(), "nebula-2.1");
        let why = chosen_of(all, Some("4.0"), None).unwrap_err().to_string();
        assert!(why.contains("4.0") && why.contains("nebula-2.1, nebula-2.0"), "{why}");
        let none = all_in(Some(&dir.path().join("nothing")), None);
        assert_eq!(none, vec![Target::own()]);
        assert_eq!(none[0].self_description(), None);
    }

    /// An SDK without a dev toolkit keeps the one Dev Mode had: the bundled target's first, then the replaced one's; an
    /// SDK with its own brings it.
    #[test]
    fn an_added_target_keeps_the_dev_toolkit() {
        let dir = tempfile::tempdir().unwrap();
        let (root, bundled, source) = (dir.path().join("targets"), dir.path().join("bundled"), dir.path().join("source"));
        let shipped = put(&bundled, &manifest("nebula-2.0", "2.0.0"));
        std::fs::create_dir_all(shipped.join(crate::dev::TOOLKIT)).unwrap();
        std::fs::write(shipped.join(crate::dev::TOOLKIT).join("kit-1.luma"), b"bundled").unwrap();
        let sdk = put(&source, &manifest("nebula-2.0", "2.0.0"));
        let kit = |t: &Target| crate::dev::toolkit(t.folder.as_deref().unwrap()).map(|f| std::fs::read(f).unwrap());
        let added = add_keeping(&sdk, &root, Some(&bundled)).unwrap();
        assert_eq!(kit(&added).as_deref(), Some(&b"bundled"[..]), "the bundled target's");
        std::fs::write(crate::dev::toolkit(&root.join("nebula-2.0")).unwrap(), b"replaced").unwrap();
        let added = add_keeping(&sdk, &root, None).unwrap();
        assert_eq!(kit(&added).as_deref(), Some(&b"replaced"[..]), "the replaced target's");
        std::fs::create_dir_all(sdk.join(crate::dev::TOOLKIT)).unwrap();
        std::fs::write(sdk.join(crate::dev::TOOLKIT).join("kit-2.luma"), b"own").unwrap();
        let added = add_keeping(&sdk, &root, Some(&bundled)).unwrap();
        assert_eq!(kit(&added).as_deref(), Some(&b"own"[..]), "the SDK's own");
        let other = put(&source, &manifest("nebula-2.1", "2.1.0"));
        assert_eq!(kit(&add_keeping(&other, &root, Some(&bundled)).unwrap()), None, "no toolkit of another id");
    }

    /// `target add`: a folder or a zip (at its top or in one folder), checked whole before anything changes; links,
    /// paths outside it and game files are refused; the target's game files stay when its SDK is replaced.
    #[test]
    fn a_target_is_added_only_whole_and_safe() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("targets");
        let source = dir.path().join("source");
        let sdk = put(&source, &manifest("nebula-2.1", "2.1.0"));
        let added = add_into(&sdk, &root).unwrap();
        assert_eq!(added.id(), "nebula-2.1");
        assert!(root.join("nebula-2.1").join("luma").join("sdk").join("luma.h").is_file());
        std::fs::write(root.join("nebula-2.1").join("game.pak"), b"kept").unwrap();
        // A zip of the folder, again: the game files stay.
        let zip_path = dir.path().join("sdk.zip");
        {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            for entry in walkdir::WalkDir::new(&sdk).into_iter().flatten().filter(|e| e.file_type().is_file()) {
                let name = format!("Nebula-2.1.0-ModSDK/{}", entry.path().strip_prefix(&sdk).unwrap().to_string_lossy().replace('\\', "/"));
                zip.start_file(name, options).unwrap();
                std::io::Write::write_all(&mut zip, &std::fs::read(entry.path()).unwrap()).unwrap();
            }
            zip.finish().unwrap();
        }
        add_into(&zip_path, &root).unwrap();
        assert_eq!(std::fs::read(root.join("nebula-2.1").join("game.pak")).unwrap(), b"kept");
        // A path outside the folder.
        let evil = dir.path().join("evil.zip");
        {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&evil).unwrap());
            zip.start_file("../outside.txt", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, b"x").unwrap();
            zip.finish().unwrap();
        }
        let why = add_into(&evil, &root).unwrap_err().to_string();
        assert!(why.contains("../outside.txt"), "{why}");
        assert!(!dir.path().join("outside.txt").exists());
        // The game's program in it.
        std::fs::write(sdk.join("Nebula.exe"), b"MZ").unwrap();
        let why = add_into(&sdk, &root).unwrap_err().to_string();
        assert!(why.contains("Nebula.exe"), "{why}");
        std::fs::remove_file(sdk.join("Nebula.exe")).unwrap();
        // No rows, no luma.h.
        std::fs::remove_file(sdk.join("luma").join("Game").join("a.rows")).unwrap();
        assert!(add_into(&sdk, &root).is_err());
        // Nothing of the refused ones was left in the targets folder.
        let left: Vec<String> = std::fs::read_dir(&root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, ["nebula-2.1"]);
    }

    #[test]
    fn game_files_are_told_apart() {
        for name in ["Nebula.exe", "nebula", "NebulaVk.exe", "smg_game.dll", "smg_game.pdb", "libsmg_game.so", "libsmg_game.so.2", "libsmg_game.dylib", "smg_game_plain.dll", "game.pak", "x.cso", "a.spv", "default.metallib", "nebula-import.exe", "Nebula-Android.apk"] {
            assert!(is_game_file(name), "{name}");
        }
        // The self-description's own files share the game module's name.
        for name in ["luma.h", "luma_types.json", "a.rows", "lumakit.luma", "smg_game.luma-self.json", "smg_game.luma-placement.json", "target.json", "nebula.md"] {
            assert!(!is_game_file(name), "{name}");
        }
    }

    /// A game.pak's store version is read from its header; anything else has none.
    #[test]
    fn a_store_version_is_read_from_the_header() {
        let dir = tempfile::tempdir().unwrap();
        let pak = dir.path().join("game.pak");
        let mut bytes = nebula_import::cook::store::MAGIC.to_vec();
        bytes.extend_from_slice(&40u32.to_le_bytes());
        std::fs::write(&pak, &bytes).unwrap();
        assert_eq!(store_version(&pak), Some(40));
        std::fs::write(&pak, b"NOT A STORE AT ALL").unwrap();
        assert_eq!(store_version(&pak), None);
        assert_eq!(store_version(&dir.path().join("none.pak")), None);
    }

    /// An import for a target of another store version is refused before the disc is read, and a disc that is not
    /// one is refused with nothing written.
    #[test]
    fn an_import_is_refused_before_it_writes() {
        let dir = tempfile::tempdir().unwrap();
        let pak = dir.path().join("t").join("game.pak");
        let other = Target { manifest: Manifest { store_version: nebula_import::cook::store::VERSION + 1, ..Target::own().manifest }, folder: None, origin: Origin::Added };
        let why = import_disc_to(&other, dir.path(), &pak, &mut |_, _| true).unwrap_err().to_string();
        assert!(why.contains("Nebula 2.0"), "{why}");
        let not_a_disc = dir.path().join("x.iso");
        std::fs::write(&not_a_disc, b"not a disc").unwrap();
        assert!(import_disc_to(&Target::own(), &not_a_disc, &pak, &mut |_, _| true).is_err());
        assert!(!pak.exists() && !pak.with_file_name(".game.pak.importing").exists());
    }
}
