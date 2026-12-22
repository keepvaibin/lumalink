// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! A mod's `test` blocks (docs/modding/reference/lumascript/tests.md): left out of the mod's own build; in a test build
//! the plain tests run from `luma_tests` with no game (a host as LumaLink's runner is), and the game tests one after
//! another from start, each saying its end as a fact. Built and run with clang against the SDK (`LUMA_SDK`).

mod common;

use luma_validate::names::Types;
use lumascript::check::{self, ModFacts, Source};
use lumascript::emit;
use lumascript::game::Game;
use std::collections::HashMap;

const GAME: &str = r#"{"types": [{"kind": "alias", "name": "s32", "of": "int", "record": null}], "globals": [], "left_out": []}"#;

/// A game with one function and, when LUMA_SDK names the SDK, the services its headers declare.
fn game() -> Game {
    let mut functions: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    functions.entry("MR::isPlayerDead".to_string()).or_default().push(("bool()".to_string(), false));
    let mut game = Game::new(functions, Some(Types::from_json(GAME.as_bytes()).unwrap()));
    if let Some(sdk) = common::sdk() {
        let mut headers = std::collections::BTreeMap::new();
        for e in std::fs::read_dir(&sdk).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("luma") && name.ends_with(".h") {
                headers.insert(name, std::fs::read_to_string(e.path()).unwrap());
            }
        }
        let (services, errors) = lumascript::svc::Services::of_sdk(&headers);
        assert!(errors.is_empty(), "{errors:?}");
        game.services = services;
    }
    game
}

/// The C of a program, as a test build (`tests`) or the mod's own.
fn files(text: &str, tests: bool) -> Vec<(String, String)> {
    let (module, diags) = lumascript::parse_module(text);
    assert!(diags.is_empty(), "does not parse: {diags:?}");
    let sources = [Source { path: "main".into(), module }, check::std_source()];
    let game = game();
    lumascript::on_compiler_stack(|| {
        let checked = check::check(&sources, &[], ModFacts::of_game(&game));
        let errors: Vec<_> = checked.diags.iter().filter(|(_, d)| !lumascript::diag::is_note(d.code)).collect();
        assert!(errors.is_empty(), "the checker refuses: {errors:?}");
        let emitted = if tests {
            emit::emit_tests("tested", "1.0.0", &sources, &[text.to_string()], &[], &checked, &game)
        } else {
            emit::emit_with("tested", "1.0.0", &sources, &[text.to_string()], &[], &checked, &game)
        };
        emitted.unwrap_or_else(|d| panic!("{d:?}")).files
    })
    .unwrap()
}

/// The program's test build linked as a library and run by `host` (C): its exit code and its lines. None without the SDK.
fn run(name: &str, text: &str, host: &str) -> Option<(i32, Vec<String>)> {
    let Some(sdk) = common::sdk() else {
        eprintln!("not run: LUMA_SDK is not set");
        return None;
    };
    let files = files(text, true);
    let clang = std::env::var_os("LUMA_CLANG").unwrap_or_else(|| "C:/Program Files/LLVM/bin/clang.exe".into());
    let dir = std::env::temp_dir().join(format!("lumascript-tests-{}-{name}", std::process::id()));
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
        .unwrap_or_else(|e| panic!("clang {clang:?}: {e}"));
    assert!(out.status.success(), "the library does not link:\n{}", String::from_utf8_lossy(&out.stderr));
    std::fs::write(dir.join("host.c"), host).unwrap();
    let out = std::process::Command::new(&clang)
        .current_dir(&dir)
        .arg("--target=x86_64-pc-windows-msvc")
        .arg("-I").arg(&sdk).arg("-I").arg(dir.join("lum"))
        .arg("host.c").arg("-o").arg(dir.join("host.exe"))
        .output()
        .unwrap_or_else(|e| panic!("clang {clang:?}: {e}"));
    assert!(out.status.success(), "the host does not build:\n{}", String::from_utf8_lossy(&out.stderr));
    let ran = std::process::Command::new(dir.join("host.exe")).arg(dir.join("mod.dll")).output().unwrap();
    let lines: Vec<String> = String::from_utf8_lossy(&ran.stdout).lines().map(str::to_string).collect();
    let _ = std::fs::remove_dir_all(&dir);
    Some((ran.status.code().unwrap_or(-1), lines))
}

