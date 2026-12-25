// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! `.lumas` modpacks (CONTRACT-M1-M2 6): finished mods packed as one file that Nebula installs as one row of the
//! player's list, checked by the game's own pack check (`luma_validate::pack`) before it is written and again as
//! written; and a player's mod profile (contract 7) exported as one.
//!
//! A modpack folder holds `pack.json`, the members' `.luma` files under `mods/` and the pack's pictures and text
//! under `media/`. Each bundled member's `sha256` is written from its file, and its `id` and `version` from its own
//! luma.json when pack.json leaves them out, so a member rebuilt since is never packed with a stale checksum.

use crate::jobs::{Checked, Inputs};
use crate::luma_file::{self, FolderFile};
use crate::say;
use anyhow::{bail, Context, Result};
pub use luma_validate::pack::PackReport;
use luma_validate::pack::{validate_pack, PackInput};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The pack's description, the first entry of a `.lumas`.
pub const PACK_JSON: &str = "pack.json";
/// The file ending of a modpack.
pub const ENDING: &str = "lumas";

/// pack.json's keys in the contract's order: written in it, so a pack reads as the docs show it.
const KEYS: [&str; 22] = [
    "format", "id", "version", "name", "summary", "description", "authors", "credits", "license", "categories", "tags",
    "links", "icon", "banner", "pictures", "nebula", "game", "saves", "mods", "options", "text", "library",
];
/// A member's keys in the contract's order.
const MEMBER_KEYS: [&str; 9] = ["id", "version", "file", "external", "sha256", "required", "enabled_by_default", "role", "note"];

/// Whether `path` names a modpack: a `.lumas` file, or a folder with pack.json and no luma.json.
pub fn is_modpack(path: &Path) -> bool {
    if path.is_dir() {
        return path.join(PACK_JSON).is_file() && !path.join("luma.json").exists();
    }
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ENDING))
}

