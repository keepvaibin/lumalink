// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! The game installed on this computer: every command that reads the game finds it here when the modder
//! names none. The order is the launcher's own (installer/src/Launcher/Launcher.cs `LaunchSession`,
//! Common/NebulaPaths.cs):
//!
//! 1. the content folder the player chose (`content` in `<data>/settings.json`) when it holds `game.pak`;
//! 2. on Windows, `content` under the install root the last install recorded (`HKCU\Software\Nebula`, `InstallRoot`);
//! 3. `content` under the default install root (`%LOCALAPPDATA%\Programs\Nebula`; elsewhere the data folder).
//!
//! The data folder is the game's (galaxy/platform_paths.h): `%LOCALAPPDATA%\Nebula` on Windows,
//! `~/Library/Application Support/Nebula` on Apple's systems, else `$XDG_DATA_HOME/Nebula`, else
//! `~/.local/share/Nebula`. `NEBULA_DATA` names another (a test's private folder), as the game's `--data` does;
//! `NEBULA_INSTALL_ROOT` names the install root in place of 2 and 3. `run` gives the game the data folder found, so
//! the game and LumaLink read the same mods.
//!
//! The version that runs is `current.json`'s under the install root: `versions/<version>/` holds the game's program and
//! its self-description folder `luma` (the function rows, `luma_types.json`, `luma_functions.json` and the placement
//! facts), which the rules on a mod's code read.

use crate::say;
use std::path::{Path, PathBuf};

/// Where the installed game is. Each part is there when found; [`Installed::find`] gives one only with its game.pak.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// The game: `game.pak`.
    pub pak: PathBuf,
    /// Nebula's data folder (settings, saves, mods).
    pub data: PathBuf,
    /// The install root (current.json, versions, content); none for a content folder chosen outside one.
    pub root: Option<PathBuf>,
    /// The version that runs: `versions/<version>` under the root.
    pub version: Option<PathBuf>,
}

/// The program that runs the game in a version folder.
#[cfg(windows)]
pub const PROGRAM: &str = "Nebula.exe";
#[cfg(not(windows))]
pub const PROGRAM: &str = "nebula";

/// The importer beside the program in a version folder (Setup puts it there; the game cooks mods' files with it).
#[cfg(windows)]
pub const IMPORTER: &str = "nebula-import.exe";
#[cfg(not(windows))]
pub const IMPORTER: &str = "nebula-import";

impl Installed {
    /// The installed game; none when no game.pak is found where the launcher looks. LUMALINK_NEBULA names a Nebula
    /// folder to use in its place ([`at`](Self::at)): a portable copy, such as a test drop.
    pub fn find() -> Option<Installed> {
        if let Some((folder, game)) = CHOSEN.get() {
            return Self::at(folder, game.as_deref());
        }
        if let Some(folder) = std::env::var_os("LUMALINK_NEBULA").map(PathBuf::from).filter(|p| p.is_absolute()) {
            return Self::at(&folder, None);
        }
        let data = data_folder()?;
        // NEBULA_INSTALL_ROOT names the install root in place of the registered and default ones (a test's private
        // install, beside its NEBULA_DATA).
        if let Some(root) = std::env::var_os("NEBULA_INSTALL_ROOT").map(PathBuf::from).filter(|p| p.is_absolute()) {
            return Self::find_in(&data, None, &root);
        }
        Self::find_in(&data, registered_root().as_deref(), &default_root(&data))
    }

