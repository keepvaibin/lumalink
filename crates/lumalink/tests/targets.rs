// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Game targets on the command line (docs/modding/reference/lumalink-commands/target.md, import.md): `target list`,
//! `use` and `add`, `--target`, `import`, and the calm refusal of `run` and `test` when the installed Nebula is not the
//! one the target is for. Each run has private LumaLink and Nebula folders, so nothing on this computer is read or
//! changed.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Run {
    code: i32,
    out: String,
    err: String,
}

/// `lumalink` in English with private folders under `dir`: LumaLink's data, the bundled targets, Nebula's data and
/// its install root.
fn lumalink(dir: &Path, args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_lumalink"))
        .args(["--language", "UsEnglish"])
        .args(args)
        .env("LUMALINK_DATA", dir.join("lumalink"))
        .env("LUMALINK_TARGETS", dir.join("bundled"))
        .env("NEBULA_DATA", dir.join("nebula-data"))
        .env("NEBULA_INSTALL_ROOT", dir.join("nebula"))
        .env_remove("LUMALINK_TARGET")
        .env_remove("LUMA_TEST_BIN")
        .output()
        .unwrap();
    Run { code: out.status.code().unwrap_or(-1), out: String::from_utf8_lossy(&out.stdout).into_owned(), err: String::from_utf8_lossy(&out.stderr).into_owned() }
}

/// A Nebula installed under `dir`: `version` running, its game files of store version `store`.
fn install_nebula(dir: &Path, version: &str, store: u32) {
    let root = dir.join("nebula");
    std::fs::create_dir_all(root.join("versions").join(version)).unwrap();
    std::fs::create_dir_all(root.join("content")).unwrap();
    std::fs::write(root.join("current.json"), format!("{{\"version\": \"{version}\"}}")).unwrap();
    let mut pak = nebula_import::cook::store::MAGIC.to_vec();
    pak.extend_from_slice(&store.to_le_bytes());
    pak.extend_from_slice(&[0; 52]);
    std::fs::write(root.join("content").join("game.pak"), pak).unwrap();
}

/// A target SDK at `folder`: target.json, a function row file and luma.h.
fn sdk(folder: &Path, id: &str, release: &str) {
    std::fs::create_dir_all(folder.join("luma").join("sdk")).unwrap();
    std::fs::write(folder.join("luma").join("sdk").join("luma.h"), "/* luma.h */\n").unwrap();
    std::fs::write(folder.join("luma").join("game.rows"), "").unwrap();
    let name = format!("Nebula {}", id.trim_start_matches("nebula-"));
    let manifest = serde_json::json!({
        "id": id, "name": name, "nebula": format!(">={release} <3.0.0"), "min_nebula": release, "store_version": OWN, "luma_api": 1
    });
    std::fs::write(folder.join("target.json"), manifest.to_string()).unwrap();
}

fn new_mod(dir: &Path) -> PathBuf {
    let folder = dir.join("round");
    let made = lumalink(dir, &["new", folder.to_str().unwrap(), "--id", "test.round", "--name", "Round", "--summary", "One line.", "--author", "keepvaibin"]);
    assert_eq!(made.code, 0, "{}{}", made.out, made.err);
    folder
}

/// Whether `n` is said as a number of its own (not inside a temporary folder's name).
fn says_number(text: &str, n: u32) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| word == n.to_string())
}

const OWN: u32 = nebula_import::cook::store::VERSION;

#[test]
fn targets_are_listed_and_chosen() {
    let dir = tempfile::tempdir().unwrap();
    // Nothing bundled or added: this LumaLink's own target, with no Nebula and no game files.
    let list = lumalink(dir.path(), &["target", "list"]);
    assert_eq!(list.code, 0, "{}{}", list.out, list.err);
    assert!(list.out.contains("* Nebula 2.0 (nebula-2.0)"), "{}", list.out);
    assert!(list.out.contains("Nebula 2.0.0 is not installed"), "{}", list.out);
    assert!(list.out.contains("Game files: none yet"), "{}", list.out);

    // Chosen by its short id and kept in LumaLink's settings.
    let chosen = lumalink(dir.path(), &["target", "use", "2.0"]);
    assert_eq!(chosen.code, 0, "{}{}", chosen.out, chosen.err);
    let settings = std::fs::read_to_string(dir.path().join("lumalink").join("settings.json")).unwrap();
    assert!(settings.contains("\"target\": \"nebula-2.0\""), "{settings}");

    // A target that is not there: exit 1, the ones there named, both as the command and as --target.
    for args in [&["target", "use", "nebula-9.9"][..], &["--target", "nebula-9.9", "target", "list"]] {
        let refused = lumalink(dir.path(), args);
        assert_eq!(refused.code, 1, "{args:?}: {}{}", refused.out, refused.err);
        assert!(refused.err.contains("There is no target nebula-9.9. The targets: nebula-2.0"), "{args:?}: {}", refused.err);
    }
}