/// The SHA-256 of a file, lowercase hex.
pub fn sha256_of(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path).with_context(|| say!("LumaLink.CannotRead", path = path.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).with_context(|| say!("LumaLink.CannotRead", path = path.display()))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// A member's `file` as a path in the folder, when it is one (relative, `/` between parts, no `..`). One that is not
/// is left for the pack check to name (L901).
fn member_path(folder: &Path, file: &str) -> Option<PathBuf> {
    let plain = !file.is_empty() && !file.starts_with('/') && !file.contains('\\') && !file.contains(':') && file.split('/').all(|p| !p.is_empty() && p != "." && p != "..");
    plain.then(|| folder.join(file))
}

/// A member `.luma`'s own id and version, from its luma.json.
fn member_about(luma: &Path) -> Option<(String, String)> {
    let bytes = luma_file::read_entry(luma, "luma.json").ok()?;
    let about: Value = serde_json::from_slice(&bytes).ok()?;
    Some((about.get("id")?.as_str()?.to_string(), about.get("version")?.as_str()?.to_string()))
}

/// The folder's pack.json with each bundled member's `sha256` from its file, and its `id` and `version` from the
/// member's own luma.json where pack.json leaves them out.
pub fn filled(folder: &Path) -> Result<Value> {
    let path = folder.join(PACK_JSON);
    let bytes = std::fs::read(&path).with_context(|| say!("LumaLink.CannotRead", path = path.display()))?;
    let mut pack: Value = serde_json::from_slice(&bytes).map_err(|e| anyhow::anyhow!(say!("LumaLink.Modpack.BadJson", path = path.display(), why = e.to_string())))?;
    if let Some(mods) = pack.get_mut("mods").and_then(Value::as_array_mut) {
        for member in mods.iter_mut().filter_map(Value::as_object_mut) {
            let Some(file) = member.get("file").and_then(Value::as_str).and_then(|f| member_path(folder, f)).filter(|p| p.is_file()) else {
                continue;
            };
            member.insert("sha256".into(), Value::String(sha256_of(&file)?));
            if !member.contains_key("id") || !member.contains_key("version") {
                if let Some((id, version)) = member_about(&file) {
                    member.entry("id").or_insert(Value::String(id));
                    member.entry("version").or_insert(Value::String(version));
                }
            }
        }
    }
    Ok(pack)
}

/// pack.json as written: two spaces, keys in the contract's order (then any other, for the check to name), LF and a
/// final newline.
pub fn text(pack: &Value) -> String {
    fn write(out: &mut String, value: &Value, indent: usize, order: Option<&[&str]>, in_mods: bool) {
        let pad = "  ".repeat(indent + 1);
        let end = "  ".repeat(indent);
        match value {
            Value::Object(map) if !map.is_empty() => {
                let mut keys: Vec<&String> = map.keys().collect();
                let rank = |k: &str| order.and_then(|o| o.iter().position(|x| *x == k)).unwrap_or(usize::MAX);
                keys.sort_by(|a, b| (rank(a), *a).cmp(&(rank(b), *b)));
                out.push_str("{\n");
                for (i, key) in keys.iter().enumerate() {
                    out.push_str(&pad);
                    out.push_str(&Value::String((*key).clone()).to_string());
                    out.push_str(": ");
                    let inner = if order == Some(&KEYS[..]) && key.as_str() == "mods" { (None, true) } else { (None, false) };
                    write(out, &map[*key], indent + 1, inner.0, inner.1);
                    out.push_str(if i + 1 < keys.len() { ",\n" } else { "\n" });
                }
                out.push_str(&end);
                out.push('}');
            }
            Value::Array(items) if !items.is_empty() => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    out.push_str(&pad);
                    write(out, item, indent + 1, in_mods.then_some(&MEMBER_KEYS[..]), false);
                    out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
                }
                out.push_str(&end);
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(&mut out, pack, 0, Some(&KEYS[..]), false);
    out.push('\n');
    out
}

/// The files a folder packs to, pack.json (filled, from `staged`) first, then by the name's bytes.
fn pack_files(folder: &Path, staged: &Path) -> Result<Vec<FolderFile>> {
    let mut files = luma_file::folder_files(folder)?;
    for f in files.iter_mut().filter(|f| f.name == PACK_JSON) {
        f.path = staged.to_path_buf();
    }
    files.sort_by(|a, b| (a.name != PACK_JSON, a.name.as_bytes()).cmp(&(b.name != PACK_JSON, b.name.as_bytes())));
    Ok(files)
}

/// The game's own check of a `.lumas` file or a modpack folder, against what `inputs` give.
pub fn check(path: &Path, inputs: &Inputs) -> Result<PackReport> {
    let checked = Checked::read(inputs)?;
    let game = checked.game();
    let source = if path.is_dir() {
        luma_validate::Source::Folder(path)
    } else if path.is_file() {
        luma_validate::Source::File(path)
    } else {
        bail!(say!("LumaLink.NotFolderOrFile", path = path.display()));
    };
    let installed = match &inputs.mods {
        Some(folder) => crate::jobs::mod_folder(folder, path)?,
        None => crate::jobs::found_mods(path, &members_needs(path)?, inputs),
    };
    Ok(validate_pack(&PackInput { source, game: Some(&game), installed: &installed, platforms: checked.platforms() }))
}

/// The ids the members of the modpack at `path` (a folder or a `.lumas`) name in their `needs`, each once. The pack
/// check finds a need among the members first; the rest are looked for as a mod's build looks for them.
fn members_needs(path: &Path) -> Result<Vec<String>> {
    Ok(members_and_needs(path)?.1)
}

/// The ids of the modpack's members, as their own luma.json says them, and the ids they need, each once.
fn members_and_needs(path: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let read = |name: &str| -> Result<Vec<u8>> { if path.is_dir() { Ok(std::fs::read(path.join(name))?) } else { luma_file::read_entry(path, name) } };
    let Ok(pack) = read(PACK_JSON) else { return Ok(Default::default()) };
    let Ok(pack) = serde_json::from_slice::<Value>(&pack) else { return Ok(Default::default()) };
    let files: Vec<String> = pack.get("mods").and_then(Value::as_array).into_iter().flatten().filter_map(|m| m.get("file")?.as_str().map(str::to_string)).collect();
    let staged = tempfile::tempdir()?;
    let mut ids = BTreeSet::new();
    let mut members = BTreeSet::new();
    for (k, file) in files.iter().enumerate() {
        let member = if path.is_dir() {
            match member_path(path, file) {
                Some(p) => p,
                None => continue,
            }
        } else {
            let Ok(bytes) = luma_file::read_entry(path, file) else { continue };
            let p = staged.path().join(format!("{k}.luma"));
            std::fs::write(&p, bytes)?;
            p
        };
        if let Ok(manifest) = luma_file::read_entry(&member, "luma.json") {
            ids.extend(crate::jobs::needs_of(&manifest));
            if let Some(id) = serde_json::from_slice::<Value>(&manifest).ok().and_then(|m| m.get("id")?.as_str().map(str::to_string)) {
                members.insert(id);
            }
        }
    }
    Ok((members.into_iter().collect(), ids.into_iter().collect()))
}

/// The needs of a modpack's members (a folder or a `.lumas`) that no member answers, such as LumaKit: what the game's
/// mods must have for the pack to import.
pub(crate) fn outside_needs(path: &Path) -> Vec<String> {
    let Ok((members, needs)) = members_and_needs(path) else { return Vec::new() };
    needs.into_iter().filter(|n| !members.contains(n)).collect()
}

/// The report's lines, as `check` prints a mod's.
pub fn report_lines(report: &PackReport) -> Vec<String> {
    let mut lines: Vec<String> = report.findings.iter().map(crate::jobs::finding_line).collect();
    let notes = report.findings.len() - report.errors();
    lines.push(say!("LumaLink.Summary", errors = report.errors(), notes = notes, unchecked = 0));
    lines
}

/// The report for tools, as `check --json` gives a mod's: codes, levels and places as data, the messages in the chosen
/// language, and the members in the pack's order.
pub fn report_json(report: &PackReport) -> Value {
    let language = crate::text::language();
    let findings: Vec<Value> = report
        .findings
        .iter()
        .map(|f| {
            serde_json::json!({
                "code": format!("L{}", f.code),
                "level": if f.level == luma_validate::Level::Error { "error" } else { "note" },
                "mod": f.mod_id, "file": f.file, "line": f.line, "column": f.column, "pointer": f.pointer,
                "message": luma_validate::message(f, language),
            })
        })
        .collect();
    let members: Vec<Value> = report.members.iter().map(|m| serde_json::json!({ "id": m.id, "version": m.version, "file": m.file, "url": m.url, "required": m.required, "enabled_by_default": m.enabled_by_default })).collect();
    serde_json::json!({ "passed": report.passed(), "findings": findings, "members": members })
}

/// What `pack_modpack` wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packed {
    pub file: PathBuf,
    pub members: usize,
    pub bytes: u64,
}

/// A modpack folder written as a `.lumas` once the pack check passes it as written. `output` defaults to
/// `<id>-<version>.lumas` beside the folder. The report, and the file when it was written.
pub fn pack_modpack(folder: &Path, output: Option<PathBuf>, inputs: &Inputs) -> Result<(PackReport, Option<Packed>)> {
    if !folder.join(PACK_JSON).is_file() {
        bail!(say!("LumaLink.Modpack.NoPackJson", folder = folder.display()));
    }
    let pack = filled(folder)?;
    let field = |key: &str| pack.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let output = output.unwrap_or_else(|| {
        let name = match (field("id"), field("version")) {
            (Some(id), Some(version)) => format!("{id}-{version}.{ENDING}"),
            _ => format!("{}.{ENDING}", folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "modpack".into())),
        };
        folder.parent().unwrap_or(Path::new(".")).join(name)
    });
    if output.exists() {
        bail!(say!("LumaLink.AlreadyThere", path = output.display()));
    }
    let staged = tempfile::tempdir()?;
    let staged_json = staged.path().join(PACK_JSON);
    std::fs::write(&staged_json, text(&pack))?;
    let files = pack_files(folder, &staged_json)?;
    let part = crate::files::Part::at(output.with_extension(format!("{ENDING}.part")));
    let summary = luma_file::write(&files, part.path())?;
    let report = check(part.path(), inputs)?;
    if !report.passed() {
        return Ok((report, None));
    }
    part.finish(&output).with_context(|| say!("LumaLink.CannotWrite", path = output.display()))?;
    Ok((report.clone(), Some(Packed { file: output, members: report.members.len(), bytes: summary.bytes })))
}