    /// The Nebula in `folder`, read as its launcher and game read it: an install root (current.json), or a folder with
    /// the program in it (a version folder, or a portable copy's). A portable copy (portable.txt in the folder or two
    /// above it, as the game looks) keeps its data in `<copy>/data`; any other has the usual data folder. The game.pak
    /// is `game` when given, else the one its settings chose, else the install's content folder's; none when the copy
    /// has no game imported and none is given.
    pub fn at(folder: &Path, game: Option<&Path>) -> Option<Installed> {
        let folder = std::fs::canonicalize(folder).ok().map(|p| plain_path(&p)).unwrap_or_else(|| folder.to_path_buf());
        let (root, version) = if folder.join("current.json").is_file() {
            (Some(folder.clone()), current_version(&folder))
        } else if folder.join(PROGRAM).is_file() {
            let install = folder.parent().filter(|v| v.file_name().is_some_and(|n| n == "versions")).and_then(Path::parent).map(Path::to_path_buf);
            (install, Some(folder.clone()))
        } else {
            return None;
        };
        let program = version.clone().unwrap_or_else(|| folder.clone());
        let portable = [Some(program.as_path()), program.parent().and_then(Path::parent)].into_iter().flatten().find(|r| r.join("portable.txt").is_file()).map(Path::to_path_buf);
        let data = match &portable {
            Some(copy) => copy.join("data"),
            None => data_folder()?,
        };
        let content = |r: &Path| Some(r.join("content").join("game.pak")).filter(|p| p.is_file());
        let pak = game
            .map(Path::to_path_buf)
            .or_else(|| chosen_content(&data).map(|c| c.join("game.pak")))
            .or_else(|| root.as_deref().and_then(content))
            .or_else(|| portable.as_deref().and_then(content))
            .or_else(|| content(&data))?;
        Some(Installed { pak, data, root: root.or(portable), version })
    }

    /// The Nebula folder [`find`](Self::find) gives for the rest of this process (`run --bin`), with the game.pak to
    /// play when one is named. False when one was chosen before.
    pub fn choose(folder: &Path, game: Option<&Path>) -> bool {
        CHOSEN.set((folder.to_path_buf(), game.map(Path::to_path_buf))).is_ok()
    }

    /// [`find`](Self::find) with its places given (tests give private ones).
    pub fn find_in(data: &Path, registered: Option<&Path>, default: &Path) -> Option<Installed> {
        let chosen = chosen_content(data);
        let roots: Vec<&Path> = registered.into_iter().chain(std::iter::once(default)).collect();
        // The root whose version runs: the registered one, else the default, whichever has a current.json.
        let root = roots.iter().find(|r| r.join("current.json").is_file()).map(|r| r.to_path_buf());
        let pak = chosen
            .map(|c| c.join("game.pak"))
            .or_else(|| roots.iter().map(|r| r.join("content").join("game.pak")).find(|p| p.is_file()))?;
        let version = root.as_deref().and_then(current_version);
        Some(Installed { pak, data: data.to_path_buf(), root, version })
    }

    /// The self-description folder of the version that runs, when it is there.
    pub fn self_description(&self) -> Option<PathBuf> {
        let folder = self.version.as_ref()?.join("luma");
        folder.is_dir().then_some(folder)
    }

    /// The installed version's own target.json (`luma/target.json`, CONTRACT-M1-M2 2.1), when its package wrote one.
    pub fn target(&self) -> Option<crate::targets::Manifest> {
        crate::targets::Manifest::read(&self.self_description()?.join(crate::targets::MANIFEST)).ok()
    }

    /// The installed version serves Dev Mode (its luma/capabilities.json says `"dev_mode": true`, CONTRACT-M1-M2 2.2):
    /// it takes a session (`dev::Session`). An older one ends its start on the session's options, so it is never given them.
    pub fn dev_mode(&self) -> bool {
        let Some(luma) = self.self_description() else { return false };
        let file = self.target().and_then(|t| t.capabilities_file).unwrap_or_else(|| "capabilities.json".into());
        std::fs::read_to_string(luma.join(file))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .is_some_and(|v| v.get("dev_mode") == Some(&serde_json::Value::Bool(true)))
    }

