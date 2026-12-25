// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Finds what a mod holds, however its folders are arranged: mods are published with a top folder or without, with
//! `riivolution/` beside their files, with the disc's folders loose, or with both.

use crate::riivolution;
use crate::texture_pack::{self, PackInfo};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// The disc's top-level folders in every release.
pub const DISC_FOLDERS: &[&str] = &[
    "AudioRes", "LayoutData", "MapPartsData", "MovieData", "ObjectData", "ParticleData", "StageData", "SystemData",
    "UsEnglish", "UsFrench", "UsSpanish", "EuEnglish", "EuFrench", "EuGerman", "EuItalian", "EuSpanish", "EuDutch",
    "JpJapanese", "KrKorean", "CnSimpChinese", "TwTradChinese", "HomeButton2",
];

/// Language folders: the disc of each region has only some of them.
pub const LANGUAGE_FOLDERS: &[&str] = &[
    "UsEnglish", "UsFrench", "UsSpanish", "EuEnglish", "EuFrench", "EuGerman", "EuItalian", "EuSpanish", "EuDutch",
    "JpJapanese", "KrKorean", "CnSimpChinese", "TwTradChinese",
];

const NOTE_EXTENSIONS: &[&str] = &["txt", "md", "pdf", "doc", "docx", "rtf", "png", "jpg", "jpeg", "gif", "webp", "url", "html", "htm", "nfo", "ini", "json", "xml", "csv", "bat", "sh", "exe"];

pub fn is_disc_folder(name: &str) -> bool {
    DISC_FOLDERS.iter().any(|f| f.eq_ignore_ascii_case(name))
}

pub fn is_note(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|e| NOTE_EXTENSIONS.contains(&e.as_str()))
}

/// The kinds of file the disc keeps by themselves, outside its archives (the console's own aside): archives, music,
/// sounds and movies. A file of any other kind without its folder is no file of the game's, whatever its name.
const GAME_FILE_EXTENSIONS: &[&str] = &["arc", "szs", "ast", "aw", "thp"];

/// Whether a file of this name may be one the game keeps by itself: worth looking for in the player's game.
pub fn is_game_file(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| GAME_FILE_EXTENSIONS.iter().any(|kind| e.eq_ignore_ascii_case(kind)))
}

fn child_any_case(dir: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

fn has_disc_folder(dir: &Path) -> bool {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .any(|e| e.path().is_dir() && is_disc_folder(&e.file_name().to_string_lossy()))
        })
        .unwrap_or(false)
}

/// Whether a folder of this name holds another game's files (SB4, SB4E01; this game's start RMG).
pub fn is_other_game_folder(name: &str) -> bool {
    (name.len() == 3 || name.len() == 6)
        && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && name.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
        && !name.starts_with("RMG")
}

/// One `.xml` patch file and the SD card root its paths start from.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PatchFile {
    pub xml: PathBuf,
    pub sd_root: PathBuf,
    pub riivolution_dir: PathBuf,
    /// The choices a Dolphin mod descriptor saved for it, by option key (they win over riivolution/config).
    pub preset: Option<std::collections::BTreeMap<String, usize>>,
}

/// What was found in a mod.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Layout {
    pub root: PathBuf,
    /// Riivolution patch files.
    pub patches: Vec<PatchFile>,
    /// A folder laid out as the disc is.
    pub files_root: Option<PathBuf>,
    /// Files with no place of their own: each goes where the game has a file of its name.
    pub loose: Vec<PathBuf>,
    pub pack: Option<PackInfo>,
    /// Compiled code for the Wii (`CustomCode_*.bin`, `.gct`, `.dol`, `.rel`).
    pub wii_code: Vec<PathBuf>,
    /// The name a Dolphin mod descriptor gives the mod (`display-name`).
    pub preset_name: Option<String>,
    /// Dolphin resource packs that came inside the mod as zips (texture_pack::is_resource_pack): unpacked and read with
    /// the texture pack, never placed as disc files.
    pub resource_packs: Vec<PathBuf>,
}