/// Whether the `.lumas` at `lumas` is byte for byte what `folder` packs to.
pub fn verify(lumas: &Path, folder: &Path) -> Result<bool> {
    let staged = tempfile::tempdir()?;
    let staged_json = staged.path().join(PACK_JSON);
    std::fs::write(&staged_json, text(&filled(folder)?))?;
    luma_file::packs_to(&pack_files(folder, &staged_json)?, lumas)
}

// ---- profiles ------------------------------------------------------------------------------------------------

/// The player's mod profiles, as Nebula keeps them (its mods.cpp `mod_profile_text`): `<mods>/.profiles/<n>.ini`, n
/// from 0 to 32, each the mods that are on, in their order, with their choices as mods.ini keeps them (never the
/// answers about code or permissions). Profile 0 is the player's own list, kept when a profile first took its place.
/// The list now is mods.ini, beside the mods folder.
pub const PROFILES: &str = ".profiles";
/// The player's list now, in Nebula's data folder.
pub const SETTINGS: &str = "mods.ini";
const MOST_PROFILES: u32 = 32;
/// The top-level names an installed mod's folder gives its `.luma` (the validator's container rule): anything else
/// there (desktop.ini and the like) is left out, as Nebula's own export leaves it.
const LUMA_TOP: [&str; 9] = ["luma.json", "layers", "code", "media", "saves", "kit", "source", "tests", "certs"];

/// One profile, as `profile list` shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRow {
    /// Its number (0: the player's own list); none for Vanilla.
    pub number: Option<u32>,
    pub name: String,
    /// It is the list now.
    pub active: bool,
    /// The mods it turns on.
    pub on: usize,
}

/// A mod of a list: its key in mods.ini (an installed folder's name, or `<pack-id>+<member-id>`) and its choices.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    key: String,
    choices: Vec<(String, String)>,
}