/// LumaLink's runner as C: luma_tests with a host whose lines it prints; a name of the game reached prints
/// "touched NAME" and ends the process with 3; the option `speed` is "2.5" by default.
const PLAIN_HOST: &str = r#"#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <malloc.h>
#include "lumart.h"
static void say(const char* line) { printf("%s\n", line); }
static void touched(const char* what) { printf("touched %s\n", what); fflush(stdout); ExitProcess(3); }
static void* take(uint64_t size, uint64_t align) { return _aligned_malloc((size_t)size, (size_t)(align < 16 ? 16 : align)); }
static void give(void* p) { _aligned_free(p); }
static int64_t option(const char* key, char* buf, uint64_t size) {
    if (strcmp(key, "speed") != 0) return -1;
    if (buf != 0 && size >= 4) memcpy(buf, "2.5", 4);
    return 3;
}
int main(int argc, char** argv) {
    if (argc < 2) return 2;
    HMODULE dll = LoadLibraryA(argv[1]);
    if (dll == 0) { printf("no library\n"); return 4; }
    typedef int32_t (*Tests)(const LumartTestHost*);
    Tests tests = (Tests)(void*)GetProcAddress(dll, "luma_tests");
    if (tests == 0) { printf("no luma_tests\n"); return 5; }
    LumartTestHost host = { sizeof host, say, touched, take, give, option };
    printf("ran %d\n", (int)tests(&host));
    return 0;
}
"#;

const PROGRAM: &str = "let base = 40

fn count_after_throws(throws: int) -> int {
    if throws > 2 {
        return 2
    }
    return throws
}

struct Point {
    x: int
    y: int
}

test \"two balls at most\" {
    expect count_after_throws(5) == 2
}

test \"sides shown\" {
    expect count_after_throws(1) == 2
    expect base + 2 == 42
    let a = Point { x: 1, y: 2 }
    let b = Point { x: 1, y: 3 }
    expect a == b
    expect \"a{base}\" != \"a41\"
}

test \"a script error ends it\" {
    let l = [1, 2]
    expect l[5] == 1
    expect false
}

test game \"waits a frame\" {
    wait 1 frames
    expect base == 40
}

test game \"at once\" {
    expect base == 41
}
";

#[test]
fn the_mods_own_build_leaves_tests_out() {
    // The runtime's header declares the test part for every build; only a test build's lumart.c defines it.
    let rt = |tests: bool| files(PROGRAM, tests).into_iter().find(|(p, _)| p == "lum/lumart.c").unwrap().1;
    assert!(!rt(false).starts_with("#define LUMART_TESTS") && rt(true).starts_with("#define LUMART_TESTS 1\n"));
    let generated = |tests: bool| -> String { files(PROGRAM, tests).iter().filter(|(p, _)| !p.starts_with("lum/lumart.")).map(|(_, t)| t.as_str()).collect() };
    let c = generated(false);
    assert!(!c.contains("luma_tests") && !c.contains("lm_test_") && !c.contains("lumart_test"), "{c}");
    let c = generated(true);
    assert!(c.contains("LUMA_EXPORT int32_t luma_tests(") && c.contains("lumart_tests_game(lm_game_tests, 2);"));
}

/// Each plain test in written order, its failed expects with both sides, its end, then the count; a script error ends
/// its test (reported, the test an error) and the next runs.
#[test]
fn plain_tests_run_in_order_and_say_each_failure() {
    let Some((code, lines)) = run("plain", PROGRAM, PLAIN_HOST) else { return };
    assert_eq!(code, 0, "{lines:?}");
    let expected = [
        "fact test {\"name\": \"two balls at most\", \"result\": \"pass\", \"failed\": 0}",
        "fact expect {\"test\": \"sides shown\", \"file\": \"main.lum\", \"line\": 20, \"text\": \"count_after_throws(1) == 2\", \"op\": \"==\", \"left\": 1, \"right\": 2}",
        "fact expect {\"test\": \"sides shown\", \"file\": \"main.lum\", \"line\": 24, \"text\": \"a == b\", \"op\": \"==\", \"left\": {\"x\": 1, \"y\": 2}, \"right\": {\"x\": 1, \"y\": 3}}",
        "fact test {\"name\": \"sides shown\", \"result\": \"fail\", \"failed\": 2}",
    ];
    for (i, e) in expected.iter().enumerate() {
        assert_eq!(lines.get(i).map(String::as_str), Some(*e), "{lines:#?}");
    }
    let error = lines.iter().position(|l| l.starts_with("fact error {\"test\": \"a script error ends it\", \"file\": \"main.lum\", \"line\": 30")).unwrap_or_else(|| panic!("{lines:#?}"));
    assert_eq!(lines[error + 1], "fact test {\"name\": \"a script error ends it\", \"result\": \"error\", \"failed\": 0}");
    assert_eq!(lines[error + 2], "fact tests {\"kind\": \"plain\", \"count\": 3, \"passed\": 1}");
    assert_eq!(lines[error + 3], "ran 0");
    assert!(!lines.iter().any(|l| l.contains("waits a frame") || l.contains("at once")), "game tests never run here: {lines:#?}");
}

