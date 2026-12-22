// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Project templates (`lumalink new --template <name>`): nine starters, each a folder under `templates/` built into
//! LumaLink. A template's `template.json` says what it adds to luma.json (`luma`), which folders it makes empty
//! (`folders`), which files LumaLink makes from numbers (`made`: a texture, a music loop), whether its id must be one
//! word (`word_id`, a library's: other mods write it in `use <id>.<module>`), and whether it is a modpack (`pack`).
//! Its other files are copied with `{{id}}`, `{{name}}`, `{{author}}`, `{{camel}}` (the id in CamelCase) and
//! `{{stage}}` (`<camel>Galaxy`) filled in, in their paths and in its .json and .lum files.

use crate::say;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

// static FILES: &[(&str, &str, &[u8])]: each template's files (its name, the path in it, the bytes).
include!(concat!(env!("OUT_DIR"), "/templates.rs"));

/// The templates, in the order they are listed.
pub const NAMES: [&str; 9] = ["blank", "texture-pack", "music-pack", "gameplay-script", "custom-actor", "custom-galaxy", "hud-overlay", "library", "modpack"];
pub const DEFAULT: &str = "blank";
/// The file in a template that describes it (never copied).
const SPEC: &str = "template.json";

/// What a template's template.json says.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    /// One line on it, in English (the person's language is [`about`]).
    pub about: String,
    #[serde(default)]
    pub luma: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub folders: Vec<String>,
    #[serde(default)]
    pub made: BTreeMap<String, String>,
    #[serde(default)]
    pub word_id: bool,
    #[serde(default)]
    pub pack: bool,
}

/// A template's spec; an error for a name that is none.
pub fn spec(name: &str) -> Result<Spec> {
    let Some((_, _, bytes)) = FILES.iter().find(|(t, path, _)| *t == name && *path == SPEC) else {
        bail!(say!("LumaLink.Template.Unknown", template = name, list = NAMES.join(", ")));
    };
    serde_json::from_slice(bytes).with_context(|| format!("{name}/{SPEC}"))
}

/// One line on a template, in the person's language.
pub fn about(name: &str) -> String {
    match name {
        "blank" => say!("LumaLink.Template.blank"),
        "texture-pack" => say!("LumaLink.Template.texture-pack"),
        "music-pack" => say!("LumaLink.Template.music-pack"),
        "gameplay-script" => say!("LumaLink.Template.gameplay-script"),
        "custom-actor" => say!("LumaLink.Template.custom-actor"),
        "custom-galaxy" => say!("LumaLink.Template.custom-galaxy"),
        "hud-overlay" => say!("LumaLink.Template.hud-overlay"),
        "library" => say!("LumaLink.Template.library"),
        "modpack" => say!("LumaLink.Template.modpack"),
        _ => String::new(),
    }
}

/// An id a library can have: a lower-case letter, then lower-case letters and digits (a word in `use <id>.<module>`).
pub fn word_id_ok(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_lowercase()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// What a new mod's files are filled in with.
pub struct Fill<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub author: &'a str,
}

impl Fill<'_> {
    /// The id in CamelCase: each part between `-` and `.` with its first letter in upper case (`moon-jump` is
    /// `MoonJump`): a name the game's tables and messages take.
    pub fn camel(&self) -> String {
        self.id
            .split(['-', '.'])
            .filter(|p| !p.is_empty())
            .map(|p| {
                let mut c = p.chars();
                c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
            })
            .collect()
    }

    /// `text` with the placeholders filled in; `escape` makes the mod's name and author safe where they land.
    fn apply(&self, text: &str, escape: fn(&str) -> String) -> String {
        let camel = self.camel();
        text.replace("{{id}}", self.id)
            .replace("{{name}}", &escape(self.name))
            .replace("{{author}}", &escape(self.author))
            .replace("{{stage}}", &format!("{camel}Galaxy"))
            .replace("{{camel}}", &camel)
    }
}

/// Inside a JSON string.
fn in_json(text: &str) -> String {
    let quoted = serde_json::to_string(text).expect("text is JSON");
    quoted[1..quoted.len() - 1].to_string()
}