/// A key as mods.ini writes it, read back (`%XX` for `%`, `=`, `[`, `]` and line ends).
fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A mods.ini's or a profile's sections in order: each key and its lines (comments and blank lines left out).
fn sections(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.len() >= 2 && line.starts_with('[') && line.ends_with(']') {
            out.push((unescape(&line[1..line.len() - 1]), vec![]));
        } else if let Some(last) = out.last_mut() {
            if !line.is_empty() && !line.starts_with(';') && !line.starts_with('#') {
                last.1.push(line.to_string());
            }
        }
    }
    out
}

/// A section's choices: its lines that are neither an answer (code, install, permission) nor its place (on, order).
fn choices_of(lines: &[String]) -> Vec<(String, String)> {
    let answer = |l: &str| l.starts_with("code_ok=") || l.starts_with("code_no=") || l.starts_with("install.ask=") || l.starts_with("permission.");
    let place = |l: &str| l.starts_with("enabled=") || l.starts_with("order=");
    lines
        .iter()
        .filter(|l| !answer(l) && !place(l))
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect()
}

/// The mods a list turns on, in its order: a profile's as written; mods.ini's those `enabled=1`, by their `order`.
fn list_of(text: &str, settings: bool) -> Vec<Entry> {
    let mut on: Vec<(u64, usize, Entry)> = Vec::new();
    for (at, (key, lines)) in sections(text).into_iter().enumerate() {
        let value = |name: &str| lines.iter().find_map(|l| l.strip_prefix(name).map(str::to_string));
        if settings && value("enabled=").as_deref() != Some("1") {
            continue;
        }
        let order = value("order=").and_then(|o| o.parse().ok()).unwrap_or(u64::MAX);
        on.push((order, at, Entry { key, choices: choices_of(&lines) }));
    }
    if settings {
        on.sort_by_key(|(order, at, _)| (*order, *at));
    }
    on.into_iter().map(|(_, _, e)| e).collect()
}

/// The profiles' numbers, as Nebula reads them: `<n>.ini`, n written without leading zeros, at most 32.
fn profile_numbers(folder: &Path) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir(folder) else { return vec![] };
    let mut out: Vec<u32> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".ini")).map(str::to_string))
        .filter(|n| !n.is_empty() && n.len() <= 2 && n.bytes().all(|b| b.is_ascii_digit()) && (n.len() == 1 || !n.starts_with('0')))
        .filter_map(|n| n.parse().ok())
        .filter(|n| *n <= MOST_PROFILES)
        .collect();
    out.sort_unstable();
    out
}

/// A profile's name, as the Mods page shows it.
fn profile_name(number: u32) -> String {
    if number == 0 {
        say!("LumaLink.Profile.OwnList")
    } else {
        say!("LumaLink.Profile.Numbered", n = number)
    }
}

/// The profiles there are, and the list now (mods.ini).
struct Lists {
    folder: PathBuf,
    profiles: Vec<(u32, Vec<Entry>)>,
    now: Vec<Entry>,
}

fn read_lists(data: &Path) -> Result<Lists> {
    let folder = data.join("mods").join(PROFILES);
    let profiles = profile_numbers(&folder)
        .into_iter()
        .map(|n| {
            let file = folder.join(format!("{n}.ini"));
            let text = std::fs::read_to_string(&file).with_context(|| say!("LumaLink.CannotRead", path = file.display()))?;
            Ok((n, list_of(&text, false)))
        })
        .collect::<Result<Vec<_>>>()?;
    let now = std::fs::read_to_string(data.join(SETTINGS)).map(|t| list_of(&t, true)).unwrap_or_default();
    Ok(Lists { folder, profiles, now })
}

impl Lists {
    /// The profile the list now is, as the Mods page finds it: a numbered one before the player's own list.
    fn matching(&self) -> Option<u32> {
        let numbered = self.profiles.iter().filter(|(n, _)| *n != 0);
        let own = self.profiles.iter().filter(|(n, _)| *n == 0);
        numbered.chain(own).find(|(_, list)| *list == self.now).map(|(n, _)| *n)
    }
}

/// The player's profiles, the one that is the list now marked; Vanilla (every mod off) last.
pub fn profiles(data: &Path) -> Result<Vec<ProfileRow>> {
    let lists = read_lists(data)?;
    if lists.profiles.is_empty() {
        bail!(say!("LumaLink.Profile.None", path = lists.folder.display()));
    }
    let matching = if lists.now.is_empty() { None } else { lists.matching() };
    let mut rows: Vec<ProfileRow> = lists
        .profiles
        .iter()
        .map(|(n, list)| ProfileRow { number: Some(*n), name: profile_name(*n), active: matching == Some(*n), on: list.len() })
        .collect();
    rows.push(ProfileRow { number: None, name: say!("LumaLink.Profile.Vanilla"), active: lists.now.is_empty(), on: 0 });
    Ok(rows)
}

/// The pack's own fields, as `new` asks for a mod's.
#[derive(Clone, Debug)]
pub struct About {
    pub id: String,
    pub name: Option<String>,
    pub version: String,
    pub summary: String,
    pub authors: Vec<String>,
}

