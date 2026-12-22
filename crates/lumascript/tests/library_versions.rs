// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! A library built at a newer version than the mod that calls it (docs/modding/language/compiled-form.md, the
//! library's types: fields only ever added at the end). Built as the library it is, linked with lld, loaded by a host
//! that calls its exports as a caller built against the older version does: with the older struct and case, and a
//! result place of the older size with guard bytes after it.
//!
//! M-138: a struct field the caller does not have takes its declared default (an enum case's fields have none: zero).
//! M-135: a case is read no further than the caller's case ends, and a struct result is written no further than the
//! caller's value.

mod common;

use lumascript::check::{self, ModFacts, Source};
use lumascript::emit;
use lumascript::game::Game;

const LIBRARY: &str = "pub struct Speed {
    a: f32
    speed: f32 = 1.5
}

pub enum Move { Stand, Walk(a: f32, pace: f32) }

pub fn take(s: Speed) -> f32 {
    return s.a + s.speed
}

pub fn walk(m: Move) -> f32 {
    match m {
        Move.Walk(a, pace) => return a + pace
        Move.Stand => return 0.0
    }
}

pub fn make(a: f32) -> Speed {
    return Speed { a: a, speed: 9.0 }
}
";

/// The host: a core of its own, the library begun and started, each export found by name in `luma_mod.exports` and
/// called as a mod built against version 1.0 calls it (Speed { a }, Move.Walk(a)).
const HOST: &str = r#"#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <malloc.h>
#include "luma.h"
static void* take_mem(const LumaMod* m, uint64_t s, uint64_t al) { (void)m; return _aligned_malloc((size_t)s, (size_t)(al < 16 ? 16 : al)); }
static void give_mem(const LumaMod* m, void* p) { (void)m; _aligned_free(p); }
static void rep(const LumaMod* m, const char* file, uint32_t line, uint32_t code, const char* const* args, uint32_t n) {
    (void)m; (void)args; (void)n; printf("report %s:%u %u\n", file, line, code);
}
static void lg(const LumaMod* m, const char* t) { (void)m; printf("log %s\n", t); }
static int32_t on_game_thread(void) { return 1; }
static const void* no_service(const LumaMod* m, const char* name, uint32_t major, uint32_t minor) { (void)m; (void)name; (void)major; (void)minor; return 0; }
static int caller_mod;
static const void* find(const LumaModInfo* info, const char* name) {
    for (uint32_t i = 0; i < info->export_count; i++) {
        const char* n = info->exports[i].name;
        size_t k = strlen(n), w = strlen(name);
        if (k >= w && strcmp(n + k - w, name) == 0) return info->exports[i].address;
    }
    printf("no export %s\n", name);
    ExitProcess(6);
    return 0;
}
typedef int32_t (*TakeFn)(const LumaMod*, const char*, uint32_t, const void*, uint32_t, const void*, float*);
typedef int32_t (*WalkFn)(const LumaMod*, const char*, uint32_t, const void*, uint32_t, uint32_t, const void*, float*);
typedef int32_t (*MakeFn)(const LumaMod*, const char*, uint32_t, const void*, float, uint32_t, void*);
int main(int argc, char** argv) {
    if (argc < 2) return 2;
    HMODULE dll = LoadLibraryA(argv[1]);
    if (dll == 0) { printf("no library\n"); return 4; }
    const LumaModInfo* info = (const LumaModInfo*)(void*)GetProcAddress(dll, "luma_mod");
    if (info == 0) { printf("no luma_mod\n"); return 5; }
    static LumaCore core;
    memset(&core, 0, sizeof core);
    core.size = (uint32_t)offsetof(LumaCore, service) + (uint32_t)sizeof(core.service);
    core.alloc = take_mem; core.free = give_mem; core.report = rep; core.log = lg; core.game_thread = on_game_thread;
    core.service = no_service;
    const LumaMod* self = (const LumaMod*)(void*)&info;
    const LumaMod* caller = (const LumaMod*)(void*)&caller_mod;
    info->begin(&core, self);
    if (info->start != 0 && info->start(&core, self) != 0) { printf("no start\n"); return 7; }

    /* A 1.0 Speed: { a } alone, 4 bytes. */
    struct { float a; } old_speed = { 1.0f };
    float r = -1.0f;
    int32_t st = ((TakeFn)find(info, ".take"))(caller, "c.lum", 1, 0, (uint32_t)sizeof old_speed, &old_speed, &r);
    printf("take %d %.2f\n", (int)st, r);

    /* A 1.0 Move.Walk: { a } alone, 4 bytes; what lies after it is not the caller's case (here 100). */
    struct { float a; float after; } old_walk = { 1.0f, 100.0f };
    r = -1.0f;
    st = ((WalkFn)find(info, ".walk"))(caller, "c.lum", 2, 0, 1u, 4u, &old_walk, &r);
    printf("walk %d %.2f\n", (int)st, r);

    /* make's result into a 1.0 Speed (4 bytes) with guard bytes after it. */
    unsigned char place[4 + 12];
    memset(place, 0xAB, sizeof place);
    st = ((MakeFn)find(info, ".make"))(caller, "c.lum", 3, 0, 2.0f, 4u, place);
    float a;
    memcpy(&a, place, 4);
    int guard = 1;
    for (int i = 4; i < (int)sizeof place; i++) guard &= place[i] == 0xAB;
    printf("make %d %.2f guard %s\n", (int)st, a, guard ? "kept" : "written");
    return 0;
}
"#;

