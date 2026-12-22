// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! On Windows (MSVC) a resource file linked into lumalink.exe: LumaLink's icon (lumalink-gui's icon.rs draws it) and the
//! program's details (version, name, publisher), which Explorer's Properties show.

include!("../lumalink-gui/icon.rs");

fn main() {
    println!("cargo:rerun-if-changed=../lumalink-gui/icon.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let res = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("details.res");
        let mut bytes = icon::res(1);
        icon::add_details(&mut bytes, "LumaLink command line", "lumalink.exe", env!("CARGO_PKG_VERSION"));
        std::fs::write(&res, bytes).unwrap();
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
    // Windows gives a program's first thread 1 MB of stack; Linux and macOS give 8. Unoptimised (the debug build the
    // tests and CI run), the command line's parser alone takes more than 1 MB, and lumalink.exe stopped with a stack
    // overflow before it read its arguments. 8 MB here too; only what is used is committed.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bins=/STACK:8388608");
        } else {
            println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608");
        }
    }
}