/// Inside a LumaScript text or comment: no quote, backslash or brace (which would start a value), no line break.
fn in_script(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '"' | '\\' | '{' | '}' | '\n' | '\r')).collect()
}

fn as_is(text: &str) -> String {
    text.to_string()
}

/// The template's files written into `folder` (made when missing), luma.json aside (`jobs::new_from` writes it): its
/// folders, its files filled in, and the files it makes. The paths written, in the folder.
pub fn write(name: &str, folder: &Path, fill: &Fill) -> Result<Vec<String>> {
    let spec = spec(name)?;
    let mut written = vec![];
    for f in &spec.folders {
        let path = folder.join(fill.apply(f, as_is));
        std::fs::create_dir_all(&path).with_context(|| path.display().to_string())?;
    }
    for (_, path, bytes) in FILES.iter().filter(|(t, path, _)| *t == name && *path != SPEC) {
        let to = fill.apply(path, as_is);
        let data = match Path::new(path).extension().and_then(|e| e.to_str()) {
            Some("json") => fill.apply(std::str::from_utf8(bytes).context("UTF-8")?, in_json).into_bytes(),
            Some("lum") => fill.apply(std::str::from_utf8(bytes).context("UTF-8")?, in_script).into_bytes(),
            _ => bytes.to_vec(),
        };
        put(folder, &to, &data)?;
        written.push(to);
    }
    for (path, kind) in &spec.made {
        let to = fill.apply(path, as_is);
        let data = match kind.as_str() {
            "png-coin" => png_coin(),
            "wav-loop" => wav_loop(),
            other => bail!("{name}/{SPEC}: no file is made as {other}"),
        };
        put(folder, &to, &data)?;
        written.push(to);
    }
    written.sort();
    Ok(written)
}

fn put(folder: &Path, path: &str, data: &[u8]) -> Result<()> {
    let to = folder.join(path);
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).with_context(|| parent.display().to_string())?;
    }
    std::fs::write(&to, data).with_context(|| to.display().to_string())
}

/// A 64 x 64 gold coin face: a disc lit from the top left, with a rim, on transparent corners.
pub fn png_coin() -> Vec<u8> {
    const SIZE: u32 = 64;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    let c = (SIZE as f32 - 1.0) / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (dx, dy) = ((x as f32 - c) / c, (y as f32 - c) / c);
            let r = (dx * dx + dy * dy).sqrt();
            let light = (1.0 - 0.35 * (dx + dy)).clamp(0.4, 1.3);
            let rim = if r > 0.82 { 0.75 } else { 1.0 };
            let shade = |v: f32| (v * light * rim).clamp(0.0, 255.0) as u8;
            let alpha = if r <= 1.0 { 255 } else { 0 };
            rgba.extend_from_slice(&[shade(235.0), shade(180.0), shade(40.0), alpha]);
        }
    }
    png(SIZE, SIZE, &rgba)
}

/// RGBA 8-bit as a PNG.
fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks(row) {
        raw.push(0); // no filter
        raw.extend_from_slice(line);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = vec![];
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA, deflate, adaptive filters, no interlace
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 9));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc = crc32fast::Hasher::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.finalize().to_be_bytes());
}