/// MODQA-023: LumaKit's panels name the asking mod in each "action:" keycap, as the game reads them
/// ("action:<mod id>/<option key>"); its named_keys, taken from the kit's source, run here with no game.
#[test]
fn lumakit_names_the_mod_in_a_panels_action_keys() {
    let kit = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../lumakit/source/ui/panel.lum")).unwrap().replace("\r\n", "\n");
    let start = kit.find("fn named_keys(").expect("kit.ui.panel has named_keys");
    let end = start + kit[start..].find("\n}\n").unwrap() + 3;
    let text = format!(
        "{}\ntest \"named\" {{\n    expect named_keys(\"action:fc_forward\", \"lumakit-dev-toolkit\") == \"action:lumakit-dev-toolkit/fc_forward\"\n    expect named_keys(\"key:w,action:fc_back,mouse:middle\", \"pack+member\") == \"key:w,action:pack+member/fc_back,mouse:middle\"\n}}\n\ntest \"left as written\" {{\n    expect named_keys(\"action:other.mod/warp\", \"me\") == \"action:other.mod/warp\"\n    expect named_keys(\"key:f5\", \"me\") == \"key:f5\"\n    expect named_keys(\"action:warp\", \"\") == \"action:warp\"\n}}\n",
        &kit[start..end]
    );
    let Some((code, lines)) = run("panel-keys", &text, PLAIN_HOST) else { return };
    assert_eq!(code, 0, "{lines:?}");
    assert!(lines.iter().any(|l| l == "fact tests {\"kind\": \"plain\", \"count\": 2, \"passed\": 2}"), "{lines:#?}");
}

/// MODQA-024: a call whose function needs a permission (its header comment names one the header defines) that luma.json
/// does not ask for is a note, S0164, with when the game refuses it; asked for, or outside a mod's build, nothing.
#[test]
fn a_call_that_needs_a_permission_luma_json_lacks_is_noted() {
    if common::sdk().is_none() {
        eprintln!("not run: LUMA_SDK is not set");
        return;
    }
    let text = "use svc.inspect\n\non start {\n    inspect.set_grand_stars(3)\n    inspect.stage_reload()\n}\n";
    let notes = |permissions: Option<&[String]>| -> Vec<(u16, Vec<String>)> {
        let (module, diags) = lumascript::parse_module(text);
        assert!(diags.is_empty(), "{diags:?}");
        let sources = [Source { path: "main".into(), module }, check::std_source()];
        let game = game();
        lumascript::on_compiler_stack(|| {
            let checked = check::check(&sources, &[], ModFacts { permissions, ..ModFacts::of_game(&game) });
            checked
                .diags
                .iter()
                .map(|(_, d)| {
                    let args = d.args.iter().map(|(_, a)| match a {
                        lumascript::diag::Arg::Text(t) => t.clone(),
                        lumascript::diag::Arg::Phrase(p) => p.to_string(),
                        lumascript::diag::Arg::Phrased(p, _) => p.to_string(),
                    });
                    (d.code, args.collect())
                })
                .collect()
        })
        .unwrap()
    };
    let none: Vec<String> = vec!["net.local".into()];
    assert_eq!(
        notes(Some(&none)),
        vec![(lumascript::diag::code::PERMISSION_NOT_ASKED, vec!["inspect.set_grand_stars".to_string(), "inspect.progress".into(), "Script.Why.PermissionOutsideDev".into()])],
        "only the call that needs it"
    );
    assert!(lumascript::diag::is_note(lumascript::diag::code::PERMISSION_NOT_ASKED), "the build goes on");
    let asked: Vec<String> = vec!["inspect.progress".into()];
    assert_eq!(notes(Some(&asked)), vec![]);
    assert_eq!(notes(None), vec![], "outside a mod's build nothing is said");
}

