// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Installing, updating and removing LumaLink, for the signed-in user only: no administrator, nothing outside the
//! user's own folders (and on Windows the user's own registry).
//!
//! - **Files.** The Setup carries LumaLink's files in one archive (build.rs): the command line ([`CLI`]), the window
//!   ([`GUI`]), `toolchain/` (clang and lld of LLVM [`lumalink_core::build::LLVM`], with clang's headers), `lumakit/`
//!   and the licences. Each file is written beside its place and then moved over the old one; on Windows a file in use
//!   (a LumaLink window, `lumalink lsp` in an editor, a build's clang) is moved aside first and removed by the next
//!   Setup. What the last install had and this one has not is removed (`installed-files.txt`).
//! - **Choices.** The folder, PATH, the menu entry and the desktop shortcut, and the update check, kept for the next
//!   Setup (an update installs with them).
//! - **The system's records** ([`system`]): on Windows the Apps entry (Modify and Uninstall run this Setup, copied
//!   into the folder), LumaLink in the .luma files' "Open with" list (Nebula opens them by default), the Start menu
//!   and desktop shortcuts and the folder on the user's PATH. On Linux the desktop entry (the applications menu and
//!   "Open with" for .luma), the icon and the .luma file type; on macOS LumaLink.app (Applications and the desktop).
//!   On both, PATH through the shells' startup files.

use anyhow::{bail, Context, Result};
use lumalink_core::say;
use lumalink_core::update::{self, Settings, SETUP_NAME, VERSION};
use std::collections::BTreeSet;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

/// The command line's file name.
pub const CLI: &str = if cfg!(windows) { "lumalink.exe" } else { "lumalink" };
/// The window's file name.
pub const GUI: &str = if cfg!(windows) { "lumalink-gui.exe" } else { "lumalink-gui" };
/// The files the last install wrote, one relative path a line.
const MANIFEST: &str = "installed-files.txt";
/// lld, and the names clang calls it by (each a link to it).
const LLD: &str = if cfg!(windows) { "lld.exe" } else { "lld" };
const LLD_NAMES: [&str; 3] = if cfg!(windows) { ["ld.lld.exe", "lld-link.exe", "ld64.lld.exe"] } else { ["ld.lld", "lld-link", "ld64.lld"] };
/// A file moved aside because it was in use; the next Setup removes it.
const ASIDE: &str = ".lumalink-old";

static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zip"));

/// LumaLink's icon as a PNG of `size` (128, 256 or 512; build.rs draws them), for Linux's menu and macOS's bundle.
/// Text in a property list or XML file.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn plist_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    /// .luma and .lumas: Nebula's types (CONTRACT-M1-M2 10), declared as imported (Nebula owns them) and opened
    /// by LumaLink at the rank "Alternate", so it is in "Open With" and never the default.
    pub(crate) fn document_types() -> String {
        let types = [("dev.nebula.luma", "luma", "LumaLink.Setup.FileType"), ("dev.nebula.lumas", "lumas", "LumaLink.Setup.FileTypePack")];
        let mut out = String::from("\t<key>CFBundleDocumentTypes</key>\n\t<array>\n");
        for (uti, _, row) in types {
            out.push_str(&format!(
                "\t\t<dict>\n\t\t\t<key>CFBundleTypeName</key>\n\t\t\t<string>{}</string>\n\t\t\t<key>CFBundleTypeRole</key>\n\t\t\t<string>Editor</string>\n\t\t\t<key>LSHandlerRank</key>\n\t\t\t<string>Alternate</string>\n\t\t\t<key>LSItemContentTypes</key>\n\t\t\t<array>\n\t\t\t\t<string>{uti}</string>\n\t\t\t</array>\n\t\t</dict>\n",
                plist_text(&lumalink_core::text::say_in(0, row, &[]))
            ));
        }
        out.push_str("\t</array>\n\t<key>UTImportedTypeDeclarations</key>\n\t<array>\n");
        for (uti, ending, row) in types {
            out.push_str(&format!(
                "\t\t<dict>\n\t\t\t<key>UTTypeIdentifier</key>\n\t\t\t<string>{uti}</string>\n\t\t\t<key>UTTypeDescription</key>\n\t\t\t<string>{}</string>\n\t\t\t<key>UTTypeConformsTo</key>\n\t\t\t<array>\n\t\t\t\t<string>public.zip-archive</string>\n\t\t\t</array>\n\t\t\t<key>UTTypeTagSpecification</key>\n\t\t\t<dict>\n\t\t\t\t<key>public.filename-extension</key>\n\t\t\t\t<array>\n\t\t\t\t\t<string>{ending}</string>\n\t\t\t\t</array>\n\t\t\t</dict>\n\t\t</dict>\n",
                plist_text(&lumalink_core::text::say_in(0, row, &[]))
            ));
        }
        out.push_str("\t</array>\n");
        out
    }

#[cfg(unix)]
fn icon_png(size: u32) -> &'static [u8] {
    match size {
        128 => include_bytes!(concat!(env!("OUT_DIR"), "/icon-128.png")),
        256 => include_bytes!(concat!(env!("OUT_DIR"), "/icon-256.png")),
        _ => include_bytes!(concat!(env!("OUT_DIR"), "/icon-512.png")),
    }
}

/// The person's choices for an install.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    pub folder: PathBuf,
    /// The folder on the user's PATH: `lumalink` in any new terminal.
    pub path: bool,
    /// LumaLink in the system's list of programs: the Start menu, the applications menu, Applications.
    pub menu: bool,
    pub desktop: bool,
    pub check_for_updates: bool,
}

impl Choices {
    /// The last install's choices; for a first install the defaults: the per-user programs folder, PATH, the menu
    /// entry and the update check on, no desktop shortcut.
    pub fn last() -> Choices {
        let (path, menu, desktop) = system::last_flags().unwrap_or((true, true, false));
        let folder = installed().map(|f| f.folder).unwrap_or_else(system::default_folder);
        Choices { folder, path, menu, desktop, check_for_updates: Settings::load().check_for_updates }
    }
}

/// The LumaLink installed now: its folder and version.
#[derive(Clone, Debug)]
pub struct Found {
    pub folder: PathBuf,
    pub version: String,
}

/// The install the system has a record of, when its folder still has LumaLink in it.
pub fn installed() -> Option<Found> {
    system::installed().filter(|f| f.folder.join(CLI).is_file())
}

/// Whether this Setup carries LumaLink's files (a Setup built without them is a test's).
pub fn has_files() -> bool {
    zip::ZipArchive::new(Cursor::new(PAYLOAD)).is_ok_and(|a| !a.is_empty())
}

/// What an install is doing, for its progress bar.
pub trait Progress: Sync {
    fn step(&self, done: u64, whole: u64);
}

/// Installs LumaLink into `choices.folder` with `choices`, over the install there (an update or a repair).
pub fn install(choices: &Choices, progress: &dyn Progress) -> Result<()> {
    let folder = &choices.folder;
    let mut archive = zip::ZipArchive::new(Cursor::new(PAYLOAD)).context("the Setup's archive")?;
    if archive.is_empty() {
        bail!(say!("LumaLink.Setup.Empty", setup = update::package_name(VERSION)));
    }
    std::fs::create_dir_all(folder).map_err(|e| anyhow::anyhow!(say!("LumaLink.Setup.CannotWrite", folder = folder.display(), why = e)))?;
    until_free(folder, Need::Move, HELD_FOR)?;
    remove_set_aside(folder);
    let whole: u64 = (0..archive.len()).filter_map(|i| archive.by_index_raw(i).ok().map(|e| e.size())).sum();
    let mut done = 0u64;
    let mut written = BTreeSet::new();
    let mut buffer = vec![0u8; 1 << 20];
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Some(relative) = entry.enclosed_name() else { bail!("{}: not a plain path in the Setup's archive", entry.name()) };
        let runs = entry.unix_mode().is_some_and(|m| m & 0o111 != 0);
        let target = folder.join(&relative);
        let new = beside(&target, ".new");
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).with_context(|| parent.display().to_string())?;
        }
        let mut out = patiently(|| std::fs::File::create(&new)).map_err(|e| anyhow::anyhow!(say!("LumaLink.Setup.CannotWrite", folder = new.display(), why = e)))?;
        loop {
            let n = entry.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            out.write_all(&buffer[..n]).map_err(|e| anyhow::anyhow!(say!("LumaLink.Setup.CannotWrite", folder = new.display(), why = e)))?;
            done += n as u64;
            progress.step(done, whole);
        }
        out.sync_all()?;
        drop(out);
        // The programs run; everything else is read.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(if runs { 0o755 } else { 0o644 }))?;
        }
        let _ = runs;
        put(&new, &target)?;
        written.insert(relative.to_string_lossy().replace('\\', "/"));
    }
    // lld under the names clang calls it by: links to the one file (on Windows hard links, copies where the disk has
    // none). A link takes no room, so the size Windows shows counts it once.
    let bin = folder.join("toolchain").join("bin");
    // Only Windows' hard links are counted (a Unix link is its own small file).
    #[cfg_attr(unix, allow(unused_mut))]
    let mut linked = 0u64;
    if bin.join(LLD).is_file() {
        for name in LLD_NAMES {
            let new = bin.join(format!("{name}.new"));
            let _ = std::fs::remove_file(&new);
            #[cfg(windows)]
            if std::fs::hard_link(bin.join(LLD), &new).is_ok() {
                linked += new.metadata().map_or(0, |m| m.len());
            } else {
                std::fs::copy(bin.join(LLD), &new).with_context(|| new.display().to_string())?;
            }
            #[cfg(unix)]
            std::os::unix::fs::symlink(LLD, &new).with_context(|| new.display().to_string())?;
            put(&new, &bin.join(name))?;
            written.insert(format!("toolchain/bin/{name}"));
        }
    }
    // This Setup, for Uninstall (and Modify in Windows' Apps), and as the mark of an installed LumaLink, which installs
    // its own updates (update::installed_copy).
    let me = std::env::current_exe()?;
    let copy = folder.join(SETUP_NAME);
    if !same_file(&me, &copy) {
        let new = beside(&copy, ".new");
        std::fs::copy(&me, &new).with_context(|| new.display().to_string())?;
        put(&new, &copy)?;
    }
    written.insert(SETUP_NAME.to_string());
    let mut settings = Settings::load();
    settings.check_for_updates = choices.check_for_updates;
    settings.save()?;
    // The system's records, with the files they put in the folder.
    written.extend(system::register(choices, folder_size(folder).saturating_sub(linked))?);
    // What the last install wrote and this one did not.
    if let Ok(last) = std::fs::read_to_string(folder.join(MANIFEST)) {
        let mut gone = Vec::new();
        for relative in last.lines().filter(|l| !l.is_empty() && !written.contains(*l)) {
            let path = folder.join(relative);
            if path.starts_with(folder) && !relative.contains("..") {
                remove_or_set_aside(&path);
                gone.push(path);
            }
        }
        remove_own_empty_folders(folder, &gone);
    }
    let list: String = written.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(folder.join(MANIFEST), list)?;
    update::remove_old_downloads();
    Ok(())
}