/// Eight seconds of a soft A-major chord that swells twice, 22,050 Hz, mono, 16-bit: every tone and the swell finish
/// whole cycles in the eight seconds, so it loops without a click.
pub fn wav_loop() -> Vec<u8> {
    const RATE: u32 = 22_050;
    const SECONDS: u32 = 8;
    let count = RATE * SECONDS;
    let mut samples = Vec::with_capacity(count as usize * 2);
    for i in 0..count {
        let t = i as f32 / RATE as f32;
        let tau = std::f32::consts::TAU;
        let swell = 0.75 + 0.25 * (tau * 0.25 * t).sin();
        let chord = [(220.0, 1.0), (277.5, 0.7), (330.0, 0.6), (440.0, 0.25)].iter().map(|(f, a)| a * (tau * f * t).sin()).sum::<f32>();
        let v = (chord / 2.55 * 0.3 * swell * i16::MAX as f32) as i16;
        samples.extend_from_slice(&v.to_le_bytes());
    }
    let mut out = Vec::with_capacity(44 + samples.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    out.extend_from_slice(&samples);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_is_there_and_described() {
        for name in NAMES {
            let spec = spec(name).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!spec.about.is_empty(), "{name}");
            assert!(!about(name).is_empty(), "{name}: no line in the person's language");
            // Every template but the modpack has a smoke test.
            assert_eq!(FILES.iter().any(|(t, p, _)| *t == name && p.ends_with("/test.json")), !spec.pack, "{name}");
        }
        assert!(spec("nothing").is_err());
        let listed: std::collections::BTreeSet<&str> = FILES.iter().map(|(t, _, _)| *t).collect();
        assert_eq!(listed, NAMES.into_iter().collect(), "a template folder that is not listed, or one listed that is not there");
    }

    #[test]
    fn placeholders_are_filled_and_made_safe() {
        let fill = Fill { id: "moon-jump.extra", name: "Moon \"Jump\" {x}", author: "Me" };
        assert_eq!(fill.camel(), "MoonJumpExtra");
        assert_eq!(fill.apply("{{stage}} {{camel}} {{id}}", as_is), "MoonJumpExtraGalaxy MoonJumpExtra moon-jump.extra");
        let json = fill.apply(r#"{"name": "{{name}}"}"#, in_json);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&json).unwrap()["name"], "Moon \"Jump\" {x}");
        assert_eq!(fill.apply(r#"log "{{name}}""#, in_script), r#"log "Moon Jump x""#);
        assert!(word_id_ok("mytools") && word_id_ok("kit2"));
        assert!(!word_id_ok("my-tools") && !word_id_ok("my.tools") && !word_id_ok("2kit"));
    }

    /// Each template makes a mod (or, for the modpack, a member) that the game's own validator passes, with the
    /// placeholders gone; a library's id must be one word.
    #[test]
    fn every_template_makes_a_mod_the_validator_passes() {
        let dir = tempfile::tempdir().unwrap();
        for name in NAMES {
            let id = if name == "library" { "mytools".to_string() } else { format!("my-{name}") };
            let folder = dir.path().join(&id);
            let made = crate::jobs::new_from(&folder, name, &id, "My \"Mod\"", "One line.", &["Tester".into()]).unwrap();
            assert!(matches!(made, crate::jobs::NewMod::Made(_)), "{name}: refused");
            let fill = Fill { id: &id, name: "", author: "" };
            for path in spec(name).unwrap().made.keys() {
                assert!(folder.join(fill.apply(path, as_is)).is_file(), "{name}: {path} not made");
            }
            let checked = if spec(name).unwrap().pack { folder.join("members").join(format!("{id}-textures")) } else { folder.clone() };
            let report = crate::jobs::validate(&checked, &crate::jobs::Inputs::none()).unwrap();
            assert!(report.passed(), "{name}: {:?}", report.findings);
            for entry in walkdir::WalkDir::new(&folder).into_iter().flatten().filter(|e| e.file_type().is_file()) {
                let shown = entry.path().display().to_string();
                assert!(!shown.contains("{{"), "{name}: {shown}");
                if let Ok(text) = std::fs::read_to_string(entry.path()) {
                    assert!(!text.contains("{{"), "{name}: {shown} keeps a placeholder");
                }
            }
        }
        let made = crate::jobs::new_from(&dir.path().join("x"), "library", "my-tools", "X", "One line.", &["Tester".into()]);
        assert!(made.is_err(), "a library id of two words");
        assert!(!dir.path().join("x").exists());
    }

    #[test]
    fn the_made_files_are_whole() {
        let png = png_coin();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 64);
        assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]), "IEND with its CRC");
        let wav = wav_loop();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 22_050 * 8 * 2);
        // It loops without a click: the last sample leads into the first.
        let sample = |i: usize| i16::from_le_bytes([wav[44 + i * 2], wav[45 + i * 2]]) as i32;
        let last = 22_050 * 8 - 1;
        assert!((sample(last) - sample(0)).abs() < 2_000, "{} then {}", sample(last), sample(0));
    }
}