/// MODQA-047: a library's function whose comment names a permission the game defines (LumaKit's
/// progress.set_grand_stars, inspect.progress) is noted at the mod's call as the service's own would be; a word the
/// game does not define as a permission is not.
#[test]
fn a_call_to_a_librarys_function_that_needs_a_permission_luma_json_lacks_is_noted() {
    if common::sdk().is_none() {
        eprintln!("not run: LUMA_SDK is not set");
        return;
    }
    let lumi = "module progress\n// In dev mode, or for a calling mod the player granted the permission inspect.progress; false\n// otherwise.\npub fn set_grand_stars(count: u32) -> bool\n// Needs the permission made.up, which no service defines.\npub fn other() -> bool\npub fn shown() -> u32\n";
    let modules = lumascript::lumi::read(lumi).unwrap_or_else(|e| panic!("{e:?}"));
    let libraries = [check::Library { id: "lumakit".into(), modules, permissions: lumascript::lumi::permissions(lumi) }];
    let text = "use lumakit.progress\n\non start {\n    let a = progress.set_grand_stars(3)\n    let b = progress.other()\n    let c = progress.shown()\n    log \"{a} {b} {c}\"\n}\n";
    let needs = ["lumakit".to_string()];
    let notes = |permissions: Option<&[String]>| -> Vec<(u16, Vec<String>)> {
        let (module, diags) = lumascript::parse_module(text);
        assert!(diags.is_empty(), "{diags:?}");
        let sources = [Source { path: "main".into(), module }, check::std_source()];
        let game = game();
        lumascript::on_compiler_stack(|| {
            let checked = check::check(&sources, &libraries, ModFacts { permissions, needs: &needs, ..ModFacts::of_game(&game) });
            checked
                .diags
                .iter()
                .map(|(_, d)| {
                    let args = d.args.iter().map(|(_, a)| match a {
                        lumascript::diag::Arg::Text(t) => t.clone(),
                        lumascript::diag::Arg::Phrase(p) => p.to_string(),
                        lumascript::diag::Arg::Phrased(p, _) => p.to_string(),
                    });
                    (d.code, args.collect())
                })
                .collect()
        })
        .unwrap()
    };
    let none: Vec<String> = vec!["net.local".into()];
    assert_eq!(
        notes(Some(&none)),
        vec![(lumascript::diag::code::PERMISSION_NOT_ASKED, vec!["lumakit.progress.set_grand_stars".to_string(), "inspect.progress".into(), "Script.Why.PermissionOutsideDev".into()])]
    );
    let asked: Vec<String> = vec!["inspect.progress".into()];
    assert_eq!(notes(Some(&asked)), vec![]);
    assert_eq!(notes(None), vec![], "outside a mod's build nothing is said");
}

/// A plain test that reaches the game stops there, the name said; so does one that reaches a service. An option is
/// its default as the runner gives it.
#[test]
fn a_plain_test_that_reaches_the_game_names_what_it_reached() {
    let text = "test \"dead\" {\n    expect not MR::isPlayerDead()\n}\n";
    let Some((code, lines)) = run("touched", text, PLAIN_HOST) else { return };
    assert_eq!(code, 3, "{lines:?}");
    assert_eq!(lines.last().map(String::as_str), Some("touched MR::isPlayerDead"), "{lines:?}");
    let text = "use svc.time\n\ntest \"time\" {\n    let n = time.monotonic_ns()\n}\n";
    let Some((code, lines)) = run("touched-service", text, PLAIN_HOST) else { return };
    assert_eq!(code, 3, "{lines:?}");
    assert_eq!(lines.last().map(String::as_str), Some("touched time"), "{lines:?}");
}