/// `path` with `suffix` added to its name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// How long a file operation waits for a file another program holds for a moment.
const HELD_FOR: std::time::Duration = std::time::Duration::from_secs(15);

/// Whether `error` is Windows refusing a file that another program has open: a file just written is opened by the
/// antivirus scan (and the search indexer) for a moment, and moving or removing it meanwhile fails with "Access is
/// denied" (5) or a sharing violation (32, 33). Elsewhere an open file can be moved and removed.
fn held(error: &std::io::Error) -> bool {
    cfg!(windows) && (error.kind() == std::io::ErrorKind::PermissionDenied || matches!(error.raw_os_error(), Some(5 | 32 | 33)))
}

/// Runs `op` until it succeeds, again while the file is held ([`held`]), for up to [`HELD_FOR`].
fn patiently<T>(mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let start = std::time::Instant::now();
    let mut wait = std::time::Duration::from_millis(20);
    loop {
        match op() {
            Err(e) if held(&e) && start.elapsed() < HELD_FOR => {
                std::thread::sleep(wait);
                wait = (wait * 2).min(std::time::Duration::from_millis(500));
            }
            result => return result,
        }
    }
}

/// Moves `new` over `target`. A target in use (on Windows a running program can be renamed but not replaced) is moved
/// aside first; a file held for a moment is waited for ([`patiently`]). When `new` cannot take its place, the old
/// file goes back, so a failed install leaves the last one working.
fn put(new: &Path, target: &Path) -> Result<()> {
    if std::fs::rename(new, target).is_ok() {
        return Ok(());
    }
    let aside = beside(target, &format!(".{}{ASIDE}", std::process::id()));
    let moved = target.exists();
    if moved {
        patiently(|| std::fs::rename(target, &aside)).map_err(|e| anyhow::anyhow!(say!("LumaLink.Setup.InUse", file = target.display(), why = e)))?;
    }
    patiently(|| std::fs::rename(new, target)).map_err(|e| {
        if moved {
            let _ = patiently(|| std::fs::rename(&aside, target));
        }
        let _ = std::fs::remove_file(new);
        anyhow::anyhow!(say!("LumaLink.Setup.CannotWrite", folder = target.display(), why = e))
    })
}

fn remove_or_set_aside(path: &Path) {
    if patiently(|| std::fs::remove_file(path)).is_err() && path.exists() {
        let _ = std::fs::rename(path, beside(path, &format!(".{}{ASIDE}", std::process::id())));
    }
}

/// Removes the files an earlier Setup moved aside (in use then; most are free now).
fn remove_set_aside(folder: &Path) {
    for file in files_under(folder) {
        if file.to_string_lossy().ends_with(ASIDE) {
            let _ = std::fs::remove_file(&file);
        }
    }
}

/// The files under `folder`, links as themselves (never followed).
fn files_under(folder: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![folder.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(t) if t.is_dir() => todo.push(path),
                Ok(_) => out.push(path),
                Err(_) => {}
            }
        }
    }
    out
}

/// Removes the folders under `folder` that held LumaLink's `files`, each when that leaves it empty (deepest first),
/// never `folder` itself: a folder of the person's own in the install folder stays, empty or not, since the install
/// folder may be one they chose with their own things in it.
fn remove_own_empty_folders(folder: &Path, files: &[PathBuf]) {
    let mut held = BTreeSet::new();
    for file in files {
        let mut at = file.parent();
        while let Some(dir) = at.filter(|d| *d != folder && d.starts_with(folder)) {
            held.insert(dir.to_path_buf());
            at = dir.parent();
        }
    }
    // A folder sorts before the folders in it, so the reverse order empties the deepest first.
    for dir in held.iter().rev() {
        let _ = std::fs::remove_dir(dir);
    }
}