impl Layout {
    pub fn of(root: &Path) -> Layout {
        let mut layout = Layout { root: root.to_path_buf(), ..Default::default() };
        // riivolution/ anywhere a few folders down: archives have their own top folders.
        for entry in WalkDir::new(root).max_depth(4).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_dir() || !entry.file_name().to_string_lossy().eq_ignore_ascii_case("riivolution") {
                continue;
            }
            let riivolution_dir = entry.path().to_path_buf();
            let sd_root = riivolution_dir.parent().unwrap_or(root).to_path_buf();
            // A file of the mod's own, not a link to one elsewhere.
            let mut xmls: Vec<PathBuf> = fs::read_dir(&riivolution_dir)
                .map(|e| {
                    e.filter_map(Result::ok)
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")))
                        .collect()
                })
                .unwrap_or_default();
            xmls.sort();
            for xml in xmls {
                layout.patches.push(PatchFile { xml, sd_root: sd_root.clone(), riivolution_dir: riivolution_dir.clone(), preset: None });
            }
        }
        dolphin_descriptors(root, &mut layout);
        for entry in WalkDir::new(root).max_depth(8).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let extension = name.rsplit('.').next().unwrap_or("");
            if (name.starts_with("customcode") && name.ends_with(".bin")) || matches!(extension, "gct" | "dol" | "rel") || (extension == "ini" && name.len() >= 3 && name.starts_with("rmg")) {
                layout.wii_code.push(entry.path().to_path_buf());
            }
        }
        layout.wii_code.sort();
        let mut packs: Vec<PathBuf> = WalkDir::new(root)
            .max_depth(4)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file() && texture_pack::is_resource_pack(e.path()))
            .map(|e| e.path().to_path_buf())
            .collect();
        packs.sort();
        layout.resource_packs = packs;
        // A folder of the mod's own: a link (a junction too) may lead anywhere.
        if let Some(files) = child_any_case(root, "files").filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_dir())) {
            layout.files_root = Some(files);
        } else if has_disc_folder(root) {
            layout.files_root = Some(root.to_path_buf());
        } else if layout.patches.is_empty() {
            // Disc folders further down: the one folder that has them, or the deepest common place.
            let mut with: Vec<PathBuf> = WalkDir::new(root)
                .min_depth(1)
                .max_depth(4)
                .into_iter()
                .filter_entry(|e| !is_other_game_folder(&e.file_name().to_string_lossy()))
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_dir() && has_disc_folder(e.path()))
                .map(|e| e.path().to_path_buf())
                .collect();
            with.sort_by_key(|p| p.components().count());
            layout.files_root = with.into_iter().next();
        }
        layout.pack = texture_pack::scan(root);
        if layout.patches.is_empty() && layout.files_root.is_none() {
            let mut loose: Vec<PathBuf> = WalkDir::new(root)
                .max_depth(3)
                .into_iter()
                .filter_entry(|e| !is_other_game_folder(&e.file_name().to_string_lossy()))
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_file())
                .map(|e| e.path().to_path_buf())
                .filter(|p| !is_note(p) && !p.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("tex1_")))
                .filter(|p| !layout.wii_code.contains(p) && !layout.resource_packs.contains(p))
                .collect();
            loose.sort();
            layout.loose = loose;
        }
        layout
    }

    /// The saved choices beside a patch file, for this disc, with a Dolphin descriptor's over them.
    pub fn saved_choices(patch: &PatchFile, game_id: &str) -> std::collections::BTreeMap<String, usize> {
        let name = format!("{}.xml", game_id.get(..4).unwrap_or(game_id));
        let mut saved = child_any_case(&patch.riivolution_dir, "config")
            .and_then(|config| child_any_case(&config, &name))
            .and_then(|file| fs::read(file).ok())
            .map(|bytes| riivolution::parse_config(&riivolution::decode(&bytes)))
            .unwrap_or_default();
        if let Some(preset) = &patch.preset {
            saved.extend(preset.iter().map(|(k, v)| (k.clone(), *v)));
        }
        saved
    }
}

/// A file found by name anywhere under `root` (any case), the one nearest the top: a descriptor's path that no longer
/// leads anywhere, because the mod was zipped from another folder.
fn find_by_name(root: &Path, name: &str) -> Option<PathBuf> {
    WalkDir::new(root)
        .max_depth(8)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .min_by_key(|e| e.depth())
        .map(|e| e.path().to_path_buf())
}

