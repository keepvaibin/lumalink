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
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A target's description file.
pub const MANIFEST: &str = "target.json";

/// The mod API of the luma.h this LumaLink builds against (`#define LUMA_API` in Nebula's native/include/luma.h; a
/// test reads it there).
pub const LUMA_API: u32 = 1;

/// `target.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// `nebula-<major>.<minor>`: 3 to 64 of a-z, 0-9, '-' and '.', starting with a letter.
    pub id: String,
    /// As people read it: `Nebula 2.0`.
    pub name: String,
    /// The Nebula versions it is for, as a range (`>=2.0.0 <3.0.0`).
    pub nebula: String,
    /// The first Nebula version it is for.
    pub min_nebula: String,
    /// The game store version of its game files (the game's store_version.inc when the SDK was made).
    pub store_version: u32,
    /// The mod API of its luma.h.
    pub luma_api: u32,
}

/// Why a target.json is refused: the field, in the manifest's own words.
fn bad_field(path: &Path, field: &str) -> anyhow::Error {
    anyhow::anyhow!(say!("LumaLink.Target.Bad.Field", path = path.display(), field = field))
}

impl Manifest {
    /// Reads and checks a target.json.
    pub fn read(path: &Path) -> Result<Manifest> {
        let bytes = std::fs::read(path).with_context(|| say!("LumaLink.CannotRead", path = path.display()))?;
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| anyhow::anyhow!(say!("LumaLink.Target.Bad.Manifest", path = path.display(), why = e)))?;
        manifest.check(path)?;
        Ok(manifest)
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
            return Err(bad_field(path, "luma_api"));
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
    /// This LumaLink's own target: the Nebula release its validator and cooker come from (`jobs::NEBULA`) and the
    /// store version its cooker writes, with no SDK folder.
    pub fn own() -> Target {
        let release = Version::parse(crate::jobs::NEBULA).expect("jobs::NEBULA is a version");
        let manifest = Manifest {
            id: format!("nebula-{}.{}", release.major, release.minor),
            name: format!("Nebula {}.{}", release.major, release.minor),
            nebula: format!(">={}.{}.0 <{}.0.0", release.major, release.minor, release.major + 1),
            min_nebula: crate::jobs::NEBULA.to_string(),
            store_version: nebula_import::cook::store::VERSION,
            luma_api: LUMA_API,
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
        let folder = self.folder.as_ref()?.join("luma");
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
    std::fs::create_dir_all(root).with_context(|| root.display().to_string())?;
    let work = tempfile::Builder::new().prefix(".adding-").tempdir_in(root).with_context(|| root.display().to_string())?;
    let unpacked = work.path().join("sdk");
    if from.is_dir() {
        copy_folder(from, &unpacked)?;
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
    let luma = top.join("luma");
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

fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(from).follow_links(false) {
        let entry = entry.with_context(|| say!("LumaLink.CannotRead", path = from.display()))?;
        let relative = entry.path().strip_prefix(from).unwrap_or(entry.path());
        if entry.path_is_symlink() {
            bail!(say!("LumaLink.Target.Bad.Link", path = from.display(), entry = relative.display()));
        }
        let out = to.join(relative);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&out).with_context(|| out.display().to_string())?;
        } else {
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
    use nebula_import::cook::store::VERSION;
    if target.manifest.store_version != VERSION {
        bail!(say!("LumaLink.Import.OtherTarget", name = target.name(), own = Target::own().name()));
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
        Manifest { id: id.into(), name: format!("Nebula {}", id.trim_start_matches("nebula-")), nebula: format!(">={min} <9.0.0"), min_nebula: min.into(), store_version: 7, luma_api: 1 }
    }

    fn put(root: &Path, m: &Manifest) -> PathBuf {
        let folder = root.join(&m.id);
        std::fs::create_dir_all(folder.join("luma").join("Game")).unwrap();
        std::fs::create_dir_all(folder.join("luma").join("sdk")).unwrap();
        std::fs::write(folder.join("luma").join("Game").join("a.rows"), "x\n").unwrap();
        std::fs::write(folder.join("luma").join("sdk").join("luma.h"), "/* */\n").unwrap();
        std::fs::write(folder.join(MANIFEST), serde_json::to_vec_pretty(m).unwrap()).unwrap();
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
            ("luma_api", Manifest { luma_api: 0, ..good.clone() }),
        ] {
            let why = bad.check(Path::new("t")).unwrap_err().to_string();
            assert!(why.contains(field), "{field}: {why}");
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(MANIFEST);
        std::fs::write(&file, r#"{"id":"nebula-2.0","name":"Nebula 2.0","nebula":">=2.0.0 <3.0.0","min_nebula":"2.0.0","store_version":1,"luma_api":1,"extra":1}"#).unwrap();
        assert!(Manifest::read(&file).is_err(), "an unknown field is refused");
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