/// The game as a host is: start (after every `on start`) runs the game tests one after another, the one that waits
/// ending a frame later and starting the next; the count once all have ended.
const GAME_HOST: &str = r#"#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <malloc.h>
#include "luma.h"
#include "luma_time.h"
static void* alloc(const LumaMod* m, uint64_t s, uint64_t al) { (void)m; return _aligned_malloc((size_t)s, (size_t)(al < 16 ? 16 : al)); }
static void release(const LumaMod* m, void* p) { (void)m; if (p != 0) _aligned_free(p); }
static void say(const LumaMod* m, const char* t) { (void)m; printf("%s\n", t); }
static void report(const LumaMod* m, const char* file, uint32_t line, uint32_t code, const char* const* args, uint32_t n) {
    (void)m; (void)args; (void)n; printf("report %s:%u %u\n", file, line, code);
}
static int32_t game_thread(void) { return 1; }
static void zero(void** args, void* result) { (void)args; if (result != 0) *(unsigned char*)result = 0; }
static LumaFunction any = { "any", "", zero, 0 };
static LumaTimeFn frame_fn;
static void* frame_user;
static LumaTimeNow clock_now;
static int32_t on_frame(const LumaMod* m, LumaTimeFn fn, void* user) { (void)m; frame_fn = fn; frame_user = user; return 0; }
static int32_t on_step(const LumaMod* m, LumaTimeFn fn, void* user) { (void)m; (void)fn; (void)user; return 0; }
static int32_t now(const LumaMod* m, LumaTimeNow* out) { (void)m; *out = clock_now; return 0; }
static LumaTimeService time_service;
static const void* service(const LumaMod* m, const char* name, uint32_t major, uint32_t minor) {
    (void)m; (void)major; (void)minor;
    return strcmp(name, LUMA_TIME_NAME) == 0 ? &time_service : 0;
}
static LumaCore core;
int main(int argc, char** argv) {
    if (argc < 2) return 2;
    core.size = sizeof core;
    core.api = LUMA_API;
    core.log = say;
    core.report = report;
    core.service = service;
    core.game_thread = game_thread;
    core.alloc = alloc;
    core.free = release;
    time_service.on_frame = on_frame;
    time_service.on_step = on_step;
    time_service.now = now;
    clock_now.size = sizeof clock_now;
    HMODULE dll = LoadLibraryA(argv[1]);
    if (dll == 0) { printf("no library\n"); return 3; }
    const LumaModInfo* info = (const LumaModInfo*)(void*)GetProcAddress(dll, "luma_mod");
    if (info == 0) { printf("no luma_mod\n"); return 4; }
    const LumaMod* self = (const LumaMod*)(void*)&core;
    for (uint32_t i = 0; i < info->import_count; i++) {
        const LumaImport* r = &info->imports[i];
        if (r->kind == LUMA_IMPORT_FUNCTION) *(const LumaFunction**)r->slot = &any;
        if (r->kind == LUMA_IMPORT_SERVICE) *(const void**)r->slot = service(self, r->name, 1, 0);
    }
    info->begin(&core, self);
    if (info->start(&core, self) != 0) { printf("did not start\n"); return 6; }
    printf("started\n");
    for (int k = 0; k < 3; k++) {
        clock_now.frame++;
        printf("frame %d\n", k);
        if (frame_fn != 0) frame_fn(frame_user, &clock_now);
    }
    info->stop();
    info->finish();
    return 0;
}
"#;

#[test]
fn game_tests_run_one_after_another_from_start() {
    let text = format!("on start {{\n    log \"on start\"\n}}\n\n{PROGRAM}");
    let Some((code, lines)) = run("game", &text, GAME_HOST) else { return };
    assert_eq!(code, 0, "{lines:?}");
    let want = [
        "on start",
        "started",
        "frame 0",
        "fact test {\"name\": \"waits a frame\", \"result\": \"pass\", \"failed\": 0}",
        "fact expect {\"test\": \"at once\", \"file\": \"main.lum\", \"line\": 44, \"text\": \"base == 41\", \"op\": \"==\", \"left\": 40, \"right\": 41}",
        "fact test {\"name\": \"at once\", \"result\": \"fail\", \"failed\": 1}",
        "fact tests {\"kind\": \"game\", \"count\": 2, \"passed\": 1}",
        "frame 1",
        "frame 2",
    ];
    assert_eq!(lines, want, "{lines:#?}");
}

/// A game test still running when the mod stops ends as stopped; the next never starts and the count is never said.
#[test]
fn a_game_test_the_mod_stops_is_said_stopped() {
    let text = "test game \"long\" {\n    wait 100 frames\n}\n\ntest game \"never\" {\n    expect true\n}\n";
    let Some((code, lines)) = run("stopped", text, GAME_HOST) else { return };
    assert_eq!(code, 0, "{lines:?}");
    assert!(lines.contains(&"fact test {\"name\": \"long\", \"result\": \"stopped\", \"failed\": 0}".to_string()), "{lines:#?}");
    assert!(!lines.iter().any(|l| l.contains("never") || l.starts_with("fact tests ")), "{lines:#?}");
}