/// A descriptor's path: from the descriptor's folder as written, then from the mod's top, then (relocated) the file or
/// folder of that name anywhere in the mod.
fn descriptor_path(root: &Path, beside: &Path, written: &str, folder: bool) -> Option<PathBuf> {
    let written = written.replace('\\', "/");
    let relative = written.trim_start_matches('/');
    let fits = |p: &Path| if folder { p.is_dir() } else { p.is_file() };
    let inside = |p: &Path| p.starts_with(root);
    for candidate in [beside.join(relative), root.join(relative)] {
        if fits(&candidate) && inside(&candidate) && crate::source::safe_relative(relative).is_some() {
            return Some(candidate);
        }
    }
    let name = relative.rsplit('/').find(|p| !p.is_empty())?;
    find_by_name(root, name).filter(|p| fits(p))
}

/// Dolphin's mod descriptors (`"type": "dolphin-game-mod-descriptor"`, a `.json` a few folders down): each Riivolution
/// patch it names, with its SD root and the choices it saved, and its display name.
fn dolphin_descriptors(root: &Path, layout: &mut Layout) {
    let mut found: Vec<PathBuf> = WalkDir::new(root)
        .max_depth(4)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("json")))
        .filter(|e| e.metadata().is_ok_and(|m| m.len() <= 1024 * 1024))
        .map(|e| e.path().to_path_buf())
        .collect();
    found.sort();
    for file in found {
        let Ok(value) = fs::read(&file).map(|b| serde_json::from_slice::<serde_json::Value>(&b).unwrap_or_default()) else { continue };
        if value.get("type").and_then(|t| t.as_str()) != Some("dolphin-game-mod-descriptor") {
            continue;
        }
        let beside = file.parent().unwrap_or(root).to_path_buf();
        if layout.preset_name.is_none() {
            layout.preset_name = value.get("display-name").and_then(|n| n.as_str()).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
        }
        let patches = value.pointer("/riivolution/patches").and_then(|p| p.as_array()).cloned().unwrap_or_default();
        for patch in patches {
            let Some(xml) = patch.get("xml").and_then(|x| x.as_str()).and_then(|x| descriptor_path(root, &beside, x, false)) else { continue };
            let riivolution_dir = xml.parent().unwrap_or(root).to_path_buf();
            let sd_root = patch
                .get("root")
                .and_then(|r| r.as_str())
                .and_then(|r| if r.trim_matches('/').is_empty() { Some(beside.clone()) } else { descriptor_path(root, &beside, r, true) })
                .unwrap_or_else(|| if riivolution_dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("riivolution")) { riivolution_dir.parent().unwrap_or(root).to_path_buf() } else { beside.clone() });
            // Each saved choice by Riivolution's key for its option: the id, else the section's name and the option's.
            let mut preset = std::collections::BTreeMap::new();
            for option in patch.get("options").and_then(|o| o.as_array()).cloned().unwrap_or_default() {
                let text = |k: &str| option.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                let key = if text("option-id").is_empty() { format!("{}{}", text("section-name"), text("option-name")) } else { text("option-id") };
                if let Some(choice) = option.get("choice").and_then(|c| c.as_u64()) {
                    preset.insert(key, choice as usize);
                }
            }
            match layout.patches.iter_mut().find(|p| p.xml == xml) {
                Some(have) => {
                    have.sd_root = sd_root;
                    have.preset = Some(preset);
                }
                None => layout.patches.push(PatchFile { xml, sd_root, riivolution_dir, preset: Some(preset) }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(root: &Path, relative: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
    }

    #[test]
    fn riivolution_inside_a_top_folder() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "Mod v1/riivolution/mod.xml");
        touch(dir.path(), "Mod v1/riivolution/config/RMGE.xml");
        touch(dir.path(), "Mod v1/ModFiles/StageData/a.arc");
        let layout = Layout::of(dir.path());
        assert_eq!(layout.patches.len(), 1);
        assert_eq!(layout.patches[0].sd_root, dir.path().join("Mod v1"));
        assert!(layout.files_root.is_none());
        assert!(layout.loose.is_empty());
    }

    /// Dolphin's mod descriptor: its patch's XML and SD root from the descriptor's folder, its saved choices by
    /// Riivolution's option keys (an id, else section and option names), its display name; a path that moved when the
    /// mod was zipped is found by its name.
    #[test]
    fn a_dolphin_descriptor_names_its_patch_root_and_choices() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "Pack/riivolution/pack.xml");
        touch(dir.path(), "Pack/files/StageData/a.arc");
        fs::write(
            dir.path().join("Pack.json"),
            r#"{"type": "dolphin-game-mod-descriptor", "version": 1, "base-file": "C:/games/SMG.iso", "display-name": "Night Pack",
               "riivolution": {"patches": [{"xml": "Pack/riivolution/pack.xml", "root": "/Pack",
                 "options": [{"section-name": "Pack", "option-id": "look", "option-name": "Look", "choice": 2},
                             {"section-name": "Pack", "option-name": "Music", "choice": 1}]}]}}"#,
        )
        .unwrap();
        let layout = Layout::of(dir.path());
        assert_eq!(layout.preset_name.as_deref(), Some("Night Pack"));
        assert_eq!(layout.patches.len(), 1, "{:?}", layout.patches);
        assert_eq!(layout.patches[0].sd_root, dir.path().join("Pack"));
        let saved = Layout::saved_choices(&layout.patches[0], "RMGE01");
        assert_eq!(saved.get("look"), Some(&2));
        assert_eq!(saved.get("PackMusic"), Some(&1));
        // Zipped from elsewhere: the paths written no longer lead anywhere; the files of those names are taken.
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "Top/riivolution/pack.xml");
        fs::write(
            dir.path().join("Top/mod.json"),
            r#"{"type": "dolphin-game-mod-descriptor", "riivolution": {"patches": [{"xml": "D:/Mods/Old/riivolution/pack.xml", "root": "D:/Mods/Old"}]}}"#,
        )
        .unwrap();
        let layout = Layout::of(dir.path());
        assert_eq!(layout.patches.len(), 1);
        assert_eq!(layout.patches[0].xml, dir.path().join("Top/riivolution/pack.xml"));
        assert_eq!(layout.patches[0].sd_root, dir.path().join("Top"));
        // Any other JSON is not a descriptor.
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("x.json"), r#"{"type": "something-else"}"#).unwrap();
        assert!(Layout::of(dir.path()).patches.is_empty());
    }

    #[test]
    fn disc_folders_at_the_top_or_below() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "ObjectData/a.arc");
        assert_eq!(Layout::of(dir.path()).files_root.as_deref(), Some(dir.path()));
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "top/game/ObjectData/a.arc");
        assert_eq!(Layout::of(dir.path()).files_root, Some(dir.path().join("top/game")));
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "files/ObjectData/a.arc");
        assert_eq!(Layout::of(dir.path()).files_root, Some(dir.path().join("files")));
    }

    #[test]
    fn another_games_folder_is_not_this_games_files() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "SB4/Neo/LayoutData/Buttons/a.png");
        touch(dir.path(), "SB4/Neo/ObjectData/b.arc");
        let layout = Layout::of(dir.path());
        assert!(layout.files_root.is_none());
        assert!(layout.loose.is_empty());
        assert!(is_other_game_folder("SB4E01") && is_other_game_folder("SB4"));
        assert!(!is_other_game_folder("RMGE01") && !is_other_game_folder("RMG") && !is_other_game_folder("Neo"));
    }

    #[test]
    fn loose_files_notes_and_code() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "Kuribo.arc");
        touch(dir.path(), "readme.txt");
        touch(dir.path(), "preview.png");
        touch(dir.path(), "code/RMGE01.gct");
        touch(dir.path(), "CustomCode/CustomCode_USA.bin");
        let layout = Layout::of(dir.path());
        assert_eq!(layout.loose, [dir.path().join("Kuribo.arc")]);
        assert_eq!(layout.wii_code.len(), 2);
    }
}
