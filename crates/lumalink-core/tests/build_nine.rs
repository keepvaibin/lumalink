// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! One mod built by `lumalink build` for the seven platforms the game runs on, then all nine of luma-format 6,
//! packed, and each library in the .luma read as its platform's loader will read it (check_luma_platforms.py: form,
//! luma_mod exported, no import from the system, no executable stack, constructors out of .init_array, 16 KiB pages on
//! Android, the Mach-O platform and its signature). Built twice: the same bytes.
//!
//! Needs LLVM 22.1.6 (LUMA_CLANG, else `build::default_clang`), the SDK (LUMA_SDK: luma.h and luma_ctors.ld, else
//! `nebula/native/include` beside this workspace), Python, and the checker (LUMA_PLATFORM_CHECK, else
//! `nebula/tools/lumacore/check_luma_platforms.py` beside this workspace). It runs in every `cargo test`: with all of
//! them found it builds; without, it says which is missing and checks nothing; with LUMA_SDK given (the gate gives it)
//! anything missing fails it, so a run asked to build never passes by building nothing (N-2004, N-4062).

use lumalink_core::{build, luma_file};
use lumascript::game::Game;
use std::path::{Path, PathBuf};

const SCRIPT: &str = "var seen = 0\n\non start {\n    var total = 0\n    var i = 0\n    while i < 100 {\n        total = total + i\n        i = i + 1\n    }\n    seen = total\n    log \"nine platforms: {seen}\"\n}\n";

fn manifest() -> String {
    let (major, minor) = luma_validate::FORMAT;
    format!(
        "{{\n  \"format\": \"{major}.{minor}\",\n  \"id\": \"test.nine\",\n  \"version\": \"1.0.0\",\n  \"name\": \"Nine\",\n  \"summary\": \"One mod for every platform.\",\n  \"authors\": [\"keepvaibin\"],\n  \"game\": {{ \"id\": \"RMG\" }}\n}}\n"
    )
}

fn libraries(folder: &Path) -> Vec<(String, Vec<u8>)> {
    build::TARGETS
        .iter()
        .map(|t| {
            let path = folder.join("code").join(t.platform).join(t.library);
            (t.platform.to_string(), std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        })
        .collect()
}

/// The Nebula tree beside this workspace (Cargo.toml's `nebula/`).
fn beside(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../nebula").join(rel)
}

/// What the test builds with: (SDK, checker, clang), or why it cannot. The reason is a failure when LUMA_SDK is given
/// (the run asked to build), and said and skipped when not.
fn tools() -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let sdk = std::env::var_os("LUMA_SDK").map(PathBuf::from).unwrap_or_else(|| beside("native/include"));
    if !sdk.join("luma.h").is_file() || !sdk.join("luma_ctors.ld").is_file() {
        return Err(format!("no SDK at {} (luma.h and luma_ctors.ld; LUMA_SDK)", sdk.display()));
    }
    let check = std::env::var_os("LUMA_PLATFORM_CHECK").map(PathBuf::from).unwrap_or_else(|| beside("tools/lumacore/check_luma_platforms.py"));
    if !check.is_file() {
        return Err(format!("no checker at {} (LUMA_PLATFORM_CHECK)", check.display()));
    }
    let clang = std::env::var_os("LUMA_CLANG").map(PathBuf::from).unwrap_or_else(build::default_clang);
    let found = build::clang_version(&clang).ok();
    if found.as_deref() != Some(build::LLVM) {
        return Err(format!("no LLVM {} at {} (found {:?}; LUMA_CLANG)", build::LLVM, clang.display(), found));
    }
    match std::process::Command::new("python").arg("--version").output() {
        Ok(o) if o.status.success() => {}
        _ => return Err("no Python on the PATH".into()),
    }
    Ok((sdk, check, clang))
}

#[test]
fn one_mod_builds_for_all_nine_and_each_library_reads_as_its_loader_will() {
    let (sdk, check, clang) = match tools() {
        Ok(t) => t,
        Err(why) => {
            assert!(std::env::var_os("LUMA_SDK").is_none(), "LUMA_SDK is given, so this test must build: {why}");
            eprintln!("skipped: {why}");
            return;
        }
    };
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("nine");
    std::fs::create_dir_all(folder.join("source")).unwrap();
    std::fs::write(folder.join("luma.json"), manifest()).unwrap();
    std::fs::write(folder.join("source/main.lum"), SCRIPT).unwrap();
    let game = Game::default();

    // None named: the seven the game runs on (M-006).
    let built = build::build(&folder, &game, &sdk, &clang, &dir.path().join("work1"), &[]).unwrap_or_else(|e| panic!("{e:?}"));
    let platforms: Vec<&str> = built.libraries.iter().map(|(p, _, _)| *p).collect();
    let seven: Vec<&str> = luma_validate::PLATFORMS.iter().copied().filter(|p| *p != "windows-arm64" && *p != "ios-arm64").collect();
    assert_eq!(platforms, seven);
    assert_eq!(built.recorded, seven, "each platform recorded in luma.json once");
    // Windows on ARM and iOS named: built and recorded, and from then on built with the rest.
    let named = ["windows-arm64".to_string(), "ios-arm64".to_string()];
    let two = build::build(&folder, &game, &sdk, &clang, &dir.path().join("work5"), &named).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(two.recorded, ["windows-arm64", "ios-arm64"]);
    let first = libraries(&folder);
    // The same sources, another work folder: all nine the mod lists, the same bytes (docs/modding/language/compiled-form.md,
    // section 1.2), and nothing more to record.
    let again = build::build(&folder, &game, &sdk, &clang, &dir.path().join("work2"), &[]).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(again.libraries.iter().map(|(p, _, _)| *p).collect::<Vec<_>>(), luma_validate::PLATFORMS);
    assert!(again.recorded.is_empty());
    for ((platform, a), (_, b)) in first.iter().zip(libraries(&folder)) {
        assert!(*a == b, "{platform}: a second build gives other bytes");
    }

    let luma = dir.path().join("nine.luma");
    luma_file::write(&luma_file::folder_files(&folder).unwrap(), &luma).unwrap();
    let out = std::process::Command::new("python")
        .args(["-X", "utf8", "-I"])
        .arg(&check)
        .arg(&luma)
        .output()
        .unwrap_or_else(|e| panic!("python {}: {e}", check.display()));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}{}", String::from_utf8_lossy(&out.stderr));
    // One line a platform (`<platform> OK ...`), each of luma-format's nine, then the checker's count.
    let ok: Vec<&str> = said.lines().filter_map(|l| l.split_whitespace().collect::<Vec<_>>().get(..2).filter(|w| w[1] == "OK").map(|w| w[0])).collect();
    let mut nine = luma_validate::PLATFORMS.to_vec();
    nine.sort_unstable();
    assert_eq!(ok, nine, "{said}");
    assert!(said.contains("9 of 9 needed platforms OK"), "{said}");

    // One platform asked for alone: only it is built, and an unknown one is refused by name before anything is.
    let one = build::build(&folder, &game, &sdk, &clang, &dir.path().join("work3"), &["ios-arm64".to_string()]).unwrap();
    assert_eq!(one.libraries.len(), 1);
    assert!(matches!(build::build(&folder, &game, &sdk, &clang, &dir.path().join("work4"), &["ps2".to_string()]), Err(build::BuildError::UnknownPlatform(p)) if p == "ps2"));
}