fn folder_size(folder: &Path) -> u64 {
    files_under(folder).iter().filter_map(|f| f.symlink_metadata().ok()).map(|m| m.len()).sum()
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Whether `path` is there, as a file or a link (a link to nothing included).
fn present(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// The files an install wrote in `folder` (its list; for an install without one, LumaLink's own names), the files
/// moved aside, and the list itself. Nothing else in the folder is LumaLink's.
fn own_files(folder: &Path) -> Vec<PathBuf> {
    let mut out = listed_files(folder);
    out.retain(|f| present(f) && !f.is_dir());
    out
}

/// [`own_files`] with those that are gone already: an uninstall that stopped has left their empty folders.
fn listed_files(folder: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = match std::fs::read_to_string(folder.join(MANIFEST)) {
        Ok(list) => list.lines().filter(|l| inside(l)).map(|l| folder.join(l)).collect(),
        Err(_) => [CLI, GUI, SETUP_NAME, "LICENSE", "NOTICE", "README.md"]
            .iter()
            .map(|n| folder.join(n))
            .chain(["toolchain", "lumakit", "licenses", "targets"].iter().flat_map(|d| files_under(&folder.join(d))))
            .collect(),
    };
    out.extend(files_under(folder).into_iter().filter(|f| f.to_string_lossy().ends_with(ASIDE)));
    out.push(folder.join(MANIFEST));
    out
}

/// Whether a line of the install's list names a place inside the install folder: a relative path of plain names only.
/// An absolute path, a drive, `..` or `.` is not one of the files an install writes, so it is never removed.
fn inside(line: &str) -> bool {
    !line.is_empty() && Path::new(line).components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// What is about to be done with LumaLink's programs, and so what must be free first (asked on Windows alone).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Need {
    /// An install moves the old files aside ([`put`]). Windows lets a running program's file be moved, so an update
    /// goes on while an editor runs `lumalink lsp`; a file another program has open may not be moved.
    Move,
    /// An uninstall removes them, and a running program's file cannot be removed.
    Remove,
}

/// Waits until LumaLink's programs in `folder` are free for `need`, for up to `limit`, then names the first one that is
/// not. The antivirus scan holds a file for a moment right after a build has run it, and the window an update replaces
/// is still closing; a LumaLink window, `lumalink lsp` in an editor and a build's clang run for longer.
fn until_free(folder: &Path, need: Need, limit: std::time::Duration) -> Result<()> {
    let start = std::time::Instant::now();
    loop {
        match system::in_use(own_files(folder), need).first() {
            None => return Ok(()),
            Some(first) if start.elapsed() >= limit => {
                bail!(say!("LumaLink.Setup.InUse", file = first.display(), why = say!("LumaLink.Setup.Running")))
            }
            Some(_) => std::thread::sleep(std::time::Duration::from_millis(250)),
        }
    }
}

/// The install's own files in `folder` in the order an uninstall removes them: the command line program, the Setup and
/// the list of files last (the system's record goes after them all). An uninstall that stops at a file has then left
/// what the next one needs.
fn removal_order(folder: &Path, mut own: Vec<PathBuf>) -> Vec<PathBuf> {
    let last = [CLI, SETUP_NAME, MANIFEST].map(|name| folder.join(name));
    own.sort_by_key(|f| last.iter().position(|l| l == f).map_or(0, |place| place + 1));
    own
}

/// Whether `found` can be removed now: an error names the program that is in use ([`until_free`]).
pub fn removable(found: &Found) -> Result<()> {
    until_free(&found.folder, Need::Remove, HELD_FOR)
}

/// Removes LumaLink: its files (and its folder when nothing else is in it), its records in the system, its added
/// targets and imported game files (`targets::remove_own`), and its own files in its data folder
/// (`update::remove_own_data`); a folder goes only when nothing else is in it.
pub fn uninstall(found: &Found) -> Result<()> {
    removable(found)?;
    system::unregister(found)?;
    remove_files(&found.folder)?;
    // On Windows and Apple's systems the targets are in the data folder, so they go first.
    if let Some(targets) = lumalink_core::targets::targets_folder() {
        lumalink_core::targets::remove_own(&targets);
    }
    if let Some(data) = update::data_folder() {
        update::remove_own_data(&data);
    }
    system::forget();
    Ok(())
}

/// Removes LumaLink's files from `folder` and the folders that leaves empty, `folder` too. When a file cannot be
/// removed it stops there, and can be run again ([`removal_order`]).
fn remove_files(folder: &Path) -> Result<()> {
    let me = std::env::current_exe().unwrap_or_default();
    let listed = listed_files(folder);
    for file in removal_order(folder, own_files(folder)) {
        // On Windows this Setup's own file goes once it has ended (main: the copy in the temporary folder).
        if cfg!(windows) && same_file(&file, &me) {
            continue;
        }
        patiently(|| std::fs::remove_file(&file)).map_err(|e| anyhow::anyhow!(say!("LumaLink.Setup.InUse", file = file.display(), why = e)))?;
    }
    remove_own_empty_folders(folder, &listed);
    let _ = std::fs::remove_dir(folder);
    Ok(())
}

#[cfg(windows)]
pub mod system {
    //! Windows' records: the Apps entry, "Open with" for .luma, PATH (`HKCU\Environment`), the Start menu and desktop
    //! shortcuts, and the choices in `HKCU\Software\LumaLink`.
    use super::*;
    use winreg::enums::{RegType, HKEY_CURRENT_USER};
    use winreg::{RegKey, RegValue};

    /// Windows' record of LumaLink in Apps (Installed apps, "Programs and Features").
    pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\LumaLink";
    /// The last install's choices.
    pub const CHOICES_KEY: &str = r"Software\LumaLink";
    // Each name split where it would read as a text row's id (text::tests).
    /// LumaLink's file type for "Open with".
    const PROG_ID: &str = concat!("LumaLink", ".Mod");
    /// The modpack's (CONTRACT-M1-M2 10: Nebula's own is `Nebula.LumaPack`).
    const PACK_PROG_ID: &str = concat!("LumaLink", ".Modpack");
    /// Each file type LumaLink is in "Open with" for: its ending, LumaLink's ProgID for it and the type's name row.
    const TYPES: [(&str, &str, &str); 2] = [(".luma", PROG_ID, "LumaLink.Setup.FileType"), (".lumas", PACK_PROG_ID, "LumaLink.Setup.FileTypePack")];
    /// The shortcuts' file name.
    const SHORTCUT: &str = concat!("LumaLink", ".lnk");

    fn hkcu() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }

    /// `%LOCALAPPDATA%\Programs\LumaLink`, where per-user programs go.
    pub fn default_folder() -> PathBuf {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Programs").join("LumaLink")
    }

    /// The last install's PATH, Start menu and desktop choices.
    pub fn last_flags() -> Option<(bool, bool, bool)> {
        let key = hkcu().open_subkey(CHOICES_KEY).ok()?;
        let flag = |name: &str, default: bool| key.get_value::<u32, _>(name).ok().map_or(default, |v| v != 0);
        Some((flag("Path", true), flag("StartMenu", true), flag("Desktop", false)))
    }

    /// The install Windows has a record of.
    pub fn installed() -> Option<Found> {
        let key = hkcu().open_subkey(UNINSTALL_KEY).ok()?;
        let folder = PathBuf::from(key.get_value::<String, _>("InstallLocation").ok()?);
        let version = key.get_value::<String, _>("DisplayVersion").unwrap_or_default();
        Some(Found { folder, version })
    }

    /// Windows' records of the install: the choices, Apps, "Open with" for .luma, PATH and the shortcuts. Nothing is
    /// written into the folder.
    pub fn register(choices: &Choices, size: u64) -> Result<Vec<String>> {
        let (saved, _) = hkcu().create_subkey(CHOICES_KEY)?;
        saved.set_value("Path", &u32::from(choices.path))?;
        saved.set_value("StartMenu", &u32::from(choices.menu))?;
        saved.set_value("Desktop", &u32::from(choices.desktop))?;
        let folder = &choices.folder;
        let setup = folder.join(SETUP_NAME);
        let gui = folder.join(GUI);
        let (key, _) = hkcu().create_subkey(UNINSTALL_KEY)?;
        let quoted = |p: &Path| format!("\"{}\"", p.display());
        key.set_value("DisplayName", &"LumaLink")?;
        key.set_value("DisplayVersion", &VERSION)?;
        key.set_value("Publisher", &"keepvaibin")?;
        key.set_value("InstallLocation", &folder.display().to_string())?;
        key.set_value("DisplayIcon", &gui.display().to_string())?;
        key.set_value("UninstallString", &format!("{} --uninstall", quoted(&setup)))?;
        key.set_value("QuietUninstallString", &format!("{} --uninstall --silent", quoted(&setup)))?;
        key.set_value("ModifyPath", &quoted(&setup))?;
        key.set_value("URLInfoAbout", &format!("https://github.com/{}", update::REPOSITORY))?;
        key.set_value("HelpLink", &format!("https://github.com/{}#readme", update::REPOSITORY))?;
        key.set_value("EstimatedSize", &((size / 1024).min(u64::from(u32::MAX)) as u32))?;
        key.set_value("NoRepair", &1u32)?;

        // .luma and .lumas: LumaLink in "Open with"; the default (Nebula's, when it is installed) stays.
        let classes = r"Software\Classes";
        for (ending, prog_id, name) in TYPES {
            let (progid, _) = hkcu().create_subkey(format!(r"{classes}\{prog_id}"))?;
            progid.set_value("", &lumalink_core::text::say(name, &[]))?;
            progid.create_subkey("DefaultIcon")?.0.set_value("", &format!("{},0", gui.display()))?;
            progid.create_subkey(r"shell\open\command")?.0.set_value("", &format!("{} \"%1\"", quoted(&gui)))?;
            let (open_with, _) = hkcu().create_subkey(format!(r"{classes}\{ending}\OpenWithProgids"))?;
            open_with.set_raw_value(prog_id, &RegValue { bytes: vec![], vtype: RegType::REG_NONE })?;
        }
        shell::associations_changed();

        set_path(folder, choices.path)?;
        let start_menu = shell::programs_folder().map(|p| p.join(SHORTCUT));
        let desktop = shell::desktop_folder().map(|p| p.join(SHORTCUT));
        for (link, wanted) in [(start_menu, choices.menu), (desktop, choices.desktop)] {
            let Some(link) = link else { continue };
            if wanted {
                shell::shortcut(&link, &gui, folder, &say!("LumaLink.Setup.Tagline"))?;
            } else {
                let _ = std::fs::remove_file(&link);
            }
        }
        Ok(Vec::new())
    }

    /// Takes the folder off PATH, removes the shortcuts and "Open with".
    pub fn unregister(found: &Found) -> Result<()> {
        set_path(&found.folder, false)?;
        for link in [shell::programs_folder(), shell::desktop_folder()].into_iter().flatten() {
            let _ = std::fs::remove_file(link.join(SHORTCUT));
        }
        for (ending, prog_id, _) in TYPES {
            let _ = hkcu().delete_subkey_all(format!(r"Software\Classes\{prog_id}"));
            let open_with = format!(r"Software\Classes\{ending}\OpenWithProgids");
            if let Ok(key) = hkcu().open_subkey_with_flags(&open_with, winreg::enums::KEY_ALL_ACCESS) {
                let _ = key.delete_value(prog_id);
            }
            // The keys LumaLink's entry was in go once nothing else is in them (Nebula keeps its own there).
            for key in [open_with, format!(r"Software\Classes\{ending}")] {
                let empty = hkcu().open_subkey(&key).and_then(|k| k.query_info()).is_ok_and(|info| info.values == 0 && info.sub_keys == 0);
                if empty {
                    let _ = hkcu().delete_subkey(&key);
                }
            }
        }
        shell::associations_changed();
        Ok(())
    }

    /// The last records, once the files are gone: the choices and the Apps entry.
    pub fn forget() {
        let _ = hkcu().delete_subkey_all(CHOICES_KEY);
        let _ = hkcu().delete_subkey_all(UNINSTALL_KEY);
    }

    /// Of `files`, the programs (those moved aside too) that are not free for `need`.
    ///
    /// A file another program has open refuses to be opened alone (share mode 0). A running program's file does not:
    /// Windows closes it once the program is loaded, and refuses only to open it for writing (32, 33) while it runs.
    /// Any other refusal to write (5: a read-only file, no rights) says nothing about that.
    pub(super) fn in_use(files: Vec<PathBuf>, need: Need) -> Vec<PathBuf> {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_ALL: u32 = 7;
        let me = std::env::current_exe().unwrap_or_default();
        let open = |f: &Path| std::fs::OpenOptions::new().read(true).share_mode(0).open(f).is_err();
        let runs = |f: &Path| std::fs::OpenOptions::new().write(true).share_mode(SHARE_ALL).open(f).is_err_and(|e| matches!(e.raw_os_error(), Some(32 | 33)));
        files
            .into_iter()
            .filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("dll")) || (need == Need::Remove && f.to_string_lossy().ends_with(ASIDE)))
            .filter(|f| !same_file(f, &me))
            .filter(|f| (open(f) || (need == Need::Remove && runs(f))) && f.exists())
            .collect()
    }

    /// The user's PATH (`HKCU\Environment`, never the machine's) with `folder` on it or not, and without the lumalink
    /// folders an earlier Nebula put there (`<Nebula>\versions\<version>\lumalink`, which would stand before it).
    /// Programs started after the change see it.
    fn set_path(folder: &Path, on: bool) -> Result<()> {
        let (env, _) = hkcu().create_subkey("Environment")?;
        let (old, kind) = match env.get_raw_value("Path") {
            Ok(v) => (from_wide(&v.bytes), v.vtype),
            Err(_) => (String::new(), RegType::REG_EXPAND_SZ),
        };
        let new = path_with(&old, folder, on, &expand);
        if new == old {
            return Ok(());
        }
        if new.is_empty() {
            let _ = env.delete_value("Path");
        } else {
            let kind = if kind == RegType::REG_SZ { RegType::REG_SZ } else { RegType::REG_EXPAND_SZ };
            env.set_raw_value("Path", &RegValue { bytes: to_wide(&new), vtype: kind })?;
        }
        shell::environment_changed();
        Ok(())
    }

    fn from_wide(bytes: &[u8]) -> String {
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end])
    }

    fn to_wide(text: &str) -> Vec<u8> {
        text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect()
    }

    /// `%NAME%`s in `text` filled from the environment.
    fn expand(text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(open) = rest.find('%') {
            let Some(close) = rest[open + 1..].find('%') else { break };
            out.push_str(&rest[..open]);
            let name = &rest[open + 1..open + 1 + close];
            match std::env::var(name) {
                Ok(value) if !name.is_empty() => out.push_str(&value),
                _ => out.push_str(&rest[open..open + close + 2]),
            }
            rest = &rest[open + close + 2..];
        }
        out.push_str(rest);
        out
    }

    /// A PATH value with `folder` as its last entry (`on`) or without it, each entry as it was written otherwise; an
    /// entry is the folder when it names it once expanded, in any case, with or without a closing backslash.
    pub fn path_with(old: &str, folder: &Path, on: bool, expand: &dyn Fn(&str) -> String) -> String {
        let plain = |p: &str| p.trim().trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
        let ours = plain(&folder.to_string_lossy());
        let nebula_lumalink = |p: &str| {
            let p = plain(p);
            let mut parts = p.rsplit('\\');
            parts.next() == Some("lumalink") && parts.next().is_some() && parts.next() == Some("versions")
        };
        let mut entries: Vec<&str> = old.split(';').filter(|e| !e.trim().is_empty()).filter(|e| plain(&expand(e)) != ours && !nebula_lumalink(&expand(e))).collect();
        let folder = folder.to_string_lossy();
        if on {
            entries.push(&folder);
        }
        entries.join(";")
    }

    mod shell {
        //! The shell's parts: the user's folders, shortcuts, and the notices of changed settings.
        use std::path::{Path, PathBuf};
        use windows::core::{Interface, HSTRING};
        use windows::Win32::Foundation::{BOOL, HANDLE};
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::Shell::{IShellLinkW, SHChangeNotify, SHGetKnownFolderPath, ShellLink, FOLDERID_Desktop, FOLDERID_Programs, KF_FLAG_DEFAULT, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

        fn known(id: &windows::core::GUID) -> Option<PathBuf> {
            // SAFETY: the returned string is the shell's, freed once read.
            unsafe {
                let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, HANDLE::default()).ok()?;
                let path = p.to_string().ok().map(PathBuf::from);
                CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
                path
            }
        }

        /// The Start menu's programs folder of the user.
        pub fn programs_folder() -> Option<PathBuf> {
            known(&FOLDERID_Programs)
        }

        pub fn desktop_folder() -> Option<PathBuf> {
            known(&FOLDERID_Desktop)
        }

        /// A shortcut at `link` to `target`, starting in `folder`.
        pub fn shortcut(link: &Path, target: &Path, folder: &Path, tip: &str) -> anyhow::Result<()> {
            // SAFETY: COM on this thread (a second CoInitializeEx is harmless); every string lives through its call.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let shell_link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                shell_link.SetPath(&HSTRING::from(target.as_os_str()))?;
                shell_link.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
                shell_link.SetDescription(&HSTRING::from(tip))?;
                shell_link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
                if let Some(parent) = link.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                shell_link.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), BOOL::from(true))?;
            }
            Ok(())
        }

        /// Tells the shell the file types changed (Open with, icons).
        pub fn associations_changed() {
            unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
        }

        /// Tells running programs the environment changed (Explorer then starts new terminals with the new PATH).
        pub fn environment_changed() {
            use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};
            let name: Vec<u16> = "Environment".encode_utf16().chain(Some(0)).collect();
            let mut result = 0usize;
            // SAFETY: the name lives through the call.
            unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, name.as_ptr() as isize, SMTO_ABORTIFHUNG, 5000, &mut result) };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn no_variables(text: &str) -> String {
            text.replace("%LOCALAPPDATA%", r"C:\Users\a\AppData\Local")
        }

        #[test]
        fn path_gets_the_folder_once_at_its_end() {
            let folder = Path::new(r"C:\Users\a\AppData\Local\Programs\LumaLink");
            assert_eq!(path_with("", folder, true, &no_variables), folder.display().to_string());
            assert_eq!(path_with(r"C:\bin;", folder, true, &no_variables), format!(r"C:\bin;{}", folder.display()));
            // Already there, written another way: it moves to the end, once.
            let old = r"%LOCALAPPDATA%\Programs\lumalink\;C:\bin";
            assert_eq!(path_with(old, folder, true, &no_variables), format!(r"C:\bin;{}", folder.display()));
            assert_eq!(path_with(old, folder, false, &no_variables), r"C:\bin");
        }

        #[test]
        fn an_earlier_nebulas_lumalink_folder_leaves_path() {
            let folder = Path::new(r"D:\Tools\LumaLink");
            let old = r"C:\bin;%LOCALAPPDATA%\Programs\Nebula\versions\1.4.0\lumalink;C:\other\lumalink";
            assert_eq!(path_with(old, folder, false, &no_variables), r"C:\bin;C:\other\lumalink", "a lumalink folder of someone else stays");
        }

        #[test]
        fn variables_are_filled_and_unknown_ones_kept() {
            std::env::set_var("LUMALINK_SETUP_TEST_VARIABLE", "x");
            assert_eq!(expand("%LUMALINK_SETUP_TEST_VARIABLE%\\a;%NO_SUCH_VARIABLE_HERE%;100%"), "x\\a;%NO_SUCH_VARIABLE_HERE%;100%");
        }

        #[test]
        fn registry_strings_read_back() {
            assert_eq!(from_wide(&to_wide("C:\\a;D:\\b")), "C:\\a;D:\\b");
        }
    }
}