/// A profile's choices for a member as pack.json's `options` give them: each option the member still has, by its
/// kind (a toggle's on and off, a choice's value, a number, a text); a key option is bound in the game's controls,
/// not here.
fn option_values(luma: &Path, choices: &[(String, String)]) -> Map<String, Value> {
    let about = luma_file::read_entry(luma, "luma.json").ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let options = about.as_ref().and_then(|a| a.get("options")).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Map::new();
    for option in &options {
        let (Some(key), Some(kind)) = (option.get("key").and_then(Value::as_str), option.get("kind").and_then(Value::as_str)) else { continue };
        let find = |prefix: &str| choices.iter().find(|(k, _)| k.strip_prefix(prefix).is_some_and(|rest| unescape(rest) == key)).map(|(_, v)| v.clone());
        let value = match kind {
            "toggle" => find("choice.").and_then(|v| match v.as_str() {
                "on" => Some(Value::Bool(true)),
                "off" => Some(Value::Bool(false)),
                _ => None,
            }),
            "choice" => find("choice.").filter(|v| v != "off" || option.get("values").and_then(Value::as_array).is_some_and(|vs| vs.iter().any(|x| x == "off"))).map(Value::from),
            "number" => find("choice.").and_then(|v| v.parse::<i64>().map(Value::from).ok().or_else(|| v.parse::<f64>().ok().and_then(serde_json::Number::from_f64).map(Value::Number))),
            "text" => find("text.").map(|v| Value::from(unescape(&v))),
            _ => None,
        };
        if let Some(value) = value {
            out.insert(key.to_string(), value);
        }
    }
    out
}

/// What an export made: the pack check's report, the pack when it passed, and the mods it left out (installed
/// folders that are not `.luma` mods: Riivolution mods, loose files, texture packs).
pub struct Exported {
    pub report: PackReport,
    pub packed: Option<Packed>,
    pub left_out: Vec<String>,
}