/// A failed expect shows its value as written: the spaces of a line kept, a string whole with what it holds, a call's
/// arguments, a line break one space, the comment after it left out.
#[test]
fn an_expect_keeps_its_text_as_written() {
    let text = "test \"t\" {\n    expect  pick( 1,2 ) == \"x{base}\"   // why\n    expect [1,\n        2] != []\n}\n";
    let (module, diags) = lumascript::parse_module(text);
    assert!(diags.is_empty(), "{diags:?}");
    let lumascript::ast::ItemKind::Test { body, .. } = &module.items[0].kind else { panic!("{:?}", module.items) };
    let written: Vec<&str> = body
        .stmts
        .iter()
        .filter_map(|s| match &s.kind {
            lumascript::ast::StmtKind::Expect { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(written, ["pick( 1,2 ) == \"x{base}\"", "[1, 2] != []"]);
}


/// M-019: the compiler's run-time checks, compiled and run, not read as text. Each test reaches one check with values
/// that come through a function (nothing folded when compiling): it must end in that script error, at its line, with
/// what it shows; the value at the edge of each must pass. Integer overflow of + - * and negation (S0904), division
/// and remainder by zero (S0905), MIN / -1, a shift count past the width or below zero, `abs` of MIN, a conversion
/// that does not fit and a float that is NaN or out of range (S0908); unsigned and 64-bit too.
#[test]
fn the_run_time_checks_end_a_test_at_their_line_and_the_edges_pass() {
    // (test name, its lines, Some((code, args)) for the error its last line must end in, None for a pass)
    type Case<'a> = (&'a str, &'a [&'a str], Option<(u32, &'a [&'a str])>);
    let cases: &[Case] = &[
        ("add over", &["let a = id(2147483647)", "expect a + 1 == 0"], Some((904, &["i32", "a + 1"]))),
        ("add at the edge", &["expect id(2147483646) + 1 == 2147483647"], None),
        ("sub over", &["let a = id(-2147483647)", "expect a - 2 == 0"], Some((904, &["i32", "a - 2"]))),
        ("mul over", &["let a = id(65536)", "expect a * a == 0"], Some((904, &["i32", "a * a"]))),
        ("mul at the edge", &["let a = id(46340)", "expect a * a == 2147395600"], None),
        ("divide by zero", &["let z = id(0)", "expect 10 / z == 0"], Some((905, &["10 / z"]))),
        ("remainder by zero", &["let z = id(0)", "expect 10 % z == 0"], Some((905, &["10 % z"]))),
        ("min over minus one", &["let m = id(-2147483647) - 1", "let d = id(-1)", "expect m / d == 0"], Some((904, &["i32", "m / d"]))),
        ("min plus one over minus one", &["let m = id(-2147483647)", "expect m / id(-1) == 2147483647"], None),
        ("negate min", &["let m = id(-2147483647) - 1", "expect -m == 0"], Some((904, &["i32", "-m"]))),
        ("shift past the width", &["let n = id(32)", "expect (1 << n) == 0"], Some((904, &["i32", "1 << n"]))),
        ("shift below zero", &["let n = id(-1)", "expect (1 >> n) == 0"], Some((904, &["i32", "1 >> n"]))),
        ("shift at the edge", &["let n = id(31)", "expect (1 << n) == -2147483647 - 1"], None),
        ("abs of min", &["let m = id(-2147483647) - 1", "expect abs(m) == 0"], Some((904, &["i32", "abs(...)"]))),
        ("narrowing", &["expect id(300) as u8 == 44"], Some((908, &["300", "u8"]))),
        ("narrowing at the edge", &["expect id(255) as u8 == 255"], None),
        ("negative to unsigned", &["expect id(-1) as u32 == 1"], Some((908, &["-1", "u32"]))),
        ("unsigned under", &["let u = id(0) as u32", "expect u - 1 == 0"], Some((904, &["u32", "u - 1"]))),
        ("u8 over", &["let b = id(250) as u8", "let c = id(10) as u8", "expect b + c == 4"], Some((904, &["u8", "b + c"]))),
        ("i64 over", &["let w = id(2147483647) as i64", "let v = w * w", "expect v * w == 0"], Some((904, &["i64", "v * w"]))),
        ("float too big", &["expect fl(3000000000.0) as i32 == 0"], Some((908, &["3000000000", "i32"]))),
        ("float NaN", &["let z = fl(0.0)", "expect (z / z) as i32 == 0"], Some((908, &["nan", "i32"]))),
        ("float cut toward zero", &["expect fl(-2.75) as i32 == -2"], None),
    ];
    let mut text = String::from("fn id(x: i32) -> i32 {\n    return x\n}\n\nfn fl(x: f32) -> f32 {\n    return x\n}\n");
    let mut line = text.lines().count() as u32;
    let mut want = Vec::new();
    for (name, body, error) in cases {
        text.push_str(&format!("\ntest \"{name}\" {{\n"));
        line += 2;
        for l in *body {
            text.push_str(&format!("    {l}\n"));
            line += 1;
        }
        text.push_str("}\n");
        line += 1;
        if let Some((code, args)) = error {
            let args: Vec<String> = args.iter().map(|a| format!("\"{a}\"")).collect();
            want.push(format!("fact error {{\"test\": \"{name}\", \"file\": \"main.lum\", \"line\": {}, \"code\": {code}, \"args\": [{}]}}", line - 1, args.join(", ")));
            want.push(format!("fact test {{\"name\": \"{name}\", \"result\": \"error\", \"failed\": 0}}"));
        } else {
            want.push(format!("fact test {{\"name\": \"{name}\", \"result\": \"pass\", \"failed\": 0}}"));
        }
    }
    let passes = cases.iter().filter(|c| c.2.is_none()).count();
    want.push(format!("fact tests {{\"kind\": \"plain\", \"count\": {}, \"passed\": {passes}}}", cases.len()));
    want.push("ran 0".into());
    let Some((code, lines)) = run("checks", &text, PLAIN_HOST) else { return };
    assert_eq!(code, 0, "{lines:#?}");
    for (i, w) in want.iter().enumerate() {
        assert_eq!(lines.get(i), Some(w), "line {i} of:\n{lines:#?}\nfor:\n{text}");
    }
    assert_eq!(lines.len(), want.len(), "{lines:#?}");
}

