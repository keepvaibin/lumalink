// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! What the tests that compile and run C need: the SDK and LLVM 22.1.6's clang.
//!
//! The SDK is LUMA_SDK, else `nebula/native/include` in the Nebula tree beside this workspace (Cargo.toml's `nebula/`),
//! so the C of these tests is compiled and run in every `cargo test` where the tools are (N-2004). Without the SDK or
//! the clang the test says which is missing and checks nothing; with LUMA_SDK given (the gate gives it) a missing
//! one fails it: a run asked to build never passes by building nothing.

#![allow(dead_code)]

use std::path::PathBuf;

/// The clang the tests run: LUMA_CLANG, else LLVM's default place on Windows.
pub fn clang() -> PathBuf {
    std::env::var_os("LUMA_CLANG").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:/Program Files/LLVM/bin/clang.exe"))
}

/// The SDK's folder (luma.h), or None, said, when it or the clang cannot be found and LUMA_SDK was not given.
pub fn sdk() -> Option<PathBuf> {
    let given = std::env::var_os("LUMA_SDK").map(PathBuf::from);
    let sdk = given.clone().unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../nebula/native/include"));
    let why = if !sdk.join("luma.h").is_file() {
        format!("no SDK at {} (LUMA_SDK)", sdk.display())
    } else {
        let clang = clang();
        match std::process::Command::new(&clang).arg("--version").output() {
            Ok(o) if o.status.success() && String::from_utf8_lossy(&o.stdout).contains("clang version 22.1.6") => return Some(sdk),
            Ok(o) => format!("{} is not LLVM 22.1.6: {}", clang.display(), String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("")),
            Err(e) => format!("no clang at {} (LUMA_CLANG): {e}", clang.display()),
        }
    };
    assert!(given.is_none(), "LUMA_SDK is given, so this test must build: {why}");
    eprintln!("not compiled: {why}");
    None
}
