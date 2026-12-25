// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Text a modder is in the middle of writing, or any bytes at all: the compiler reads, checks, writes and formats it
//! without a panic and in time in step with its size (M13). Every program of the corpus and a few that build, each
//! cut short at many places and with a character taken out at many places; then text made to be hard.

use lumascript::check::{self, ModFacts, Source};
use lumascript::emit;
use lumascript::game::Game;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

/// Programs that build with no game: the writer runs on them and their damaged forms.
const BUILDS: &[&str] = &[
    "struct P {\n    x: i32\n    y: i32 = 2\n}\n\nenum E { A, B(n: i32), C { t: text } }\n\nfn f(p: P, e: E) -> i32 {\n    match e {\n        E.A => return p.x\n        E.B(n) => return n + p.y\n        E.C { t } => return t.len()\n    }\n}\n\non start {\n    let l = [1, 2, 3]\n    var m: map<text, i32> = {}\n    m[\"a\"] = f(P { x: 1 }, E.B(2))\n    for i in l {\n        log \"i {i} {m[\"a\"]}\"\n    }\n    let s = \"x{l[0] * 2}y{m[\"a\"]}z\"\n    log s\n}\n",
    "pub struct Speed {\n    a: f32\n    speed: f32 = 1.5\n}\n\npub fn take(s: Speed) -> f32 {\n    return s.a + s.speed\n}\n\nfn id(x: i32) -> i32 {\n    return x\n}\n\ntest \"t\" {\n    expect id(2) as u8 == 2\n    expect \"a{id(1)}\" != \"b\"\n}\n",
];

/// Each step of reading and writing, on `text` as module `main`: no panic, said as the step that panicked.
fn all_steps(text: &str, game: &Game) -> Result<bool, String> {
    let text = text.to_string();
    let game = game.clone();
    let run = move || -> Result<bool, String> {
        let step = |name: &str, f: &mut dyn FnMut()| catch_unwind(AssertUnwindSafe(f)).map_err(|p| {
            let why = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            format!("{name}: {why}")
        });
        let mut parsed = None;
        step("parse", &mut || parsed = Some(lumascript::parse_module(&text)))?;
        step("parse_statements", &mut || drop(lumascript::parse_statements(&text)))?;
        step("parse_interface", &mut || drop(lumascript::parse_interface(&text)))?;
        step("format", &mut || drop(lumascript::fmt::format(&text)))?;
        let (module, d) = parsed.unwrap();
        let parsed_clean = d.is_empty();
        let sources = [Source { path: "main".into(), module }, check::std_source()];
        let mut checked = None;
        step("check", &mut || checked = Some(check::check(&sources, &[], ModFacts::of_game(&game))))?;
        let checked = checked.unwrap();
        let clean = parsed_clean && checked.diags.iter().all(|(_, d)| lumascript::diag::is_note(d.code));
        if clean {
            step("emit", &mut || drop(emit::emit_with("broken", "1.0.0", &sources, std::slice::from_ref(&text), &[], &checked, &game)))?;
        }
        Ok(clean)
    };
    lumascript::on_compiler_stack(run).map_err(|d| format!("no thread: {d:?}"))?
}

/// Cut points and taken-out points: `n` places spread over the text, on character boundaries.
fn places(text: &str, n: usize) -> Vec<usize> {
    let bounds: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
    let step = (bounds.len() / n).max(1);
    bounds.iter().step_by(step).copied().collect()
}

fn corpus() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/programs");
    let mut out: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "lum"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&p).unwrap()))
        .collect();
    out.sort();
    for (i, b) in BUILDS.iter().enumerate() {
        out.push((format!("builds-{i}"), b.to_string()));
    }
    out
}

/// The writer runs on the damaged forms of these only if each builds whole.
#[test]
fn the_programs_that_build_do() {
    let game = Game::default();
    for b in BUILDS {
        let b = b.to_string();
        let game = game.clone();
        let errors = lumascript::on_compiler_stack(move || {
            let (module, mut d) = lumascript::parse_module(&b);
            let sources = [Source { path: "main".into(), module }, check::std_source()];
            let checked = check::check(&sources, &[], ModFacts::of_game(&game));
            d.extend(checked.diags.iter().map(|(_, d)| d.clone()).filter(|d| !lumascript::diag::is_note(d.code)));
            if d.is_empty() {
                if let Err(e) = emit::emit_with("broken", "1.0.0", &sources, std::slice::from_ref(&b), &[], &checked, &game) {
                    d.extend(e.into_iter().map(|(_, d)| d));
                }
            }
            d
        })
        .unwrap();
        assert!(errors.is_empty(), "{errors:?}");
    }
}