    /// The kinds of change the installed version reloads while it runs (its luma/capabilities.json's `reload_kinds`,
    /// CONTRACT-M1-M2 8.3), code always: a Nebula without the key, or without Dev Mode, reloads code only.
    pub fn reload_kinds(&self) -> std::collections::BTreeSet<crate::dev::Kind> {
        let mut kinds: std::collections::BTreeSet<crate::dev::Kind> = [crate::dev::Kind::Code].into();
        if !self.dev_mode() {
            return kinds;
        }
        let Some(luma) = self.self_description() else { return kinds };
        let file = self.target().and_then(|t| t.capabilities_file).unwrap_or_else(|| "capabilities.json".into());
        let read = std::fs::read_to_string(luma.join(file)).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        if let Some(listed) = read.as_ref().and_then(|v| v.get("reload_kinds")).and_then(|v| v.as_array()) {
            kinds.extend(listed.iter().filter_map(|w| w.as_str()).filter_map(crate::dev::Kind::named));
        }
        kinds
    }

    /// The importer of the version that runs, when it is there.
    pub fn importer(&self) -> Option<PathBuf> {
        let exe = self.version.as_ref()?.join(IMPORTER);
        exe.is_file().then_some(exe)
    }

    /// The program of the version that runs, when it is there.
    pub fn program(&self) -> Option<PathBuf> {
        let exe = self.version.as_ref()?.join(PROGRAM);
        exe.is_file().then_some(exe)
    }

    /// The version that runs, by its name in current.json (`2.0.0`, `2.0.0-beta.1`).
    pub fn version_name(&self) -> Option<String> {
        let version = self.version.as_ref()?;
        // A program folder outside an install's versions (a portable copy, a test drop): the release its own
        // target.json says it is.
        if !version.parent().is_some_and(|p| p.file_name().is_some_and(|n| n == "versions")) {
            return self.target()?.bundled_nebula;
        }
        Some(version.file_name()?.to_string_lossy().into_owned())
    }

    /// The player's saves (NebulaPaths.Saves).
    pub fn saves(&self) -> PathBuf {
        self.data.join("saves")
    }
}

/// The installed game against the chosen target: one state for every front end (the command line, the window, the
/// editor server, dev mode). Converting, building, checking and packing work in each, from the target's SDK and game
/// files; playing, reloading live and the in-game tests need [`GameLink::Ready`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameLink {
    /// A Nebula the target is for is installed, with game files of the target's store version.
    Ready { installed: Installed, nebula_version: Option<String> },
    /// A Nebula is installed, of another version than the target is for, or with game files of another store version.
    VersionMismatch { installed_version: Option<String>, target_name: String, required_nebula: String, found_store: Option<u32>, wanted_store: u32 },
    /// No Nebula is installed on this computer.
    NotInstalled { target_name: String, required_nebula: String },
}

impl GameLink {
    /// The installed game found where the launcher keeps it, against `target`.
    pub fn find(target: &crate::targets::Target) -> GameLink {
        Self::of(target, Installed::find())
    }

    /// `found` against `target`: ready when its version is one the target is for (or names no version) and its
    /// game.pak is of the target's store version.
    pub fn of(target: &crate::targets::Target, found: Option<Installed>) -> GameLink {
        let m = &target.manifest;
        let Some(installed) = found else {
            return GameLink::NotInstalled { target_name: m.name.clone(), required_nebula: m.min_nebula.clone() };
        };
        let version = installed.version_name();
        let store = crate::targets::store_version(&installed.pak);
        // The contract's rule: the range holds the version, the store's form is the target's, and its additions are
        // the target's or more (the install's own target.json says them; an install without one has none).
        let minor = installed.target().map_or(0, |t| t.store_minor);
        if store == Some(m.store_version) && minor >= m.store_minor && version.as_deref().is_none_or(|v| m.holds(v)) {
            return GameLink::Ready { installed, nebula_version: version };
        }
        GameLink::VersionMismatch { installed_version: version, target_name: m.name.clone(), required_nebula: m.min_nebula.clone(), found_store: store, wanted_store: m.store_version }
    }

    /// The installed game, when it is ready.
    pub fn ready(&self) -> Option<&Installed> {
        match self {
            GameLink::Ready { installed, .. } => Some(installed),
            _ => None,
        }
    }