/// A `var self` function calls another `var self` function on `self` (the same value, changed in place, not a copy),
/// and `x == y` holds the same either way round when one side is `T?` and the other `T`: text, a number, a struct.
/// Compiled and run (Agent E, building LumaKit: `self.add(...)` was S0064, `text == text?` S0800).
#[test]
fn var_self_calls_var_self_and_an_optional_compares_either_way_round() {
    let text = "struct Bag {
    n: i32
    fn add(var self, k: i32) {
        self.n = self.n + k
    }
    fn twice(var self, k: i32) {
        self.add(k)
        self.add(k)
    }
}

struct P {
    x: i32
}

fn some_text(t: text) -> text? {
    return t
}

fn no_text() -> text? {
    return none
}

fn some_number(n: i32) -> i32? {
    return n
}

fn some_p(x: i32) -> P? {
    return P { x: x }
}

test \"var self in var self\" {
    var b = Bag { n: 1 }
    b.twice(2)
    expect b.n == 5
}

test \"text either way\" {
    let m = \"Greeting\"
    let id = some_text(\"Greeting\")
    let other = some_text(\"Other\")
    let gone = no_text()
    expect m == id
    expect id == m
    expect m != other
    expect other != m
    expect m != gone
    expect gone != m
    expect not (m == gone)
}

test \"numbers and structs either way\" {
    let a = 3
    let b = some_number(3)
    let c = some_number(4)
    expect a == b
    expect b == a
    expect a != c
    expect c != a
    let p = P { x: 1 }
    expect p == some_p(1)
    expect some_p(1) == p
    expect p != some_p(2)
}
";
    let Some((code, lines)) = run("either-way", text, PLAIN_HOST) else { return };
    assert_eq!(code, 0, "{lines:#?}");
    assert_eq!(
        lines,
        [
            "fact test {\"name\": \"var self in var self\", \"result\": \"pass\", \"failed\": 0}",
            "fact test {\"name\": \"text either way\", \"result\": \"pass\", \"failed\": 0}",
            "fact test {\"name\": \"numbers and structs either way\", \"result\": \"pass\", \"failed\": 0}",
            "fact tests {\"kind\": \"plain\", \"count\": 3, \"passed\": 3}",
            "ran 0",
        ]
    );
}