#[test]
fn text_cut_short_or_missing_a_character_never_panics() {
    let game = Game::default();
    let mut failures = Vec::new();
    let mut runs = 0usize;
    let mut written = 0usize;
    for (name, text) in corpus() {
        let builds = name.starts_with("builds-");
        let n = if builds { 120 } else { 30 };
        for at in places(&text, n) {
            let cut = &text[..at];
            let mut gone = text.clone();
            if let Some(c) = text[at..].chars().next() {
                gone.replace_range(at..at + c.len_utf8(), "");
            }
            for (how, variant) in [("cut", cut.to_string()), ("gone", gone)] {
                runs += 1;
                match all_steps(&variant, &game) {
                    Ok(clean) => written += usize::from(clean),
                    Err(why) => failures.push(format!("{name} {how} at byte {at}: {why}")),
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} of {runs}:\n{}", failures.len(), failures.join("\n"));
    // Some damaged forms still build (a default's value gone, a line cut at its end): the writer ran on them.
    assert!(written >= 20, "the writer ran on {written} of {runs}");
}

/// Text made to be hard: deep nesting past the limit, long lines, many items, unclosed strings and interpolations,
/// characters outside ASCII and control characters. Each is read in time in step with its size.
#[test]
fn hard_text_never_panics_and_ends_in_time() {
    let game = Game::default();
    let cases: Vec<(&str, String)> = vec![
        ("brackets", format!("on start {{\n    let x = {}1{}\n}}\n", "(".repeat(100_000), ")".repeat(100_000))),
        ("open brackets", format!("on start {{\n    let x = {}\n}}\n", "(".repeat(100_000))),
        ("blocks", format!("on start {{\n{}{}}}\n", "if true {\n".repeat(20_000), "}\n".repeat(20_000))),
        ("unary", format!("on start {{\n    let x = {}1\n}}\n", "-".repeat(100_000))),
        ("not", format!("on start {{\n    let x = {}true\n}}\n", "not ".repeat(50_000))),
        ("chain", format!("on start {{\n    let x = 1{}\n}}\n", " + 1".repeat(100_000))),
        ("calls", format!("on start {{\n    let x = f{}\n}}\n", "()".repeat(50_000))),
        ("fields", format!("on start {{\n    let x = a{}\n}}\n", ".b".repeat(50_000))),
        ("indexes", format!("on start {{\n    let x = a{}\n}}\n", "[0]".repeat(50_000))),
        ("types", format!("fn f(x: {}i32{}) {{\n}}\n", "list<".repeat(20_000), ">".repeat(20_000))),
        ("optional types", format!("fn f(x: i32{}) {{\n}}\n", "?".repeat(50_000))),
        ("interpolation", format!("on start {{\n    log \"{}\"\n}}\n", "{\"".repeat(20_000))),
        ("interpolation deep", format!("on start {{\n    log {}1{}\n}}\n", "\"{".repeat(20_000), "}\"".repeat(20_000))),
        ("unclosed string", format!("on start {{\n    log \"{}\n}}\n", "a".repeat(200_000))),
        ("unclosed brace in text", "on start {\n    log \"{\n}\n".to_string()),
        ("long line", format!("on start {{\n    let x = {}\n}}\n", "a".repeat(1_000_000))),
        ("long number", format!("on start {{\n    let x = {}\n}}\n", "9".repeat(100_000))),
        ("long float", format!("on start {{\n    let x = 1.{}e999999999999\n}}\n", "9".repeat(10_000))),
        ("many fns", (0..20_000).map(|i| format!("fn f{i}() {{\n}}\n")).collect()),
        ("many lets", format!("on start {{\n{}}}\n", (0..20_000).map(|i| format!("    let a{i} = {i}\n")).collect::<String>())),
        ("many cases", format!("enum E {{ {} }}\n", (0..20_000).map(|i| format!("C{i}")).collect::<Vec<_>>().join(", "))),
        ("many fields", format!("struct S {{\n{}}}\n", (0..20_000).map(|i| format!("    f{i}: i32\n")).collect::<String>())),
        ("list literal", format!("on start {{\n    let x = [{}]\n}}\n", vec!["1"; 100_000].join(", "))),
        ("nested lists", format!("on start {{\n    let x = {}{}\n}}\n", "[".repeat(50_000), "]".repeat(50_000))),
        ("not ascii", "on start {\n    let é = \"日本語 🎮\"\n    log \"{é}\u{200b}\"\n}\n".repeat(1_000)),
        ("controls", (0u8..32).map(|b| b as char).collect::<String>().repeat(1_000)),
        ("nul", "on start {\n    log \"a\0b\"\n}\n\0".to_string()),
        ("lone cr", "on start {\r    let x = 1\r}\r".repeat(1_000)),
        ("tabs", "\ton start {\n\t\tlet x = 1\n\t}\n".repeat(1_000)),
        ("bom", "\u{feff}on start {\n}\n".to_string()),
        ("lone operators", "+-*/%<<>>&|^!~=<>?:.,;@#$`\\".repeat(5_000)),
        ("keywords", "fn struct enum class on hook test let var if else for while match return pub use ".repeat(5_000)),
        ("comment open", format!("/*{}", "a".repeat(100_000))),
        ("comments nested", format!("{}{}", "/*".repeat(50_000), "*/".repeat(50_000))),
        ("generic angle", format!("fn f() -> map<{}> {{\n}}\n", "map<i32, ".repeat(20_000))),
        ("match arms", format!("fn f(x: i32) -> i32 {{\n    match x {{\n{}        _ => return 0\n    }}\n}}\n", (0..20_000).map(|i| format!("        {i} => return {i}\n")).collect::<String>())),
    ];
    let mut failures = Vec::new();
    for (name, text) in cases {
        let start = Instant::now();
        let r = all_steps(&text, &game);
        let took = start.elapsed();
        if let Err(why) = r {
            failures.push(format!("{name}: {why}"));
        } else if took > Duration::from_secs(20) {
            failures.push(format!("{name}: {:.1} s for {} bytes", took.as_secs_f64(), text.len()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