    /// The state in one short line (the window's Settings, `lumalink target list`).
    pub fn status(&self) -> String {
        match self {
            GameLink::Ready { nebula_version: Some(v), .. } => say!("LumaLink.Link.Status.Ready", version = v),
            GameLink::Ready { nebula_version: None, .. } => say!("LumaLink.Link.Status.ReadyBuild"),
            GameLink::VersionMismatch { installed_version: Some(found), .. } if self.newer_than_target() => say!("LumaLink.Link.Status.Newer", found = found),
            GameLink::VersionMismatch { installed_version: Some(found), required_nebula, .. } if !self.same_release() => {
                say!("LumaLink.Link.Status.Other", found = found, needed = required_nebula)
            }
            GameLink::VersionMismatch { .. } => say!("LumaLink.Link.Status.OtherFiles"),
            GameLink::NotInstalled { required_nebula, .. } => say!("LumaLink.Link.Status.None", needed = required_nebula),
        }
    }

    /// Why playing, reloading live and the in-game tests do not run, with what still does and what to do; none when
    /// ready.
    pub fn refusal(&self) -> Option<String> {
        Some(match self {
            GameLink::Ready { .. } => return None,
            GameLink::VersionMismatch { installed_version: Some(found), target_name, required_nebula, .. } if !self.same_release() => {
                if self.newer_than_target() {
                    say!("LumaLink.Link.Newer", found = found, target = target_name)
                } else {
                    say!("LumaLink.Link.Older", found = found, needed = required_nebula)
                }
            }
            GameLink::VersionMismatch { required_nebula, .. } => say!("LumaLink.Link.OtherFiles", needed = required_nebula),
            GameLink::NotInstalled { required_nebula, .. } => say!("LumaLink.Link.None", needed = required_nebula),
        })
    }

    /// A mismatch of store version alone: the installed version is one the target is for, or names no version.
    fn same_release(&self) -> bool {
        match self {
            GameLink::VersionMismatch { installed_version: Some(v), required_nebula, .. } => {
                let ok = luma_validate::semver::Version::parse(v);
                let first = luma_validate::semver::Version::parse(required_nebula);
                match (ok, first) {
                    (Some(v), Some(first)) => v >= first && !self.newer_than_target(),
                    _ => true,
                }
            }
            _ => true,
        }
    }

    /// The installed version is past the target's release (another major version).
    fn newer_than_target(&self) -> bool {
        match self {
            GameLink::VersionMismatch { installed_version: Some(v), required_nebula, .. } => {
                let (Some(v), Some(first)) = (luma_validate::semver::Version::parse(v), luma_validate::semver::Version::parse(required_nebula)) else { return false };
                v.major > first.major
            }
            _ => false,
        }
    }
}

/// Nebula's data folder on this system, as the game finds it; none when the system names no home.
pub fn data_folder() -> Option<PathBuf> {
    let named = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    if let Some(data) = named("NEBULA_DATA") {
        return Some(data);
    }
    if cfg!(windows) {
        return named("LOCALAPPDATA").map(|l| l.join("Nebula"));
    }
    if cfg!(target_vendor = "apple") {
        return named("HOME").map(|h| h.join("Library").join("Application Support").join("Nebula"));
    }
    named("XDG_DATA_HOME").map(|x| x.join("Nebula")).or_else(|| named("HOME").map(|h| h.join(".local").join("share").join("Nebula")))
}

/// The default install root: `%LOCALAPPDATA%\Programs\Nebula` on Windows (NebulaPaths.DefaultInstallRoot); elsewhere
/// the data folder, where a release unpacked by hand keeps its `content` and `versions`.
fn default_root(data: &Path) -> PathBuf {
    if cfg!(windows) {
        if let Some(parent) = data.parent() {
            return parent.join("Programs").join("Nebula");
        }
    }
    data.to_path_buf()
}

/// The content folder the player chose in the launcher, when it holds game.pak.
fn chosen_content(data: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(data.join("settings.json")).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let content = PathBuf::from(value.get("content")?.as_str()?);
    content.join("game.pak").is_file().then_some(content)
}

