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
use std::collections::{BTreeMap, BTreeSet};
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

/// The option keys a member `.luma` declares (its luma.json `options[].key`).
fn member_options(luma: &Path) -> BTreeSet<String> {
    let about = luma_file::read_entry(luma, "luma.json").ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    about
        .as_ref()
        .and_then(|a| a.get("options"))
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|o| o.get("key").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default()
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
    Ok(validate_pack(&PackInput { source, game: Some(&game), installed: &[], platforms: checked.platforms() }))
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

/// The player's mod profiles (contract 7): `mod-profiles.json` in Nebula's data folder.
pub const PROFILES: &str = "mod-profiles.json";

/// One profile, as `profile list` shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRow {
    pub name: String,
    pub active: bool,
    /// The mods and packs it turns on.
    pub on: usize,
}

fn read_profiles(data: &Path) -> Result<Value> {
    let path = data.join(PROFILES);
    if !path.is_file() {
        bail!(say!("LumaLink.Profile.None", path = path.display()));
    }
    let bytes = std::fs::read(&path).with_context(|| say!("LumaLink.CannotRead", path = path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| anyhow::anyhow!(say!("LumaLink.Modpack.BadJson", path = path.display(), why = e.to_string())))
}

fn profiles_of(all: &Value) -> &[Value] {
    all.get("profiles").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn on(entry: &Value) -> bool {
    entry.get("on").and_then(Value::as_bool).unwrap_or(true)
}

/// The player's profiles, the active one marked.
pub fn profiles(data: &Path) -> Result<Vec<ProfileRow>> {
    let all = read_profiles(data)?;
    let active = all.get("active").and_then(Value::as_str).unwrap_or("");
    Ok(profiles_of(&all)
        .iter()
        .filter_map(|p| {
            let name = p.get("name")?.as_str()?.to_string();
            let count = p.get("mods").and_then(Value::as_array).map_or(0, |m| m.iter().filter(|e| on(e)).count());
            Some(ProfileRow { active: name == active, name, on: count })
        })
        .collect())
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

/// Each installed `.luma` in the mods folder by its id: its file and version.
fn installed_by_id(mods: &Path) -> BTreeMap<String, (PathBuf, String)> {
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(mods) else { return out };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("luma"))).collect();
    files.sort();
    for file in files {
        if let Some((id, version)) = member_about(&file) {
            out.entry(id).or_insert((file, version));
        }
    }
    out
}

/// The profile `name` (the active one when none) of the player's in `data` (Nebula's data folder, its `mods`), written
/// as a `.lumas` at `output`: each mod it turns on, and each member of each pack it turns on that the profile leaves
/// on, in the profile's order, with the profile's option values; `saves` shared (contract 7).
pub fn export_profile(data: &Path, name: Option<&str>, about: &About, output: &Path, inputs: &Inputs) -> Result<(PackReport, Option<Packed>)> {
    let all = read_profiles(data)?;
    let wanted = name.map(str::to_string).or_else(|| all.get("active").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
    let profile = profiles_of(&all).iter().find(|p| p.get("name").and_then(Value::as_str) == Some(wanted.as_str())).with_context(|| say!("LumaLink.Profile.NotFound", name = wanted))?;
    let mods = data.join("mods");
    let installed = installed_by_id(&mods);
    // (id, version, file)
    let mut members: Vec<(String, String, PathBuf)> = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in profile.get("mods").and_then(Value::as_array).map_or(&[][..], Vec::as_slice).iter().filter(|e| on(e)) {
        if let Some(id) = entry.get("id").and_then(Value::as_str) {
            let (file, version) = installed.get(id).with_context(|| say!("LumaLink.Profile.MissingMod", id = id, folder = mods.display()))?;
            if seen.insert(id.to_string()) {
                members.push((id.to_string(), version.clone(), file.clone()));
            }
        } else if let Some(pack) = entry.get("pack").and_then(Value::as_str) {
            let folder = mods.join("packs").join(pack);
            let installed_pack = std::fs::read(folder.join(PACK_JSON)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).with_context(|| say!("LumaLink.Profile.MissingMod", id = pack, folder = mods.join("packs").display()))?;
            let off = entry.get("members").and_then(Value::as_object);
            for member in installed_pack.get("mods").and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
                let (Some(id), Some(file)) = (member.get("id").and_then(Value::as_str), member.get("file").and_then(Value::as_str)) else { continue };
                let default_on = member.get("enabled_by_default").and_then(Value::as_bool).unwrap_or(true);
                let player_on = off.and_then(|o| o.get(id)).and_then(Value::as_bool).unwrap_or(default_on);
                let Some(path) = member_path(&folder, file).filter(|p| p.is_file()) else { continue };
                if player_on && seen.insert(id.to_string()) {
                    let version = member.get("version").and_then(Value::as_str).unwrap_or_default().to_string();
                    members.push((id.to_string(), version, path));
                }
            }
        }
    }
    if members.is_empty() {
        bail!(say!("LumaLink.Profile.Empty", name = wanted));
    }
    let staged = tempfile::tempdir()?;
    let folder = staged.path().join("pack");
    std::fs::create_dir_all(folder.join("mods"))?;
    let mut list = Vec::new();
    for (id, version, file) in &members {
        let name = format!("mods/{id}-{version}.luma");
        std::fs::copy(file, folder.join(&name)).with_context(|| say!("LumaLink.CannotRead", path = file.display()))?;
        let mut m = Map::new();
        m.insert("id".into(), id.clone().into());
        m.insert("version".into(), version.clone().into());
        m.insert("file".into(), name.into());
        m.insert("required".into(), true.into());
        m.insert("enabled_by_default".into(), true.into());
        list.push(Value::Object(m));
    }
    let mut pack = Map::new();
    pack.insert("format".into(), format!("{}.{}", luma_validate::pack::FORMAT.0, luma_validate::pack::FORMAT.1).into());
    pack.insert("id".into(), about.id.clone().into());
    pack.insert("version".into(), about.version.clone().into());
    pack.insert("name".into(), about.name.clone().unwrap_or_else(|| wanted.clone()).into());
    pack.insert("summary".into(), about.summary.clone().into());
    pack.insert("authors".into(), about.authors.clone().into());
    pack.insert("game".into(), serde_json::json!({ "id": "RMG" }));
    pack.insert("saves".into(), "shared".into());
    pack.insert("mods".into(), Value::Array(list));
    // The profile's option values, for the mods the pack holds and the options each still has (a profile keeps a
    // value across a mod's updates; one whose option is gone is not the pack's).
    if let Some(options) = profile.get("options").and_then(Value::as_object) {
        let mut kept = Map::new();
        for (id, _, file) in &members {
            let Some(values) = options.get(id).and_then(Value::as_object) else { continue };
            let has = member_options(file);
            let values: Map<String, Value> = values.iter().filter(|(k, _)| has.contains(k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
            if !values.is_empty() {
                kept.insert(id.clone(), Value::Object(values));
            }
        }
        if !kept.is_empty() {
            pack.insert("options".into(), Value::Object(kept));
        }
    }
    std::fs::write(folder.join(PACK_JSON), text(&Value::Object(pack)))?;
    pack_modpack(&folder, Some(output.to_path_buf()), inputs)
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

    /// A profile exports its mods and its packs' members that are on, in its order, with its options for them.
    #[test]
    fn a_profile_exports_as_a_modpack() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let mods = data.join("mods");
        std::fs::create_dir_all(mods.join("packs").join("bundle").join("mods")).unwrap();
        let look = serde_json::json!([{ "key": "look", "kind": "choice", "default": "shiny", "values": ["shiny", "matte"], "name": "Look", "value_names": { "shiny": "Shiny", "matte": "Matte" } }]);
        std::fs::copy(member_with(dir.path(), "alone.mod", "1.2.0", look), mods.join("alone.luma")).unwrap();
        std::fs::copy(member(dir.path(), "off.mod", "1.0.0"), mods.join("off.luma")).unwrap();
        std::fs::copy(member(dir.path(), "in.pack", "3.0.0"), mods.join("packs").join("bundle").join("mods").join("in.luma")).unwrap();
        std::fs::copy(member(dir.path(), "out.pack", "1.0.0"), mods.join("packs").join("bundle").join("mods").join("out.luma")).unwrap();
        std::fs::write(
            mods.join("packs").join("bundle").join(PACK_JSON),
            r#"{"mods": [{"id": "in.pack", "version": "3.0.0", "file": "mods/in.luma"}, {"id": "out.pack", "version": "1.0.0", "file": "mods/out.luma"}]}"#,
        )
        .unwrap();
        std::fs::write(
            data.join(PROFILES),
            r#"{"format": 1, "active": "Default", "profiles": [
                {"name": "Default", "mods": [{"pack": "bundle", "on": true, "members": {"out.pack": false}}, {"id": "alone.mod", "on": true}, {"id": "off.mod", "on": false}],
                 "options": {"alone.mod": {"look": "matte", "glow": "high"}, "off.mod": {"x": 1}}},
                {"name": "Vanilla", "mods": []}]}"#,
        )
        .unwrap();
        let rows = profiles(&data).unwrap();
        assert_eq!(rows, [ProfileRow { name: "Default".into(), active: true, on: 2 }, ProfileRow { name: "Vanilla".into(), active: false, on: 0 }]);
        let about = About { id: "my.profile".into(), name: None, version: "1.0.0".into(), summary: "My mods.".into(), authors: vec!["Tester".into()] };
        let out = dir.path().join("out.lumas");
        let why = export_profile(&data, Some("Vanilla"), &about, &out, &Inputs::none()).unwrap_err().to_string();
        assert!(why.contains("Vanilla"), "{why}");
        let (report, packed) = export_profile(&data, None, &about, &out, &Inputs::none()).unwrap();
        assert!(packed.is_some(), "{:?}", report_lines(&report));
        let ids: Vec<&str> = report.members.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["in.pack", "alone.mod"]);
        let written: Value = serde_json::from_slice(&luma_file::read_entry(&out, PACK_JSON).unwrap()).unwrap();
        assert_eq!(written["name"], "Default");
        assert_eq!(written["saves"], "shared");
        // Only the options the member still has: "glow" is a value the profile kept from an older version.
        assert_eq!(written["options"], serde_json::json!({ "alone.mod": { "look": "matte" } }));
        assert_eq!(report.options.get("alone.mod").and_then(|o| o.get("look")).map(String::as_str), Some("matte"));
    }
}