#[test]
fn a_target_sdk_is_added_only_without_game_files() {
    let dir = tempfile::tempdir().unwrap();
    // The SDK that comes with LumaLink, and a newer one to add.
    sdk(&dir.path().join("bundled").join("nebula-2.0"), "nebula-2.0", "2.0.0");
    let newer = dir.path().join("sdk");
    sdk(&newer, "nebula-2.1", "2.1.0");

    // With the game's program in it, it is refused and nothing is added.
    std::fs::write(newer.join("Nebula.exe"), "MZ").unwrap();
    let refused = lumalink(dir.path(), &["target", "add", newer.to_str().unwrap()]);
    assert_eq!(refused.code, 1, "{}{}", refused.out, refused.err);
    assert!(refused.err.contains("Nebula.exe"), "{}", refused.err);
    assert!(!dir.path().join("lumalink").join("targets").join("nebula-2.1").exists());

    std::fs::remove_file(newer.join("Nebula.exe")).unwrap();
    let added = lumalink(dir.path(), &["target", "add", newer.to_str().unwrap()]);
    assert_eq!(added.code, 0, "{}{}", added.out, added.err);
    assert!(dir.path().join("lumalink").join("targets").join("nebula-2.1").join("target.json").is_file());
    // The newest target is the one chosen when none is named; the bundled one is still there.
    let list = lumalink(dir.path(), &["target", "list"]);
    assert!(list.out.contains("* Nebula 2.1 (nebula-2.1)") && list.out.contains("  Nebula 2.0 (nebula-2.0)"), "{}", list.out);
}

#[test]
fn an_import_changes_nothing_when_it_fails() {
    let dir = tempfile::tempdir().unwrap();
    let not_a_disc = dir.path().join("notes.iso");
    std::fs::write(&not_a_disc, vec![7u8; 4096]).unwrap();
    let refused = lumalink(dir.path(), &["import", not_a_disc.to_str().unwrap()]);
    assert_eq!(refused.code, 1, "{}{}", refused.out, refused.err);
    assert!(refused.err.contains("cannot be read as a disc image"), "{}", refused.err);
    let folder = dir.path().join("lumalink").join("targets").join("nebula-2.0");
    assert!(!folder.join("game.pak").exists() && !folder.join(".game.pak.importing").exists());

    let removed = lumalink(dir.path(), &["import", "--remove"]);
    assert_eq!(removed.code, 0, "{}{}", removed.out, removed.err);
    assert!(removed.out.contains("No game files are imported for Nebula 2.0"), "{}", removed.out);
}

/// A mod of loose files converted before the game is there: it waits for the game, how to give it is said as the
/// command line gives it, and nothing is written. One with nothing for the game says that.
#[test]
fn a_mod_of_loose_files_asks_for_the_game() {
    let dir = tempfile::tempdir().unwrap();
    let (loose, out) = (dir.path().join("loose"), dir.path().join("out"));
    std::fs::create_dir(&loose).unwrap();
    std::fs::write(loose.join("Kuribo.arc"), "made up").unwrap();
    let args = ["convert", loose.to_str().unwrap(), out.to_str().unwrap()];
    let waits = lumalink(dir.path(), &args);
    assert_eq!(waits.code, 2, "{}{}", waits.out, waits.err);
    for part in ["cannot be converted yet", "(Kuribo.arc)", "lumalink import <disc image>", "--game <game.pak>"] {
        assert!(waits.err.contains(part), "{part}: {}", waits.err);
    }
    assert!(!waits.err.contains("can be used by the game") && !out.exists(), "{}", waits.err);

    std::fs::rename(loose.join("Kuribo.arc"), loose.join("readme.txt")).unwrap();
    let nothing = lumalink(dir.path(), &args);
    assert_eq!(nothing.code, 2, "{}{}", nothing.out, nothing.err);
    assert!(nothing.err.contains("can be used by the game") && !nothing.err.contains("--game"), "{}", nothing.err);
}

#[test]
fn another_nebula_is_never_started() {
    let dir = tempfile::tempdir().unwrap();
    let folder = new_mod(dir.path());
    std::fs::create_dir_all(folder.join("tests").join("starts")).unwrap();
    std::fs::write(folder.join("tests").join("starts").join("test.json"), "{}").unwrap();
    // The beta: an older version, with game files of another store version.
    install_nebula(dir.path(), "2.0.0-beta.1", 40);
    for args in [&["run", folder.to_str().unwrap()][..], &["test", folder.to_str().unwrap()]] {
        let refused = lumalink(dir.path(), args);
        assert_eq!(refused.code, 1, "{args:?}: {}{}", refused.out, refused.err);
        assert!(refused.err.contains("Nebula 2.0.0-beta.1 is installed, and this target needs Nebula 2.0.0 or newer"), "{args:?}: {}", refused.err);
        // Said in words: never the store numbers.
        assert!(!says_number(&refused.err, 40) && !says_number(&refused.err, OWN), "{args:?}: {}", refused.err);
    }
    // Checking still works.
    let checked = lumalink(dir.path(), &["check", folder.to_str().unwrap()]);
    assert_eq!(checked.code, 0, "{}{}", checked.out, checked.err);

    // None installed: the same calm refusal, with what to install.
    std::fs::remove_dir_all(dir.path().join("nebula")).unwrap();
    let refused = lumalink(dir.path(), &["test", folder.to_str().unwrap()]);
    assert_eq!(refused.code, 1, "{}{}", refused.out, refused.err);
    assert!(refused.err.contains("Nebula is not installed on this computer") && refused.err.contains("Install Nebula 2.0.0 or newer"), "{}", refused.err);

    // The release: ready.
    install_nebula(dir.path(), "2.0.0", OWN);
    let list = lumalink(dir.path(), &["target", "list"]);
    assert!(list.out.contains("Nebula 2.0.0 is installed and ready"), "{}", list.out);
}