#[cfg(unix)]
pub mod system {
    //! Linux's and macOS's records, all in the user's home:
    //!
    //! - **The record**: `setup.json` in `update::data_folder` (the folder, the version, the choices).
    //! - **PATH**: `env` in the folder puts the folder on PATH (`env.fish` for fish), and one marked line in each
    //!   shell's startup files sources it: `~/.profile`, the bash files there are (`~/.bash_profile`, `~/.bash_login`,
    //!   `~/.bashrc`), `~/.zshenv` where zsh is, and `~/.config/fish/conf.d/lumalink.fish` where fish is. Terminals
    //!   opened after the install have it, as rustup does it.
    //! - **Linux**: the desktop entry `dev.nebula.lumalink.desktop` in `~/.local/share/applications` (in the menu when
    //!   chosen; always in "Open with" for .luma, Nebula's type `application/x-nebula-luma`), the type itself in
    //!   `~/.local/share/mime/packages`, the icon in `~/.local/share/icons/hicolor`, and a copy of the entry on the
    //!   desktop when chosen.
    //! - **macOS**: `LumaLink.app` in the folder (it starts the window), copied into `~/Applications` for the menu
    //!   (Launchpad, Spotlight) and linked on the desktop when chosen.
    use super::*;
    use serde::{Deserialize, Serialize};