/// The profile `name` (its number, or its name as `profile list` shows it; none: the list now) of the player's in
/// `data` (Nebula's data folder), written as a `.lumas` at `output`, as Nebula's own Export as modpack writes one: each
/// `.luma` mod it turns on, in its order, on by default and not required, with its choices as the pack's options;
/// `saves` shared (contract 7). An installed mod is packed from its folder; a pack's member is its pack's `.luma`.
pub fn export_profile(data: &Path, name: Option<&str>, about: &About, output: &Path, inputs: &Inputs) -> Result<Exported> {
    let lists = read_lists(data)?;
    let (shown, list) = match name {
        None => (lists.matching().map_or_else(|| profile_name(0), profile_name), lists.now.clone()),
        Some(wanted) => {
            let vanilla = say!("LumaLink.Profile.Vanilla");
            if wanted.eq_ignore_ascii_case(&vanilla) || wanted.eq_ignore_ascii_case("Vanilla") {
                bail!(say!("LumaLink.Profile.Empty", name = vanilla));
            }
            let found = lists.profiles.iter().find(|(n, _)| wanted == n.to_string() || wanted.eq_ignore_ascii_case(&profile_name(*n)));
            let (n, list) = found.with_context(|| say!("LumaLink.Profile.NotFound", name = wanted))?;
            (profile_name(*n), list.clone())
        }
    };
    let mods = data.join("mods");
    let staged = tempfile::tempdir()?;
    let folder = staged.path().join("pack");
    std::fs::create_dir_all(folder.join("mods"))?;
    let made = staged.path().join("made");
    std::fs::create_dir_all(&made)?;
    let mut list_out = Vec::new();
    let mut options = Map::new();
    let mut left_out = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in &list {
        // The member's .luma, its id and its version.
        let luma = if let Some((pack, member)) = entry.key.split_once('+') {
            let place = mods.join("packs").join(pack);
            let manifest = std::fs::read(place.join(PACK_JSON)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
            let file = manifest
                .as_ref()
                .and_then(|m| m.get("mods"))
                .and_then(Value::as_array)
                .and_then(|list| list.iter().find(|m| m.get("id").and_then(Value::as_str) == Some(member)))
                .and_then(|m| m.get("file").and_then(Value::as_str))
                .and_then(|f| member_path(&place, f))
                .filter(|p| p.is_file());
            file.with_context(|| say!("LumaLink.Profile.MissingMod", id = entry.key, folder = place.display()))?
        } else {
            let installed = mods.join(&entry.key);
            if !installed.is_dir() {
                bail!(say!("LumaLink.Profile.MissingMod", id = entry.key, folder = mods.display()));
            }
            if !installed.join("luma.json").is_file() {
                left_out.push(entry.key.clone());
                continue;
            }
            let files: Vec<luma_file::FolderFile> = luma_file::folder_files(&installed)?
                .into_iter()
                .filter(|f| LUMA_TOP.contains(&f.name.split('/').next().unwrap_or("")))
                .collect();
            let luma = made.join(format!("{}.luma", seen.len()));
            luma_file::write(&files, &luma)?;
            luma
        };
        let Some((id, version)) = member_about(&luma) else {
            bail!(say!("LumaLink.Profile.MissingMod", id = entry.key, folder = mods.display()));
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let file = format!("mods/{id}-{version}.luma");
        std::fs::copy(&luma, folder.join(&file)).with_context(|| say!("LumaLink.CannotRead", path = luma.display()))?;
        let values = option_values(&luma, &entry.choices);
        if !values.is_empty() {
            options.insert(id.clone(), Value::Object(values));
        }
        let mut m = Map::new();
        m.insert("id".into(), id.into());
        m.insert("version".into(), version.into());
        m.insert("file".into(), file.into());
        m.insert("required".into(), false.into());
        m.insert("enabled_by_default".into(), true.into());
        list_out.push(Value::Object(m));
    }
    if list_out.is_empty() {
        bail!(say!("LumaLink.Profile.Empty", name = shown));
    }
    let mut pack = Map::new();
    pack.insert("format".into(), format!("{}.{}", luma_validate::pack::FORMAT.0, luma_validate::pack::FORMAT.1).into());
    pack.insert("id".into(), about.id.clone().into());
    pack.insert("version".into(), about.version.clone().into());
    pack.insert("name".into(), about.name.clone().unwrap_or(shown).into());
    pack.insert("summary".into(), about.summary.clone().into());
    pack.insert("authors".into(), about.authors.clone().into());
    pack.insert("game".into(), serde_json::json!({ "id": "RMG" }));
    pack.insert("saves".into(), "shared".into());
    pack.insert("mods".into(), Value::Array(list_out));
    if !options.is_empty() {
        pack.insert("options".into(), Value::Object(options));
    }
    std::fs::write(folder.join(PACK_JSON), text(&Value::Object(pack)))?;
    let (report, packed) = pack_modpack(&folder, Some(output.to_path_buf()), inputs)?;
    Ok(Exported { report, packed, left_out })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A finished mod's .luma, packed by LumaLink as `pack` packs one.
    fn member(dir: &Path, id: &str, version: &str) -> PathBuf {
        member_with(dir, id, version, serde_json::json!([]))
    }

    fn member_with(dir: &Path, id: &str, version: &str, options: Value) -> PathBuf {
        let folder = dir.join(format!("src-{id}"));
        std::fs::create_dir_all(folder.join("layers").join("base")).unwrap();
        let mut manifest = serde_json::json!({
            "format": "1.0", "id": id, "version": version, "name": id, "summary": "A member.", "authors": ["Tester"],
            "game": { "id": "RMG", "regions": luma_validate::REGIONS }, "nebula": ">=2.0.0",
        });
        if options.as_array().is_some_and(|o| !o.is_empty()) {
            manifest["options"] = options;
        }
        std::fs::write(folder.join("luma.json"), serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        let out = dir.join(format!("{id}-{version}.luma"));
        let files = luma_file::folder_files(&folder).unwrap();
        luma_file::write(&files, &out).unwrap();
        out
    }

    fn pack_folder(dir: &Path) -> PathBuf {
        let folder = dir.join("my-pack");
        std::fs::create_dir_all(folder.join("mods")).unwrap();
        std::fs::copy(member(dir, "first.mod", "1.0.0"), folder.join("mods").join("first.luma")).unwrap();
        std::fs::copy(member(dir, "second.mod", "2.1.0"), folder.join("mods").join("second.luma")).unwrap();
        // The second member names only its file: its id, version and checksum come from it.
        let pack = r#"{
  "mods": [
    { "id": "first.mod", "version": "1.0.0", "file": "mods/first.luma", "sha256": "0000000000000000000000000000000000000000000000000000000000000000" },
    { "file": "mods/second.luma", "required": false, "enabled_by_default": false, "role": "Optional" }
  ],
  "format": "1.0", "id": "my.pack", "version": "1.0.0", "name": "My Pack", "summary": "Two mods.",
  "authors": ["Tester"], "game": { "id": "RMG" }
}
"#;
        std::fs::write(folder.join(PACK_JSON), pack).unwrap();
        folder
    }

    /// A folder packs: pack.json first and filled, members stored, the check passing as written; verify holds it to
    /// the folder.
    #[test]
    fn a_modpack_folder_packs_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let folder = pack_folder(dir.path());
        assert!(is_modpack(&folder) && !is_modpack(dir.path()));
        let (report, packed) = pack_modpack(&folder, None, &Inputs::none()).unwrap();
        let packed = packed.unwrap_or_else(|| panic!("{:?}", report_lines(&report)));
        assert_eq!(packed.file, dir.path().join("my.pack-1.0.0.lumas"));
        assert_eq!(packed.members, 2);
        let entries = luma_file::list(&packed.file).unwrap();
        assert_eq!(entries.first().map(|e| e.name.as_str()), Some(PACK_JSON));
        let written: Value = serde_json::from_slice(&luma_file::read_entry(&packed.file, PACK_JSON).unwrap()).unwrap();
        let second = &written["mods"][1];
        assert_eq!((second["id"].as_str(), second["version"].as_str()), (Some("second.mod"), Some("2.1.0")));
        assert_eq!(written["mods"][0]["sha256"].as_str().unwrap(), sha256_of(&folder.join("mods").join("first.luma")).unwrap());
        let text = String::from_utf8(luma_file::read_entry(&packed.file, PACK_JSON).unwrap()).unwrap();
        assert!(text.starts_with("{\n  \"format\": \"1.0\",\n  \"id\": \"my.pack\","), "{text}");
        assert!(check(&packed.file, &Inputs::none()).unwrap().passed());
        assert!(verify(&packed.file, &folder).unwrap());
        std::fs::write(folder.join("media.txt"), "x").unwrap();
        assert!(!verify(&packed.file, &folder).unwrap(), "a file more is another pack");
    }

    /// A pack the check refuses is not written: a stray file under mods/ (L901), an id twice (L912).
    #[test]
    fn the_members_needs_are_read_from_a_folder_and_from_its_lumas() {
        let dir = tempfile::tempdir().unwrap();
        let folder = pack_folder(dir.path());
        let needing = dir.path().join("src-second.mod/luma.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&needing).unwrap()).unwrap();
        manifest["needs"] = serde_json::json!([{ "id": "lumakit", "version": ">=1.0.0" }, { "id": "first.mod", "version": ">=1.0.0" }]);
        std::fs::write(&needing, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        let files = luma_file::folder_files(&dir.path().join("src-second.mod")).unwrap();
        std::fs::remove_file(folder.join("mods/second.luma")).unwrap();
        luma_file::write(&files, &folder.join("mods/second.luma")).unwrap();
        assert_eq!(members_needs(&folder).unwrap(), ["first.mod", "lumakit"]);
        let staged = dir.path().join("pack.json");
        std::fs::write(&staged, text(&filled(&folder).unwrap())).unwrap();
        let lumas = dir.path().join("my.lumas");
        luma_file::write(&pack_files(&folder, &staged).unwrap(), &lumas).unwrap();
        assert_eq!(members_needs(&lumas).unwrap(), ["first.mod", "lumakit"], "the same read from the written pack");
        // What the game's mods must have for the pack: first.mod is a member, so only LumaKit.
        assert_eq!(outside_needs(&folder), ["lumakit"]);
        assert_eq!(outside_needs(&lumas), ["lumakit"]);
        assert!(members_needs(dir.path()).unwrap().is_empty(), "no pack.json, no needs");
    }

    #[test]
    fn a_refused_modpack_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let folder = pack_folder(dir.path());
        std::fs::write(folder.join("mods").join("stray.luma"), b"x").unwrap();
        let (report, packed) = pack_modpack(&folder, None, &Inputs::none()).unwrap();
        assert!(packed.is_none());
        assert!(report.findings.iter().any(|f| f.code == 901), "{:?}", report_lines(&report));
        assert!(!dir.path().join("my.pack-1.0.0.lumas").exists() && !dir.path().join("my.pack-1.0.0.lumas.part").exists());
        std::fs::remove_file(folder.join("mods").join("stray.luma")).unwrap();
        let twice = std::fs::read_to_string(folder.join(PACK_JSON)).unwrap().replace("{ \"file\": \"mods/second.luma\"", "{ \"id\": \"first.mod\", \"file\": \"mods/second.luma\"");
        std::fs::write(folder.join(PACK_JSON), twice).unwrap();
        let (report, packed) = pack_modpack(&folder, None, &Inputs::none()).unwrap();
        assert!(packed.is_none() && report.findings.iter().any(|f| f.code == 912 || f.code == 903), "{:?}", report_lines(&report));
    }

    /// The profiles are Nebula's .profiles/<n>.ini files: listed with the list now (mods.ini) marked, and exported with
    /// the mods and pack members they turn on, in their order, with their choices as the pack's options; a folder that
    /// is not a .luma mod is left out and named.
    #[test]
    fn a_profile_exports_as_a_modpack() {
        crate::text::set_language("UsEnglish");
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let mods = data.join("mods");
        let bundle = mods.join("packs").join("bundle");
        std::fs::create_dir_all(bundle.join("mods")).unwrap();
        // An installed .luma mod is a folder (with a file of the system's beside its own, left out of its .luma).
        let look = serde_json::json!([
            { "key": "look", "kind": "choice", "default": "shiny", "values": ["shiny", "matte"], "name": "Look", "value_names": { "shiny": "Shiny", "matte": "Matte" } },
            { "key": "fast", "kind": "toggle", "default": false, "name": "Fast" },
            { "key": "speed", "kind": "number", "default": 2, "min": 1, "max": 5, "step": 1, "name": "Speed" }
        ]);
        let alone = member_with(dir.path(), "alone.mod", "1.2.0", look);
        let installed = mods.join("alone.mod");
        let names: Vec<String> = luma_file::list(&alone).unwrap().into_iter().map(|l| l.name).collect();
        luma_file::extract(&alone, &names, &installed).unwrap();
        std::fs::write(installed.join("desktop.ini"), "x").unwrap();
        std::fs::create_dir_all(mods.join("riivo")).unwrap();
        std::fs::copy(member(dir.path(), "in.pack", "3.0.0"), bundle.join("mods").join("in.luma")).unwrap();
        std::fs::write(bundle.join(PACK_JSON), r#"{"mods": [{"id": "in.pack", "version": "3.0.0", "file": "mods/in.luma"}]}"#).unwrap();
        let profiles_folder = mods.join(PROFILES);
        std::fs::create_dir_all(&profiles_folder).unwrap();
        let one = "; Nebula mod profile\n[bundle+in.pack]\nenabled=1\norder=1\n[riivo]\nenabled=1\norder=2\n[alone.mod]\nenabled=1\norder=3\noption.look=2\nchoice.look=matte\nchoice.fast=on\nchoice.speed=4\n";
        std::fs::write(profiles_folder.join("1.ini"), one).unwrap();
        std::fs::write(profiles_folder.join("0.ini"), "[alone.mod]\nenabled=1\norder=1\n").unwrap();
        std::fs::write(profiles_folder.join("01.ini"), "[x]\nenabled=1\n").unwrap();
        // The list now is profile 1's, in another section order, with answers and a mod that is off.
        let now = "[alone.mod]\nenabled=1\norder=3\ncode_ok=token\noption.look=2\nchoice.look=matte\nchoice.fast=on\nchoice.speed=4\n[off.mod]\nenabled=0\norder=4\n[riivo]\nenabled=1\norder=2\n[bundle+in.pack]\nenabled=1\norder=1\npermission.net=yes\n";
        std::fs::write(data.join(SETTINGS), now).unwrap();
        let rows = profiles(&data).unwrap();
        let shown: Vec<(Option<u32>, &str, bool, usize)> = rows.iter().map(|r| (r.number, r.name.as_str(), r.active, r.on)).collect();
        assert_eq!(shown, [(Some(0), "Your list", false, 1), (Some(1), "Profile 1", true, 3), (None, "Vanilla", false, 0)]);
        let about = About { id: "my.profile".into(), name: None, version: "1.0.0".into(), summary: "My mods.".into(), authors: vec!["Tester".into()] };
        let out = dir.path().join("out.lumas");
        let why = export_profile(&data, Some("Vanilla"), &about, &out, &Inputs::none()).err().unwrap().to_string();
        assert!(why.contains("Vanilla"), "{why}");
        assert!(export_profile(&data, Some("7"), &about, &out, &Inputs::none()).is_err());
        let exported = export_profile(&data, None, &about, &out, &Inputs::none()).unwrap();
        assert!(exported.packed.is_some(), "{:?}", report_lines(&exported.report));
        assert_eq!(exported.left_out, ["riivo"]);
        let ids: Vec<&str> = exported.report.members.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["in.pack", "alone.mod"]);
        let written: Value = serde_json::from_slice(&luma_file::read_entry(&out, PACK_JSON).unwrap()).unwrap();
        assert_eq!(written["name"], "Profile 1");
        assert_eq!(written["saves"], "shared");
        assert_eq!(written["options"], serde_json::json!({ "alone.mod": { "look": "matte", "fast": true, "speed": 4 } }));
        // The installed folder's .luma holds the mod's own files only.
        let names: Vec<String> = luma_file::list(&out).unwrap().into_iter().map(|l| l.name).filter(|n| n.starts_with("mods/")).collect();
        assert_eq!(names, ["mods/alone.mod-1.2.0.luma", "mods/in.pack-3.0.0.luma"]);
        let opened = dir.path().join("opened");
        luma_file::extract(&out, &["mods/alone.mod-1.2.0.luma".to_string()], &opened).unwrap();
        let inside: Vec<String> = luma_file::list(&opened.join("mods/alone.mod-1.2.0.luma")).unwrap().into_iter().map(|l| l.name).collect();
        assert!(inside.contains(&"luma.json".to_string()) && !inside.iter().any(|n| n.contains("desktop")), "{inside:?}");
        // By number and by name, the player's own list.
        let exported = export_profile(&data, Some("Your list"), &about, &dir.path().join("own.lumas"), &Inputs::none()).unwrap();
        assert_eq!(exported.report.members.len(), 1);
        assert!(exported.left_out.is_empty());
    }
}