/// The Nebula folder chosen for this process ([`Installed::choose`]).
static CHOSEN: std::sync::OnceLock<(PathBuf, Option<PathBuf>)> = std::sync::OnceLock::new();

/// A canonical path without Windows' `\\?\` prefix, when it has one.
fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// `versions/<version>` of current.json's version, when that folder is there.
fn current_version(root: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(root.join("current.json")).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let version = value.get("version")?.as_str()?;
    // A version is a name, never a path.
    if version.is_empty() || version.contains(['/', '\\']) || version.contains("..") {
        return None;
    }
    let folder = root.join("versions").join(version);
    folder.is_dir().then_some(folder)
}

/// The install root the last install recorded (`HKCU\Software\Nebula`, `InstallRoot`; an expandable string comes with
/// its `%NAME%` parts filled in); none when there is none.
#[cfg(windows)]
fn registered_root() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    const ERROR_MORE_DATA: u32 = 234;
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(r"Software\Nebula"), wide("InstallRoot"));
    let mut buffer = vec![0u16; 512];
    loop {
        let mut bytes = (buffer.len() * 2) as u32;
        // SAFETY: the key and value names end in zero, and `bytes` is the buffer's size in bytes.
        let status = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut bytes)
        };
        match status {
            0 => {
                let text = &buffer[..(bytes as usize / 2).min(buffer.len())];
                let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
                return (!text.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_wide(text)));
            }
            ERROR_MORE_DATA if (bytes as usize) / 2 >= buffer.len() => buffer.resize(bytes as usize / 2 + 1, 0),
            _ => return None,
        }
    }
}