fn game() -> Game {
    Game::default()
}

#[test]
fn an_older_callers_struct_and_case_take_defaults_and_its_result_is_not_overrun() {
    let Some(sdk) = common::sdk() else { return };
    let (module, d) = lumascript::parse_module(LIBRARY);
    assert!(d.is_empty(), "{d:?}");
    let sources = [Source { path: "kit/speed".into(), module }, check::std_source()];
    let game = game();
    let files = lumascript::on_compiler_stack(|| {
        let checked = check::check(&sources, &[], ModFacts::of_game(&game));
        let errors: Vec<_> = checked.diags.iter().filter(|(_, d)| !lumascript::diag::is_note(d.code)).collect();
        assert!(errors.is_empty(), "the checker refuses: {errors:?}");
        emit::emit_with("speedlib", "1.1.0", &sources, &[LIBRARY.to_string()], &[], &checked, &game).unwrap_or_else(|d| panic!("{d:?}")).files
    })
    .unwrap();
    let exports = &files.iter().find(|(p, _)| p == "lum/exports.c").unwrap().1;
    assert!(exports.contains("lm_fill_"), "the defaults' fill:\n{exports}");
    let clang = common::clang();
    let dir = std::env::temp_dir().join(format!("lumascript-versions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (rel, t) in &files {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, t).unwrap();
    }
    std::fs::create_dir_all(dir.join("source")).unwrap();
    let c_files: Vec<&String> = files.iter().map(|(rel, _)| rel).filter(|rel| rel.ends_with(".c")).collect();
    let out = std::process::Command::new(&clang)
        .current_dir(&dir)
        .arg("--target=x86_64-pc-windows-msvc")
        .args(emit::C_FLAGS)
        .arg("-I").arg(dir.join("lum")).arg("-I").arg(&sdk).arg("-I").arg(dir.join("source"))
        .args(["-shared", "-fuse-ld=lld", "-Wl,/NOENTRY", "-Wl,/NODEFAULTLIB", "-Wl,/NOIMPLIB"])
        .args(&c_files)
        .arg("-o").arg(dir.join("mod.dll"))
        .output()
        .unwrap();
    assert!(out.status.success(), "the library does not link:\n{}", String::from_utf8_lossy(&out.stderr));
    std::fs::write(dir.join("host.c"), HOST).unwrap();
    let out = std::process::Command::new(&clang)
        .current_dir(&dir)
        .arg("--target=x86_64-pc-windows-msvc")
        .arg("-I").arg(&sdk)
        .arg("host.c").arg("-o").arg(dir.join("host.exe"))
        .output()
        .unwrap();
    assert!(out.status.success(), "the host does not build:\n{}", String::from_utf8_lossy(&out.stderr));
    let ran = std::process::Command::new(dir.join("host.exe")).arg(dir.join("mod.dll")).output().unwrap();
    let lines: Vec<String> = String::from_utf8_lossy(&ran.stdout).lines().map(str::to_string).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(ran.status.code(), Some(0), "{lines:?}");
    // 1 + the default 1.5 (was 1 + 0); 1 + 0 (was 1 + the 100 after the caller's case); 2.0 written,
    // the guard bytes after the caller's 4 untouched (were overwritten by the library's 8).
    assert_eq!(lines, ["take 0 2.50", "walk 0 1.00", "make 0 2.00 guard kept"]);
}