    /// What the install was: the record LumaLink keeps of itself.
    #[derive(Serialize, Deserialize)]
    struct Record {
        folder: PathBuf,
        version: String,
        path: bool,
        menu: bool,
        desktop: bool,
        /// The shells' startup files Setup made for its line: removing the line removes them.
        #[serde(default)]
        made: Vec<PathBuf>,
    }

    /// The desktop entry's, the icon's and the window's name (lumalink_gui::look::APP_ID).
    const APP_ID: &str = lumalink_gui::look::APP_ID;
    /// The mark on the lines this Setup adds to the shells' startup files.
    const MARK: &str = "# LumaLink Setup";
    /// Nebula's type for a .luma (Nebula's platform/linux/dev.nebula.galaxy.xml).
    #[cfg(not(target_os = "macos"))]
    const LUMA_TYPE: &str = "application/x-nebula-luma";
    /// Nebula's type for a .lumas modpack (CONTRACT-M1-M2 10).
    #[cfg(not(target_os = "macos"))]
    const LUMAS_TYPE: &str = "application/x-nebula-lumas";

    fn home() -> PathBuf {
        std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute()).unwrap_or_else(|| PathBuf::from("/"))
    }

    fn named(variable: &str) -> Option<PathBuf> {
        std::env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute())
    }

    /// `$XDG_DATA_HOME`, else `~/.local/share`.
    fn data_home() -> PathBuf {
        named("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local").join("share"))
    }

    /// Where LumaLink goes: `~/.local/share/lumalink` on Linux (`$XDG_DATA_HOME`), `~/Library/LumaLink` on macOS.
    pub fn default_folder() -> PathBuf {
        if cfg!(target_os = "macos") {
            home().join("Library").join("LumaLink")
        } else {
            data_home().join("lumalink")
        }
    }

    fn record_file() -> Option<PathBuf> {
        update::data_folder().map(|d| d.join("setup.json"))
    }

    fn record() -> Option<Record> {
        serde_json::from_slice(&std::fs::read(record_file()?).ok()?).ok()
    }

    pub fn last_flags() -> Option<(bool, bool, bool)> {
        record().map(|r| (r.path, r.menu, r.desktop))
    }

    pub fn installed() -> Option<Found> {
        record().map(|r| Found { folder: r.folder, version: r.version })
    }

    /// The record, PATH, the menu entry and the desktop's; returns the files written into the folder.
    pub fn register(choices: &Choices, _size: u64) -> Result<Vec<String>> {
        let folder = &choices.folder;
        let mut made = record().map(|r| r.made).unwrap_or_default();
        let mut written = Vec::new();
        written.extend(set_path(folder, choices.path, &mut made)?);
        written.extend(desktop::register(folder, choices.menu, choices.desktop)?);
        let file = record_file().context("no home folder")?;
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).with_context(|| parent.display().to_string())?;
        }
        let record = Record {
            folder: folder.clone(),
            version: VERSION.to_string(),
            path: choices.path,
            menu: choices.menu,
            desktop: choices.desktop,
            made,
        };
        std::fs::write(&file, serde_json::to_string_pretty(&record)?).with_context(|| file.display().to_string())?;
        Ok(written)
    }

    pub fn unregister(found: &Found) -> Result<()> {
        let mut made = record().map(|r| r.made).unwrap_or_default();
        set_path(&found.folder, false, &mut made)?;
        desktop::unregister(&found.folder);
        Ok(())
    }

    /// The record goes with the data folder.
    pub fn forget() {
        if let Some(file) = record_file() {
            let _ = std::fs::remove_file(file);
        }
    }

    /// A running program's file can be replaced and removed here.
    pub(super) fn in_use(_files: Vec<PathBuf>, _need: Need) -> Vec<PathBuf> {
        Vec::new()
    }

    /// `text` in single quotes for sh: each `'` closed, escaped and opened again.
    pub fn sh_quoted(text: &str) -> String {
        format!("'{}'", text.replace('\'', r"'\''"))
    }

    /// `text` in single quotes for fish, where `\` and `'` are escaped.
    pub fn fish_quoted(text: &str) -> String {
        format!("'{}'", text.replace('\\', r"\\").replace('\'', r"\'"))
    }

    /// The `env` file: the folder first on PATH, once however often it is sourced.
    pub fn env_script(folder: &Path) -> String {
        let q = sh_quoted(&folder.to_string_lossy());
        format!("# LumaLink's folder on PATH. The shells' startup files source this file ({MARK}).\ncase \":${{PATH}}:\" in\n    *:{q}:*) ;;\n    *) export PATH={q}\":$PATH\" ;;\nesac\n")
    }

    pub fn fish_script(folder: &Path) -> String {
        let q = fish_quoted(&folder.to_string_lossy());
        format!("# LumaLink's folder on PATH ({MARK}).\nif not contains -- {q} $PATH\n    set -gx PATH {q} $PATH\nend\n")
    }

    /// `text` without the lines that carry the mark.
    pub fn without_marked(text: &str) -> String {
        text.split_inclusive('\n').filter(|l| !l.contains(MARK)).collect()
    }

    /// `text` with the marked line `line` at its end, on a line of its own.
    pub fn with_marked(text: &str, line: &str) -> String {
        let mut out = without_marked(text);
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("{line} {MARK}\n"));
        out
    }

    /// Whether `program` is installed: in one of the usual folders, or the login shell.
    fn has_shell(program: &str) -> bool {
        let shell = std::env::var("SHELL").unwrap_or_default();
        shell.rsplit('/').next() == Some(program)
            || ["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"].iter().any(|d| Path::new(d).join(program).is_file())
    }

    /// The shells' startup files that source `env`: `~/.profile` always; `~/.bash_profile` and `~/.bash_login` where
    /// they are (a bash login shell reads the first of them instead of `~/.profile`); `~/.bashrc` where it is or bash
    /// is the login shell (terminals that are not login shells read it); `~/.zshenv` (in `$ZDOTDIR`) where zsh is.
    fn startup_files() -> Vec<PathBuf> {
        let home = home();
        let mut files = vec![home.join(".profile")];
        for name in [".bash_profile", ".bash_login"] {
            if home.join(name).is_file() {
                files.push(home.join(name));
            }
        }
        if home.join(".bashrc").is_file() || std::env::var("SHELL").is_ok_and(|s| s.ends_with("/bash")) {
            files.push(home.join(".bashrc"));
        }
        let zdotdir = named("ZDOTDIR").unwrap_or_else(|| home.clone());
        if zdotdir.join(".zshenv").is_file() || has_shell("zsh") {
            files.push(zdotdir.join(".zshenv"));
        }
        files
    }

    fn fish_file() -> PathBuf {
        named("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config")).join("fish").join("conf.d").join("lumalink.fish")
    }

    /// Writes `text` to `file` through a new file moved over it, so a failure leaves the old one whole; its permissions
    /// are kept.
    fn replace_file(file: &Path, text: &str) -> Result<()> {
        // A startup file that is a link (to a dotfiles repository) is written through the link, by a new file beside
        // the file the link names (a move stays on one file system).
        let target = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
        let new = beside(&target, ".lumalink-new");
        std::fs::write(&new, text).with_context(|| new.display().to_string())?;
        if let Ok(meta) = std::fs::metadata(&target) {
            let _ = std::fs::set_permissions(&new, meta.permissions());
        }
        std::fs::rename(&new, &target).with_context(|| target.display().to_string())
    }

    /// `file` without LumaLink's lines. A file Setup `made` for the line goes when nothing else is in it.
    fn strip_marked(file: &Path, made: bool) -> Result<()> {
        let Ok(old) = std::fs::read_to_string(file) else { return Ok(()) };
        let new = without_marked(&old);
        if new == old {
            return Ok(());
        }
        if made && new.trim().is_empty() && !file.is_symlink() {
            return std::fs::remove_file(file).with_context(|| file.display().to_string());
        }
        replace_file(file, &new)
    }

    /// The folder on PATH or off it: `env` and `env.fish` in the folder and the marked lines that source them. `made`
    /// is the startup files Setup made, kept up to date. Returns the files written into the folder.
    fn set_path(folder: &Path, on: bool, made: &mut Vec<PathBuf>) -> Result<Vec<String>> {
        let env = folder.join("env");
        let line = format!(". {}", sh_quoted(&env.to_string_lossy()));
        if on {
            for file in startup_files() {
                if std::fs::symlink_metadata(&file).is_err() && !made.contains(&file) {
                    made.push(file.clone());
                }
                let old = std::fs::read_to_string(&file).unwrap_or_default();
                let new = with_marked(&old, &line);
                if new != old {
                    replace_file(&file, &new)?;
                }
            }
        } else {
            // Every file a line may be in, also those of shells no longer installed.
            let home = home();
            let mut files = startup_files();
            files.extend([".profile", ".bash_profile", ".bash_login", ".bashrc", ".zshenv"].map(|name| home.join(name)));
            files.sort();
            files.dedup();
            for file in files {
                strip_marked(&file, made.contains(&file))?;
            }
            made.clear();
        }
        let fish = fish_file();
        let fish_wanted = on && (fish.parent().and_then(Path::parent).is_some_and(Path::is_dir) || has_shell("fish"));
        if fish_wanted {
            if let Some(parent) = fish.parent() {
                std::fs::create_dir_all(parent).with_context(|| parent.display().to_string())?;
            }
            let source = format!("source {} {MARK}\n", fish_quoted(&folder.join("env.fish").to_string_lossy()));
            std::fs::write(&fish, source).with_context(|| fish.display().to_string())?;
        } else if std::fs::read_to_string(&fish).is_ok_and(|t| t.contains(MARK)) {
            let _ = std::fs::remove_file(&fish);
        }
        if on {
            std::fs::write(&env, env_script(folder)).with_context(|| env.display().to_string())?;
            std::fs::write(folder.join("env.fish"), fish_script(folder))?;
            Ok(vec!["env".into(), "env.fish".into()])
        } else {
            for name in ["env", "env.fish"] {
                let _ = std::fs::remove_file(folder.join(name));
            }
            Ok(Vec::new())
        }
    }

    #[cfg(not(target_os = "macos"))]
    mod desktop {
        //! The desktop entry, the .luma type and the icon (the freedesktop.org specifications every Linux desktop reads).
        use super::*;

        fn entry_file() -> PathBuf {
            data_home().join("applications").join(format!("{APP_ID}.desktop"))
        }

        fn type_file() -> PathBuf {
            data_home().join("mime").join("packages").join(format!("{APP_ID}.xml"))
        }

        fn icon_file() -> PathBuf {
            data_home().join("icons").join("hicolor").join("256x256").join("apps").join(format!("{APP_ID}.png"))
        }

        /// The desktop's folder: `XDG_DESKTOP_DIR` in `~/.config/user-dirs.dirs`, else `~/Desktop`; none when it is
        /// not there (no desktop).
        fn desktop_folder() -> Option<PathBuf> {
            let dirs = named("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config")).join("user-dirs.dirs");
            let named = std::fs::read_to_string(dirs).ok().and_then(|text| {
                text.lines().find_map(|l| {
                    let value = l.trim().strip_prefix("XDG_DESKTOP_DIR=")?.trim().trim_matches('"');
                    let value = value.replace("$HOME", &home().to_string_lossy());
                    Some(PathBuf::from(value)).filter(|p| p.is_absolute())
                })
            });
            named.unwrap_or_else(|| home().join("Desktop")).canonicalize().ok().filter(|p| p.is_dir() && *p != home())
        }

        /// A value of a desktop entry: `\`, newlines and tabs escaped.
        fn value(text: &str) -> String {
            text.replace('\\', r"\\").replace('\n', r"\n").replace('\t', r"\t").replace('\r', r"\r")
        }

        /// `path` as an argument of an entry's Exec: in double quotes, `"`, `` ` ``, `$` and `\` escaped within them,
        /// `%` doubled; then escaped as any value.
        pub fn exec_argument(path: &Path) -> String {
            let text = path.to_string_lossy();
            let mut quoted = String::from("\"");
            for c in text.chars() {
                match c {
                    '"' | '`' | '$' | '\\' => {
                        quoted.push('\\');
                        quoted.push(c);
                    }
                    '%' => quoted.push_str("%%"),
                    _ => quoted.push(c),
                }
            }
            quoted.push('"');
            value(&quoted)
        }

        /// The freedesktop locale name of each language LumaLink speaks, by its place in luma_validate::LANGUAGES.
        fn locale(language: &str) -> Option<&'static str> {
            Some(match language {
                "EuEnglish" => "en_GB",
                "UsFrench" => "fr_CA",
                "EuFrench" => "fr",
                "UsSpanish" => "es_MX",
                "EuSpanish" => "es",
                "EuGerman" => "de",
                "EuItalian" => "it",
                "EuDutch" => "nl",
                "UsPortuguese" => "pt_BR",
                "JpJapanese" => "ja",
                "KrKorean" => "ko",
                "CnSimpChinese" => "zh_CN",
                "TwTradChinese" => "zh_TW",
                _ => return None,
            })
        }

        /// The row `id` in each language that has a locale name, with the name.
        fn translations(id: &str) -> Vec<(&'static str, String)> {
            luma_languages().iter().enumerate().filter_map(|(i, l)| Some((locale(l)?, lumalink_core::text::say_in(i, id, &[])))).collect()
        }

        fn luma_languages() -> &'static [&'static str] {
            &lumalink_core::text::LANGUAGES
        }

        pub fn entry(folder: &Path, in_menu: bool) -> String {
            let mut out = String::from("[Desktop Entry]\nType=Application\nVersion=1.5\nName=LumaLink\n");
            out.push_str(&format!("Comment={}\n", value(&lumalink_core::text::say_in(0, "LumaLink.Setup.Tagline", &[]))));
            for (locale, text) in translations("LumaLink.Setup.Tagline") {
                out.push_str(&format!("Comment[{locale}]={}\n", value(&text)));
            }
            out.push_str(&format!("Icon={APP_ID}\nExec={} %F\nTerminal=false\nCategories=Development;\n", exec_argument(&folder.join(GUI))));
            out.push_str(&format!("MimeType={LUMA_TYPE};{LUMAS_TYPE};\nStartupWMClass={APP_ID}\n"));
            if !in_menu {
                // Only "Open with" lists it.
                out.push_str("NoDisplay=true\n");
            }
            out
        }

        fn xml(text: &str) -> String {
            text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
        }

        pub fn type_definition() -> String {
            let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- LumaLink Setup: Nebula's types of a .luma and a .lumas, for \"Open with\". -->\n");
            out.push_str("<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n");
            for (kind, row, glob) in [(LUMA_TYPE, "LumaLink.Setup.FileType", "*.luma"), (LUMAS_TYPE, "LumaLink.Setup.FileTypePack", "*.lumas")] {
                out.push_str(&format!("  <mime-type type=\"{kind}\">\n"));
                out.push_str(&format!("    <comment>{}</comment>\n", xml(&lumalink_core::text::say_in(0, row, &[]))));
                for (locale, text) in translations(row) {
                    out.push_str(&format!("    <comment xml:lang=\"{locale}\">{}</comment>\n", xml(&text)));
                }
                out.push_str(&format!("    <sub-class-of type=\"application/zip\"/>\n    <glob pattern=\"{glob}\"/>\n  </mime-type>\n"));
            }
            out.push_str("</mime-info>\n");
            out
        }

        /// Runs a desktop tool when it is there (it refreshes a cache the desktop also refreshes by itself).
        fn refresh(program: &str, args: &[&std::ffi::OsStr]) {
            let _ = std::process::Command::new(program).args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        }

        fn write(file: &Path, bytes: &[u8]) -> Result<()> {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).with_context(|| parent.display().to_string())?;
            }
            std::fs::write(file, bytes).with_context(|| file.display().to_string())
        }

        pub fn register(folder: &Path, menu: bool, on_desktop: bool) -> Result<Vec<String>> {
            write(&icon_file(), super::super::icon_png(256))?;
            write(&type_file(), type_definition().as_bytes())?;
            write(&entry_file(), entry(folder, menu).as_bytes())?;
            if let Some(desktop) = desktop_folder() {
                let shortcut = desktop.join(format!("{APP_ID}.desktop"));
                if on_desktop {
                    write(&shortcut, entry(folder, true).as_bytes())?;
                    // A launcher on the desktop runs only when it is executable (and, in GNOME, marked trusted).
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&shortcut, std::fs::Permissions::from_mode(0o755))?;
                    refresh("gio", &["set".as_ref(), shortcut.as_os_str(), "metadata::trusted".as_ref(), "true".as_ref()]);
                } else {
                    let _ = std::fs::remove_file(shortcut);
                }
            }
            refresh("update-mime-database", &[data_home().join("mime").as_os_str()]);
            refresh("update-desktop-database", &[data_home().join("applications").as_os_str()]);
            Ok(Vec::new())
        }

        pub fn unregister(_folder: &Path) {
            for file in [entry_file(), type_file(), icon_file()] {
                let _ = std::fs::remove_file(file);
            }
            if let Some(desktop) = desktop_folder() {
                let _ = std::fs::remove_file(desktop.join(format!("{APP_ID}.desktop")));
            }
            refresh("update-mime-database", &[data_home().join("mime").as_os_str()]);
            refresh("update-desktop-database", &[data_home().join("applications").as_os_str()]);
        }
    }

    #[cfg(target_os = "macos")]
    mod desktop {
        //! LumaLink.app: a bundle whose program starts the folder's window, so Launchpad, Spotlight, the Dock and the
        //! desktop show LumaLink with its icon.
        use super::*;

        // Split where it would read as a text row's id (text::tests).
        const BUNDLE: &str = concat!("LumaLink", ".app");

        fn applications() -> PathBuf {
            home().join("Applications").join(BUNDLE)
        }

        fn desktop_link() -> PathBuf {
            home().join("Desktop").join(BUNDLE)
        }

        /// An .icns of the icon at 128, 256 and 512 pixels (PNG entries, which macOS reads since 10.7).
        pub fn icns() -> Vec<u8> {
            let mut entries = Vec::new();
            for (kind, size) in [(b"ic07", 128), (b"ic08", 256), (b"ic09", 512)] {
                let png = super::super::icon_png(size);
                entries.extend_from_slice(kind);
                entries.extend_from_slice(&(png.len() as u32 + 8).to_be_bytes());
                entries.extend_from_slice(png);
            }
            let mut out = b"icns".to_vec();
            out.extend_from_slice(&(entries.len() as u32 + 8).to_be_bytes());
            out.extend_from_slice(&entries);
            out
        }

        fn xml(text: &str) -> String {
            text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
        }

        pub fn info_plist() -> String {
            // A bundle's version is numbers and dots: a beta's suffix is left off.
            let numbers = VERSION.split('-').next().unwrap_or(VERSION);
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\
                 \t<key>CFBundleName</key>\n\t<string>LumaLink</string>\n\t<key>CFBundleDisplayName</key>\n\t<string>LumaLink</string>\n\
                 \t<key>CFBundleIdentifier</key>\n\t<string>{APP_ID}</string>\n\t<key>CFBundleVersion</key>\n\t<string>{numbers}</string>\n\
                 \t<key>CFBundleShortVersionString</key>\n\t<string>{numbers}</string>\n\t<key>CFBundlePackageType</key>\n\t<string>APPL</string>\n\
                 \t<key>CFBundleExecutable</key>\n\t<string>LumaLink</string>\n\t<key>CFBundleIconFile</key>\n\t<string>LumaLink</string>\n\
                 \t<key>LSMinimumSystemVersion</key>\n\t<string>11.0</string>\n\t<key>NSHighResolutionCapable</key>\n\t<true/>\n\
                 \t<key>NSHumanReadableCopyright</key>\n\t<string>{}</string>\n{}</dict>\n</plist>\n",
                xml(lumalink_core::update::COPYRIGHT),
                crate::install::document_types()
            )
        }

        /// The bundle's program: the folder's window, with what it was given.
        pub fn launcher(folder: &Path) -> String {
            format!("#!/bin/sh\nexec {} \"$@\"\n", sh_quoted(&folder.join(GUI).to_string_lossy()))
        }

        /// Writes the bundle at `bundle`; returns its files, relative to the bundle's parent.
        fn write_bundle(bundle: &Path, folder: &Path) -> Result<Vec<String>> {
            use std::os::unix::fs::PermissionsExt;
            let contents = bundle.join("Contents");
            let files: [(&str, Vec<u8>, u32); 3] = [
                ("Contents/Info.plist", info_plist().into_bytes(), 0o644),
                ("Contents/MacOS/LumaLink", launcher(folder).into_bytes(), 0o755),
                ("Contents/Resources/LumaLink.icns", icns(), 0o644),
            ];
            std::fs::create_dir_all(contents.join("MacOS"))?;
            std::fs::create_dir_all(contents.join("Resources"))?;
            let mut written = Vec::new();
            for (relative, bytes, mode) in files {
                let file = bundle.join(relative);
                std::fs::write(&file, bytes).with_context(|| file.display().to_string())?;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode))?;
                written.push(format!("{BUNDLE}/{relative}"));
            }
            Ok(written)
        }

        /// Whether `bundle` is one this Setup wrote (its identifier is LumaLink's).
        fn ours(bundle: &Path) -> bool {
            std::fs::read_to_string(bundle.join("Contents").join("Info.plist")).is_ok_and(|t| t.contains(&format!("<string>{APP_ID}</string>")))
        }

        pub fn register(folder: &Path, menu: bool, on_desktop: bool) -> Result<Vec<String>> {
            let own = folder.join(BUNDLE);
            let written = write_bundle(&own, folder)?;
            let copy = applications();
            if menu {
                if present(&copy) && !ours(&copy) {
                    bail!(say!("LumaLink.Setup.CannotWrite", folder = copy.display(), why = say!("LumaLink.Setup.NotOurs")));
                }
                let _ = std::fs::remove_dir_all(&copy);
                write_bundle(&copy, folder)?;
            } else if ours(&copy) {
                let _ = std::fs::remove_dir_all(&copy);
            }
            let link = desktop_link();
            let ours_link = std::fs::read_link(&link).is_ok_and(|t| t == own);
            if on_desktop {
                if ours_link || !present(&link) {
                    let _ = std::fs::remove_file(&link);
                    std::os::unix::fs::symlink(&own, &link).with_context(|| link.display().to_string())?;
                }
            } else if ours_link {
                let _ = std::fs::remove_file(&link);
            }
            Ok(written)
        }

        pub fn unregister(folder: &Path) {
            if ours(&applications()) {
                let _ = std::fs::remove_dir_all(applications());
            }
            if std::fs::read_link(desktop_link()).is_ok_and(|t| t == folder.join(BUNDLE)) {
                let _ = std::fs::remove_file(desktop_link());
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn quoting_keeps_any_path_whole() {
            assert_eq!(sh_quoted("/home/a b/it's"), r"'/home/a b/it'\''s'");
            assert_eq!(fish_quoted(r"/x/it's\"), r"'/x/it\'s\\'");
        }

        /// The env file, run by sh with PATH as it is and with the folder on it already: the folder once, first.
        #[test]
        fn the_env_file_puts_the_folder_on_path_once() {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("Luma Link's");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("env"), env_script(&folder)).unwrap();
            let run = |path: &str| {
                let out = std::process::Command::new("sh")
                    .arg("-c")
                    .arg(format!(". {} && . {} && printf %s \"$PATH\"", sh_quoted(&folder.join("env").to_string_lossy()), sh_quoted(&folder.join("env").to_string_lossy())))
                    .env("PATH", path)
                    .output()
                    .unwrap();
                String::from_utf8(out.stdout).unwrap()
            };
            let ours = folder.to_string_lossy().into_owned();
            assert_eq!(run("/usr/bin:/bin"), format!("{ours}:/usr/bin:/bin"));
            assert_eq!(run(&format!("/usr/bin:{ours}:/bin")), format!("/usr/bin:{ours}:/bin"));
        }

        #[test]
        fn marked_lines_are_added_once_and_removed_alone() {
            let old = "export A=1\n# mine\n";
            let once = with_marked(old, ". '/x/env'");
            assert_eq!(once, format!("export A=1\n# mine\n. '/x/env' {MARK}\n"));
            assert_eq!(with_marked(&once, ". '/x/env'"), once, "again: the same file");
            assert_eq!(without_marked(&once), old);
            assert_eq!(with_marked("no newline", ". '/y/env'"), format!("no newline\n. '/y/env' {MARK}\n"));
        }

        #[test]
        fn a_startup_file_setup_made_goes_with_its_line_and_a_link_is_written_through() {
            let dir = tempfile::tempdir().unwrap();
            let made = dir.path().join(".profile");
            std::fs::write(&made, with_marked("", ". '/x/env'")).unwrap();
            strip_marked(&made, true).unwrap();
            assert!(!made.exists());
            let theirs = dir.path().join(".zshenv");
            std::fs::write(&theirs, with_marked("", ". '/x/env'")).unwrap();
            strip_marked(&theirs, false).unwrap();
            assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "", "a file of the user's stays, empty as it was");
            let kept = dir.path().join("dotfiles-bashrc");
            std::fs::write(&kept, with_marked("alias l=ls\n", ". '/x/env'")).unwrap();
            let link = dir.path().join(".bashrc");
            std::os::unix::fs::symlink(&kept, &link).unwrap();
            strip_marked(&link, false).unwrap();
            assert!(link.is_symlink());
            assert_eq!(std::fs::read_to_string(&kept).unwrap(), "alias l=ls\n");
            strip_marked(&dir.path().join("not-there"), true).unwrap();
        }

        #[cfg(not(target_os = "macos"))]
        #[test]
        fn the_desktop_entry_quotes_its_program_and_names_the_type() {
            let entry = desktop::entry(Path::new("/home/a/my $tools/lumalink"), false);
            assert!(entry.contains(r#"Exec="/home/a/my \\$tools/lumalink/lumalink-gui" %F"#), "{entry}");
            assert!(entry.contains("MimeType=application/x-nebula-luma;application/x-nebula-lumas;") && entry.contains("NoDisplay=true"), "{entry}");
            assert!(entry.contains("Comment[de]=") && entry.contains("Comment[ja]="), "{entry}");
            assert!(!desktop::entry(Path::new("/x"), true).contains("NoDisplay"));
            assert_eq!(desktop::exec_argument(Path::new("/a/100%")), r#""/a/100%%""#);
            let types = desktop::type_definition();
            assert!(types.contains("<glob pattern=\"*.luma\"/>") && types.contains("xml:lang=\"zh_TW\""), "{types}");
            assert!(types.contains("<mime-type type=\"application/x-nebula-lumas\">") && types.contains("<glob pattern=\"*.lumas\"/>"), "{types}");
        }
    }
}

#[cfg(test)]
mod tests {
    /// macOS: both types declared as Nebula's, LumaLink at the rank "Alternate" (Open With, never the default), and
    /// the property list's tags balanced.
    #[test]
    fn the_bundle_opens_both_types_as_an_alternate() {
        let types = super::document_types();
        assert_eq!(types.matches("<string>Alternate</string>").count(), 2, "{types}");
        for (uti, ending) in [("dev.nebula.luma", "luma"), ("dev.nebula.lumas", "lumas")] {
            assert_eq!(types.matches(&format!("<string>{uti}</string>")).count(), 2, "{uti}: {types}");
            assert!(types.contains(&format!("<string>{ending}</string>")), "{types}");
        }
        for tag in ["array", "dict", "key", "string"] {
            assert_eq!(types.matches(&format!("<{tag}>")).count(), types.matches(&format!("</{tag}>")).count(), "{tag}: {types}");
        }
        assert!(!types.contains("Owner") && !types.contains("Default"), "{types}");
    }

    use super::*;

    /// M-163: only plain relative lines of the install's list are taken as its files; an absolute path, a drive, `..`
    /// or `.` never is, so uninstall cannot remove a file outside the install folder.
    #[test]
    fn the_install_list_names_only_files_inside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("LumaLink");
        std::fs::create_dir_all(folder.join("toolchain")).unwrap();
        std::fs::write(folder.join("toolchain").join("clang"), "x").unwrap();
        let outside = dir.path().join("keep.txt");
        std::fs::write(&outside, "x").unwrap();
        let absolute = outside.to_string_lossy().into_owned();
        let list = format!("toolchain/clang\n{absolute}\n../keep.txt\n./toolchain/clang\nC:keep.txt\n/keep.txt\n\n");
        std::fs::write(folder.join(MANIFEST), list).unwrap();
        let mut found: Vec<String> = own_files(&folder).iter().map(|f| f.strip_prefix(&folder).unwrap().to_string_lossy().replace('\\', "/")).collect();
        found.sort();
        assert_eq!(found, [MANIFEST.to_string(), "toolchain/clang".to_string()]);
    }

    /// N-4041: only the folders LumaLink's files were in go, when empty; an empty folder of the person's own in the
    /// install folder stays (fails before: every empty folder under it was removed).
    #[test]
    fn only_lumalinks_own_empty_folders_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Tools");
        for d in ["toolchain/bin", "lumakit/source", "my projects/empty", "notes"] {
            std::fs::create_dir_all(folder.join(d)).unwrap();
        }
        std::fs::write(folder.join("notes/keep.txt"), "mine").unwrap();
        let files = [folder.join("toolchain/bin/clang"), folder.join("lumakit/source/camera.lum"), folder.join("lumalink")];
        remove_own_empty_folders(&folder, &files);
        assert!(!folder.join("toolchain").exists() && !folder.join("lumakit").exists(), "LumaLink's emptied folders go");
        assert!(folder.join("my projects/empty").is_dir(), "the person's empty folder stays");
        assert!(folder.join("notes/keep.txt").is_file() && folder.is_dir());
    }

    #[test]
    fn a_file_put_over_its_place_replaces_it() {
        let dir = tempfile::tempdir().unwrap();
        let (new, target) = (dir.path().join("a.exe.new"), dir.path().join("a.exe"));
        std::fs::write(&target, "old").unwrap();
        std::fs::write(&new, "new").unwrap();
        put(&new, &target).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert!(!new.exists());
    }

    /// The antivirus scan of a file just written holds it with no sharing for a moment: the move waits for it.
    #[cfg(windows)]
    #[test]
    fn a_new_file_held_for_a_moment_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (new, target) = (dir.path().join("a.exe.new"), dir.path().join("a.exe"));
        std::fs::write(&target, "old").unwrap();
        std::fs::write(&new, "new").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&new).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            drop(held);
        });
        put(&new, &target).unwrap();
        release.join().unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        // The old file was moved aside on the way; the next Setup removes it.
        remove_set_aside(dir.path());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// An uninstall right after a build: the antivirus scan still holds the build's linker for a moment. It is waited
    /// for, and only a program that stays in use is named.
    #[cfg(windows)]
    #[test]
    fn a_program_held_for_a_moment_is_not_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::time::Duration;
        let dir = tempfile::tempdir().unwrap();
        let linker = dir.path().join("ld.lld.exe");
        std::fs::write(&linker, "linker").unwrap();
        std::fs::write(dir.path().join(MANIFEST), "ld.lld.exe\n").unwrap();
        let hold = || std::fs::OpenOptions::new().read(true).share_mode(0).open(&linker).unwrap();

        let held = hold();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(held);
        });
        removable(&Found { folder: dir.path().to_path_buf(), version: String::new() }).unwrap();
        release.join().unwrap();

        let held = hold();
        let refused = until_free(dir.path(), Need::Remove, Duration::from_millis(300)).unwrap_err().to_string();
        assert!(refused.contains("ld.lld.exe"), "{refused}");
        drop(held);
    }

    /// `lumalink lsp` in an editor while LumaLink is removed or updated, with a program that really runs (a copy of
    /// Windows' `sort`, which reads until its input ends): the uninstall is refused until it ends, also once an update
    /// has moved its file aside; the update itself goes on.
    #[cfg(windows)]
    #[test]
    fn a_running_program_stops_an_uninstall_and_not_an_update() {
        use std::process::{Child, Command, Stdio};
        struct Ends(Child);
        impl Drop for Ends {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join(CLI);
        std::fs::copy(Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32").join("sort.exe"), &program).unwrap();
        std::fs::write(dir.path().join(MANIFEST), format!("{CLI}\n")).unwrap();
        let found = Found { folder: dir.path().to_path_buf(), version: String::new() };
        let refused = || until_free(dir.path(), Need::Remove, std::time::Duration::from_millis(300)).map_err(|e| e.to_string());
        removable(&found).unwrap();

        let mut running = Ends(Command::new(&program).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
        assert!(running.0.try_wait().unwrap().is_none(), "the program runs");
        let why = refused().unwrap_err();
        assert!(why.contains(CLI), "{why}");

        // An update: the running program's file is moved aside and the new one takes its place.
        until_free(dir.path(), Need::Move, HELD_FOR).unwrap();
        let new = dir.path().join("lumalink.exe.new");
        std::fs::write(&new, "new").unwrap();
        put(&new, &program).unwrap();
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
        assert!(running.0.try_wait().unwrap().is_none(), "the program still runs");
        let why = refused().unwrap_err();
        assert!(why.contains(ASIDE), "{why}");

        drop(running);
        removable(&found).unwrap();
    }

    /// A program that starts while LumaLink is removed stops the uninstall at its file. What is needed to run it again is
    /// still there then, and the next one leaves nothing, the folders the first one emptied too.
    #[cfg(windows)]
    #[test]
    fn a_stopped_uninstall_is_finished_by_the_next() {
        use std::process::{Command, Stdio};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("LumaLink");
        for f in ["LICENSE", "lumakit/source/net/a.lum", "toolchain/bin/clang.exe", SETUP_NAME] {
            std::fs::create_dir_all(folder.join(f).parent().unwrap()).unwrap();
            std::fs::write(folder.join(f), f).unwrap();
        }
        std::fs::copy(Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32").join("sort.exe"), folder.join(CLI)).unwrap();
        std::fs::write(folder.join(MANIFEST), format!("LICENSE\n{SETUP_NAME}\n{CLI}\nlumakit/source/net/a.lum\ntoolchain/bin/clang.exe\n")).unwrap();
        let mut running = Command::new(folder.join(CLI)).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let stopped = remove_files(&folder);
        let left: Vec<bool> = [CLI, SETUP_NAME, MANIFEST].iter().map(|f| folder.join(f).is_file()).collect();
        let _ = running.kill();
        let _ = running.wait();
        assert!(stopped.unwrap_err().to_string().contains(CLI));
        assert_eq!(left, [true; 3], "the program, the Setup and the list");
        remove_files(&folder).unwrap();
        assert!(!folder.exists(), "left: {:?}", files_under(&folder));
    }

    /// An uninstall that stops at a file leaves the program, the Setup and the list for the next one.
    #[test]
    fn the_setup_and_its_list_are_removed_last() {
        let folder = Path::new("LumaLink");
        let own = ["LICENSE", SETUP_NAME, MANIFEST, GUI, CLI, "targets/mine/tools/deep/x", "toolchain/bin/clang"].map(|f| folder.join(f)).to_vec();
        let nested = folder.join("targets").join(CLI);
        let order = removal_order(folder, own.into_iter().chain([nested.clone()]).collect());
        assert_eq!(order[order.len() - 3..], [folder.join(CLI), folder.join(SETUP_NAME), folder.join(MANIFEST)]);
        assert_eq!(order[..5], [folder.join("LICENSE"), folder.join(GUI), folder.join("targets/mine/tools/deep/x"), folder.join("toolchain/bin/clang"), nested]);
    }

    /// A new file that never frees leaves the old one in its place.
    #[cfg(windows)]
    #[test]
    fn a_failed_put_leaves_the_old_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (new, target) = (dir.path().join("a.exe.new"), dir.path().join("a.exe"));
        std::fs::write(&target, "old").unwrap();
        std::fs::write(&new, "new").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&new).unwrap();
        assert!(put(&new, &target).is_err());
        drop(held);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
    }
}