#[cfg(not(windows))]
fn registered_root() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pak(folder: &Path) {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("game.pak"), b"NPAK").unwrap();
    }

    #[test]
    fn the_chosen_content_comes_first_then_the_registered_root_then_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let (data, registered, default) = (dir.path().join("data"), dir.path().join("reg"), dir.path().join("default"));
        std::fs::create_dir_all(&data).unwrap();
        assert_eq!(Installed::find_in(&data, Some(&registered), &default), None);
        pak(&default.join("content"));
        assert_eq!(Installed::find_in(&data, Some(&registered), &default).unwrap().pak, default.join("content").join("game.pak"));
        pak(&registered.join("content"));
        assert_eq!(Installed::find_in(&data, Some(&registered), &default).unwrap().pak, registered.join("content").join("game.pak"));
        let chosen = dir.path().join("chosen");
        pak(&chosen);
        std::fs::write(data.join("settings.json"), serde_json::json!({ "content": chosen }).to_string()).unwrap();
        assert_eq!(Installed::find_in(&data, Some(&registered), &default).unwrap().pak, chosen.join("game.pak"));
        // A chosen folder without game.pak is passed over, as the launcher passes it over.
        std::fs::remove_file(chosen.join("game.pak")).unwrap();
        assert_eq!(Installed::find_in(&data, Some(&registered), &default).unwrap().pak, registered.join("content").join("game.pak"));
    }

    #[test]
    fn a_nebula_folder_is_read_as_its_launcher_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("drop");
        std::fs::create_dir_all(copy.join("luma")).unwrap();
        std::fs::write(copy.join(PROGRAM), b"").unwrap();
        // No game imported, none given.
        assert_eq!(Installed::at(&copy, None), None);
        let given = dir.path().join("game.pak");
        std::fs::write(&given, b"").unwrap();
        let found = Installed::at(&copy, Some(&given)).unwrap();
        assert_eq!(found.pak, given, "a game given");
        assert_eq!(found.version.as_deref().map(|v| v.join("luma")), found.self_description());
        assert!(found.self_description().is_some());
        assert_eq!(found.version_name(), None, "a copy without its target.json says no release");
        std::fs::write(copy.join("luma/target.json"), br#"{"schema":2,"id":"nebula-2.0","display_name":"Nebula 2.0","nebula_range":">=2.0.0 <3.0.0","min_nebula":"2.0.0","bundled_nebula":"2.0.1","store_schema":{"major":61,"minor":0},"lumacore_api":"1.5","sdk_dir":"sdk","names_dir":".","capabilities_file":"capabilities.json"}"#).unwrap();
        assert_eq!(Installed::at(&copy, Some(&given)).unwrap().version_name().as_deref(), Some("2.0.1"), "the release its target.json says");
        // A portable copy keeps its data beside portable.txt, and the content its settings chose.
        std::fs::write(copy.join("portable.txt"), b"").unwrap();
        let content = dir.path().join("content");
        std::fs::create_dir_all(&content).unwrap();
        std::fs::write(content.join("game.pak"), b"").unwrap();
        std::fs::create_dir_all(copy.join("data")).unwrap();
        std::fs::write(copy.join("data/settings.json"), serde_json::json!({ "content": content }).to_string()).unwrap();
        let found = Installed::at(&copy, None).unwrap();
        assert_eq!(found.data, std::fs::canonicalize(&copy).map(|p| plain_path(&p)).unwrap().join("data"));
        assert_eq!(found.pak, content.join("game.pak"));
        // An install root: current.json's version, its content folder, portable.txt at the root.
        let root = dir.path().join("install");
        let version = root.join("versions/2.0.0");
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(version.join(PROGRAM), b"").unwrap();
        std::fs::write(root.join("current.json"), br#"{"version":"2.0.0"}"#).unwrap();
        std::fs::write(root.join("portable.txt"), b"").unwrap();
        std::fs::create_dir_all(root.join("content")).unwrap();
        std::fs::write(root.join("content/game.pak"), b"").unwrap();
        for at in [&root, &version] {
            let found = Installed::at(at, None).unwrap();
            assert!(found.pak.ends_with(Path::new("install").join("content").join("game.pak")), "{:?}", found.pak);
            assert!(found.data.ends_with("data") && found.data.parent().unwrap().ends_with("install"));
            assert!(found.version.unwrap().ends_with("2.0.0"));
        }
        assert_eq!(Installed::at(dir.path(), Some(&given)), None, "no Nebula there");
    }

    #[test]
    fn the_version_that_runs_is_current_json_s() {
        let dir = tempfile::tempdir().unwrap();
        let (data, root) = (dir.path().join("data"), dir.path().join("root"));
        pak(&root.join("content"));
        std::fs::create_dir_all(root.join("versions").join("2.0.0").join("luma")).unwrap();
        std::fs::write(root.join("versions").join("2.0.0").join(PROGRAM), b"").unwrap();
        std::fs::write(root.join("current.json"), r#"{"version":"2.0.0","previous":null}"#).unwrap();
        let found = Installed::find_in(&data, None, &root).unwrap();
        assert_eq!(found.version, Some(root.join("versions").join("2.0.0")));
        assert_eq!(found.self_description(), Some(root.join("versions").join("2.0.0").join("luma")));
        assert_eq!(found.program(), Some(root.join("versions").join("2.0.0").join(PROGRAM)));
        assert_eq!(found.saves(), data.join("saves"));
        std::fs::write(root.join("current.json"), r#"{"version":"../x"}"#).unwrap();
        assert_eq!(Installed::find_in(&data, None, &root).unwrap().version, None);
    }

    /// CONTRACT-M1-M2 2.1's rule: ready when the target's range holds the version, the store's form is the target's,
    /// and the install's store additions (its own luma/target.json) are the target's or more.
    #[test]
    fn ready_needs_the_store_form_and_its_additions() {
        let dir = tempfile::tempdir().unwrap();
        let (data, root) = (dir.path().join("data"), dir.path().join("root"));
        let content = root.join("content");
        std::fs::create_dir_all(&content).unwrap();
        let mut header = nebula_import::cook::store::MAGIC.to_vec();
        header.extend_from_slice(&61u32.to_le_bytes());
        header.resize(64, 0);
        std::fs::write(content.join("game.pak"), &header).unwrap();
        let luma = root.join("versions").join("2.0.0").join("luma");
        std::fs::create_dir_all(&luma).unwrap();
        std::fs::write(root.join("current.json"), r#"{"version":"2.0.0","previous":null}"#).unwrap();
        let target = |minor: u32| crate::targets::Target {
            manifest: crate::targets::Manifest { store_version: 61, store_minor: minor, ..crate::targets::Target::own().manifest },
            folder: None,
            origin: crate::targets::Origin::Added,
        };
        let installed_minor = |minor: u32| {
            let m = crate::targets::Manifest { store_version: 61, store_minor: minor, lumacore_api: Some("1.5".into()), bundled_nebula: Some("2.0.0".into()), names_dir: ".".into(), capabilities_file: Some("capabilities.json".into()), ..crate::targets::Target::own().manifest };
            std::fs::write(luma.join(crate::targets::MANIFEST), m.to_json()).unwrap();
        };
        let link = |minor: u32| GameLink::of(&target(minor), Installed::find_in(&data, None, &root));
        // No target.json in the install: no additions, ready for a target that wants none.
        assert!(link(0).ready().is_some());
        assert!(link(1).ready().is_none());
        installed_minor(2);
        assert!(link(1).ready().is_some() && link(2).ready().is_some(), "the target's additions or more");
        assert!(link(3).ready().is_none(), "fewer additions than the target's");
        assert!(matches!(link(3), GameLink::VersionMismatch { .. }));
    }

    #[test]
    fn dev_mode_is_what_the_installs_capabilities_say() {
        let dir = tempfile::tempdir().unwrap();
        let (data, root) = (dir.path().join("data"), dir.path().join("root"));
        std::fs::create_dir_all(root.join("content")).unwrap();
        std::fs::write(root.join("content").join("game.pak"), nebula_import::cook::store::MAGIC).unwrap();
        let luma = root.join("versions").join("2.0.0").join("luma");
        std::fs::create_dir_all(&luma).unwrap();
        std::fs::write(root.join("current.json"), r#"{"version":"2.0.0","previous":null}"#).unwrap();
        let found = || Installed::find_in(&data, None, &root).unwrap();
        assert!(!found().dev_mode(), "no capabilities.json: an older Nebula");
        std::fs::write(luma.join("capabilities.json"), r#"{"schema": 1, "dev_mode": false}"#).unwrap();
        assert!(!found().dev_mode());
        std::fs::write(luma.join("capabilities.json"), r#"{"schema": 1, "dev_mode": "yes"}"#).unwrap();
        assert!(!found().dev_mode());
        std::fs::write(luma.join("capabilities.json"), r#"{"schema": 1, "dev_mode": true}"#).unwrap();
        assert!(found().dev_mode());
        // What it reloads: code always; the listed kinds with Dev Mode, none without; a word it does not know left out.
        use crate::dev::Kind;
        assert_eq!(found().reload_kinds(), [Kind::Code].into(), "no reload_kinds: code only");
        std::fs::write(luma.join("capabilities.json"), r#"{"schema": 1, "dev_mode": true, "reload_kinds": ["code"]}"#).unwrap();
        assert_eq!(found().reload_kinds(), [Kind::Code].into());
        std::fs::write(luma.join("capabilities.json"), r#"{"schema": 1, "dev_mode": true, "reload_kinds": ["textures", "manifest", "sounds"]}"#).unwrap();
        assert_eq!(found().reload_kinds(), [Kind::Code, Kind::Textures, Kind::Manifest].into());
        std::fs::write(luma.join("capabilities.json"), r#"{"schema": 1, "dev_mode": false, "reload_kinds": ["textures"]}"#).unwrap();
        assert_eq!(found().reload_kinds(), [Kind::Code].into());
    }

    /// The registry read returns what the Nebula Setup records, or none.
    #[cfg(windows)]
    #[test]
    fn the_registered_root_reads_without_starting_a_program() {
        let found = registered_root();
        assert!(found.as_ref().is_none_or(|p| !p.as_os_str().is_empty()), "{found:?}");
    }
}
