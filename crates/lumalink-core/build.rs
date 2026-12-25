// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Compiles LumaLink's own lines from `text/LumaLinkText.tsv` (id, then the game's 14 languages, the layout of
//! Nebula's `localization/NebulaText.tsv`) into the library. The build fails when a row lacks a language (EuEnglish may
//! be empty: it is then UsEnglish's), when an id is there twice, or when a language's placeholders differ from
//! UsEnglish's. That every id the code says has a row, and every row is said, is the test `text::tests`.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

const LANGUAGES: [&str; 14] = [
    "UsEnglish", "EuEnglish", "UsFrench", "EuFrench", "UsSpanish", "EuSpanish", "EuGerman", "EuItalian", "EuDutch",
    "UsPortuguese", "JpJapanese", "KrKorean", "CnSimpChinese", "TwTradChinese",
];

fn placeholders(text: &str) -> BTreeSet<&str> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        match rest[open..].find('}') {
            Some(close) => {
                out.insert(&rest[open + 1..open + close]);
                rest = &rest[open + close + 1..];
            }
            None => break,
        }
    }
    out
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let tsv = manifest.join("text/LumaLinkText.tsv");
    println!("cargo:rerun-if-changed={}", tsv.display());
    let text = std::fs::read_to_string(&tsv).unwrap_or_else(|e| panic!("{}: {e}", tsv.display()));
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or("").split('\t').collect();
    if header.len() != 15 || header[0] != "id" || header[1..] != LANGUAGES {
        panic!("{}: the header is not id and the 14 languages in order", tsv.display());
    }
    let mut rows: Vec<(String, Vec<String>)> = Vec::new();
    let mut errors = Vec::new();
    for (number, line) in lines.enumerate() {
        let at = number + 2;
        let cells: Vec<&str> = line.split('\t').collect();
        let id = cells[0];
        if !id.starts_with("LumaLink.") {
            errors.push(format!("line {at}: {id:?} does not start with LumaLink."));
            continue;
        }
        if cells.len() != 15 {
            errors.push(format!("line {at}: {id} has {} cells, not 15", cells.len()));
            continue;
        }
        if rows.iter().any(|(other, _)| other == id) {
            errors.push(format!("line {at}: {id} is there twice"));
        }
        let english = placeholders(cells[1]);
        for (i, lang) in LANGUAGES.iter().enumerate() {
            let cell = cells[i + 1];
            if cell.is_empty() && *lang != "EuEnglish" {
                errors.push(format!("line {at}: {id} has no {lang} text"));
            } else if !cell.is_empty() && placeholders(cell) != english {
                errors.push(format!("line {at}: {id}: {lang}'s placeholders differ from UsEnglish's"));
            }
        }
        let texts = cells[1..].iter().map(|c| if c.is_empty() { cells[1].to_string() } else { c.to_string() }).collect();
        rows.push((id.to_string(), texts));
    }
    if !errors.is_empty() {
        panic!("{}:\n{}", tsv.display(), errors.join("\n"));
    }
    rows.sort();
    let mut out = String::from("pub(crate) static TEXT: &[(&str, [&str; 14])] = &[\n");
    for (id, texts) in &rows {
        let _ = write!(out, "    ({id:?}, [");
        for t in texts {
            let _ = write!(out, "{t:?}, ");
        }
        out.push_str("]),\n");
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("lumalink_text.rs");
    std::fs::write(dest, out).unwrap();
    release(&manifest);
    templates(&manifest);
}

/// The project templates (`templates/<name>/`, src/templates.rs) built in: every file of each, in path order.
fn templates(manifest: &std::path::Path) {
    let root = manifest.join("templates");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files: Vec<(String, String, PathBuf)> = vec![];
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        println!("cargo:rerun-if-changed={}", dir.display());
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            println!("cargo:rerun-if-changed={}", path.display());
            let rel: Vec<String> = path.strip_prefix(&root).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            files.push((rel[0].clone(), rel[1..].join("/"), path));
        }
    }
    files.sort();
    let mut out = String::from("static FILES: &[(&str, &str, &[u8])] = &[\n");
    for (template, path, full) in &files {
        let _ = writeln!(out, "    ({template:?}, {path:?}, include_bytes!({:?})),", full.display().to_string());
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("templates.rs");
    std::fs::write(dest, out).unwrap();
}

/// The Nebula release of the tree LumaLink links (`project(Nebula VERSION x.y.z` in nebula/CMakeLists.txt): the
/// release its validator, cooker and own target are, never a number kept by hand.
fn release(manifest: &std::path::Path) {
    let cmake = manifest.join("../../nebula/CMakeLists.txt");
    println!("cargo:rerun-if-changed={}", cmake.display());
    let text = std::fs::read_to_string(&cmake).unwrap_or_else(|e| panic!("{}: {e}", cmake.display()));
    let at = text.find("project(Nebula VERSION ").unwrap_or_else(|| panic!("{}: no project(Nebula VERSION", cmake.display()));
    let rest = &text[at + "project(Nebula VERSION ".len()..];
    let version: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    if version.split('.').count() != 3 || version.split('.').any(|p| p.is_empty()) {
        panic!("{}: the Nebula release {version:?} is not major.minor.patch", cmake.display());
    }
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("nebula_release.rs");
    std::fs::write(dest, format!("/// The Nebula release of the linked tree.
pub const RELEASE: &str = {version:?};
")).unwrap();
}
