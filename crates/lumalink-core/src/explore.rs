// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! The player's game as the window's explorer shows it: each kind of thing in it by the name a mod uses, with what it
//! is, so nobody has to know the disc's paths. Read from the imported game (its store), in the player's language where
//! the game has one.

use crate::inspect::{self, ColumnNames};
use crate::say;
use anyhow::Result;
use std::collections::BTreeMap;
use std::path::Path;

/// What the explorer lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Galaxies,
    Tables,
    Models,
    Messages,
    Sounds,
    Files,
    /// What a mod can call: LumaCore's services and LumaKit's modules. Read from the SDK and LumaKit, not the game.
    Functions,
}

impl Kind {
    pub const ALL: [Kind; 7] = [Kind::Galaxies, Kind::Tables, Kind::Models, Kind::Messages, Kind::Sounds, Kind::Files, Kind::Functions];

    /// Its name on the explorer's tab.
    pub fn word(self) -> String {
        match self {
            Kind::Galaxies => say!("LumaLink.Explore.Galaxies"),
            Kind::Tables => say!("LumaLink.Explore.Tables"),
            Kind::Models => say!("LumaLink.Explore.Models"),
            Kind::Messages => say!("LumaLink.Explore.Messages"),
            Kind::Sounds => say!("LumaLink.Explore.Sounds"),
            Kind::Files => say!("LumaLink.Explore.Files"),
            Kind::Functions => say!("LumaLink.Explore.Functions"),
        }
    }
}

/// One thing in the game.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The name a mod uses for it: what Copy copies.
    pub name: String,
    /// What it is, in a few words.
    pub detail: String,
    /// More about it, a line each, shown when it is chosen.
    pub more: Vec<String>,
    /// A table's game path: a mod can patch it (`lumalink add patch`).
    pub table: Option<String>,
    /// A service's functions or a LumaKit module's declarations: each as a mod writes it, and what it does.
    pub entries: Vec<(String, String)>,
    /// A music track's name: it can be played ([`music_wav`]).
    pub music: Option<String>,
}

/// Whether every word of `search` (any case) is in `text`; an empty search is in everything.
fn has_words(text: &str, search: &str) -> bool {
    let text = text.to_lowercase();
    search.split_whitespace().all(|w| text.contains(&w.to_lowercase()))
}

impl Item {
    fn new(name: impl Into<String>, detail: impl Into<String>) -> Item {
        Item { name: name.into(), detail: detail.into(), more: Vec::new(), table: None, entries: Vec::new(), music: None }
    }

    /// Whether `search` (any case; every word of it) is in its name, its detail, its lines, or one of its entries.
    pub fn matches(&self, search: &str) -> bool {
        has_words(&format!("{}\n{}\n{}", self.name, self.detail, self.more.join("\n")), search)
            || self.entries.iter().any(|(said, does)| has_words(&format!("{said}\n{does}"), search))
    }

    /// The entries to show for `search`: all of them when it is in the name or the detail (or empty), else those it
    /// is in, so a search for a function shows that function under its service.
    pub fn entries_for(&self, search: &str) -> Vec<&(String, String)> {
        let whole = has_words(&format!("{}\n{}", self.name, self.detail), search);
        self.entries.iter().filter(|(said, does)| whole || has_words(&format!("{said}\n{does}"), search)).collect()
    }
}

/// The game's language folder whose messages are shown: `wanted` (a language folder, as the window's language is), then
/// the other release of that language, then English, then any the game has.
pub fn message_language(store: &Path, wanted: &str) -> Option<String> {
    let has = |language: &str| inspect::list_messages(store, language).is_ok();
    let same_language = |l: &str| l.len() > 2 && wanted.len() > 2 && l[2..] == wanted[2..];
    let order = std::iter::once(wanted)
        .chain(luma_validate::LANGUAGES.iter().copied().filter(|l| *l != wanted && same_language(l)))
        .chain(["UsEnglish", "EuEnglish"])
        .chain(luma_validate::LANGUAGES.iter().copied());
    let mut tried = Vec::new();
    for language in order {
        if tried.contains(&language) {
            continue;
        }
        tried.push(language);
        if has(language) {
            return Some(language.to_string());
        }
    }
    None
}

/// Every item of `kind` in the game at `store`. `names` names table columns; `language` is the game's language folder
/// for messages and galaxies ([`message_language`]).
pub fn items(kind: Kind, store: &Path, names: &ColumnNames, language: Option<&str>) -> Result<Vec<Item>> {
    Ok(match kind {
        Kind::Galaxies => galaxies(&messages(store, language)?),
        Kind::Tables => inspect::list_tables(store, None, names)?
            .into_iter()
            .map(|t| {
                let mut item = Item::new(t.path.clone(), say!("LumaLink.Explore.TableRows", rows = t.rows, columns = t.columns.len()));
                item.more = t.columns.iter().map(|(name, kind)| format!("{name}: {kind}")).collect();
                item.more.insert(0, say!("LumaLink.Explore.TableKey", key = crate::add::empty_patch(&t.path).1));
                item.table = Some(t.path);
                item
            })
            .collect(),
        Kind::Models => inspect::list_models(store, None)?
            .iter()
            .map(|m| {
                let lines = inspect::model_lines(m, true);
                // The first line is the model's path and what it has; the name already says the path.
                let first = lines.first().map(|l| l.strip_prefix(&format!("{}: ", m.path)).unwrap_or(l).to_string()).unwrap_or_default();
                let mut item = Item::new(m.path.clone(), first);
                item.more = lines.into_iter().skip(1).map(|l| l.trim().to_string()).collect();
                item
            })
            .collect(),
        Kind::Messages => messages(store, language)?.into_iter().map(|(id, words)| Item::new(id, words)).collect(),
        Kind::Sounds => {
            let mut out: Vec<Item> = streams(store)?
                .into_iter()
                .map(|name| {
                    let mut item = Item::new(name.clone(), say!("LumaLink.Explore.MusicTrack"));
                    item.music = Some(name);
                    item
                })
                .collect();
            out.extend(inspect::list_sounds(store, None)?.into_iter().map(|name| Item::new(name, say!("LumaLink.Explore.SoundEffect"))));
            out
        }
        Kind::Files => crate::game_store::GameStore::disc_files(store)?
            .into_iter()
            .map(|(path, _, size)| Item::new(path, file_size(size)))
            .collect(),
        // Not the game's: they come from the SDK and LumaKit ([`functions`]).
        Kind::Functions => Vec::new(),
    })
}

/// LumaKit's interface file (`code/lumakit.lumi`) for the self-description folder `names`: the LumaKit the game comes
/// with (`<names>/mods`), else the one installed in the player's Nebula. None when neither has one.
pub fn kit_interface(names: Option<&Path>) -> Option<String> {
    let lumi = format!("code/{}.lumi", lumascript::check::LUMAKIT);
    let shipped = names
        .and_then(|n| crate::build::shipped_mod(&n.join("mods"), lumascript::check::LUMAKIT))
        .and_then(|luma| crate::luma_file::read_entry(&luma, &lumi).ok());
    let installed = || {
        let data = crate::installed::Installed::find()?.data;
        std::fs::read(data.join("mods").join(lumascript::check::LUMAKIT).join(&lumi)).ok()
    };
    shipped.or_else(installed).and_then(|bytes| String::from_utf8(bytes).ok())
}

/// What a mod can call: each LumaCore service the SDK folder `sdk` declares, its functions as a script calls them,
/// then each module of LumaKit's interface `kit`, its declarations as a script uses them. Each with what its comment
/// says. Refused when there is neither.
pub fn functions(sdk: Option<&Path>, kit: Option<&str>) -> Result<Vec<Item>> {
    if sdk.is_none() && kit.is_none() {
        anyhow::bail!(say!("LumaLink.Explore.NoSdk"));
    }
    let mut out = Vec::new();
    if let Some(sdk) = sdk {
        let (services, _) = crate::build::services_of_sdk(sdk);
        out.extend(services.faces.values().map(service));
    }
    if let Some(kit) = kit {
        out.extend(kit_modules(kit));
    }
    Ok(out)
}

/// A service as the explorer shows it: `svc.<name>`, its version and header, the permission it asks, and each function
/// with when it came and what it needs.
fn service(face: &lumascript::svc::Face) -> Item {
    use crate::editor::complete::sty_text;
    use lumascript::svc::{Gives, SParam, STy, Shape};
    let mut item = Item::new(
        format!("svc.{}", face.name),
        say!("LumaLink.Explore.Service", version = face.version, count = face.functions.len(), header = face.header),
    );
    if let Some(permission) = &face.permission {
        item.more.push(say!("LumaLink.Explore.ServicePermission", name = permission));
    }
    let major = face.version.split('.').next().unwrap_or("1");
    let outs = |types: &[STy]| match types {
        [] => String::new(),
        [one] => sty_text(one),
        more => format!("({})", more.iter().map(sty_text).collect::<Vec<_>>().join(", ")),
    };
    let handle = |h: &STy| {
        let text = sty_text(h);
        if text.ends_with('?') { text } else { format!("{text}?") }
    };
    for f in &face.functions {
        let named = format!("svc.{}.{}", face.name, f.name);
        let mut notes = Vec::new();
        let said = match &f.shape {
            Shape::Callable { params, gives } => {
                let params: Vec<String> = params
                    .iter()
                    .map(|p| match p {
                        SParam::Value { name, ty } => format!("{name}: {}", sty_text(ty)),
                        SParam::Closure { optional: true } => "fn?".to_string(),
                        SParam::Closure { optional: false } => "fn".to_string(),
                        SParam::Callback { name, .. } => format!("{name}: fn"),
                    })
                    .collect();
                let result = match gives {
                    Gives::Outs(types) => outs(types),
                    Gives::Answered(types) if types.is_empty() => "bool".to_string(),
                    Gives::Answered(types) => format!("{}?", outs(types)),
                    Gives::Number(c) => sty_text(&STy::Number(c.clone())),
                    Gives::Request { handle: h, .. } | Gives::Stream { handle: Some(h) } => handle(h),
                    Gives::Stream { handle: None } => String::new(),
                };
                let arrow = if result.is_empty() { String::new() } else { format!(" -> {result}") };
                format!("{named}({}){arrow}", params.join(", "))
            }
            Shape::Take { .. } | Shape::SetBy(_) => named,
            Shape::NotCallable(_) => {
                notes.push(say!("LumaLink.Explore.COnly"));
                named
            }
        };
        if f.since > 0 {
            notes.push(say!("LumaLink.Explore.Since", version = format!("{major}.{}", f.since)));
        }
        match &f.permission {
            Some((name, false)) => notes.push(say!("LumaLink.Explore.FunctionPermission", name = name)),
            Some((name, true)) => notes.push(say!("LumaLink.Explore.FunctionPermissionPlay", name = name)),
            None => {}
        }
        // The header's comment starts with the version that added it (`1.2.`), which Since says.
        let mut words: Vec<&str> = f.comment.split_whitespace().collect();
        if words.first().is_some_and(|w| w.strip_suffix('.').is_some_and(|v| v.split('.').count() == 2 && v.split('.').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))) {
            words.remove(0);
        }
        // What it does, as the script calls it; the C header's own words (statuses, outs, `user`) after, labelled
        // (MODQA-050).
        let (script, c) = script_and_c(&words.join(" "));
        notes.push(script);
        if !c.is_empty() {
            notes.push(say!("LumaLink.Explore.InC", header = face.header, text = c));
        }
        item.entries.push((said, notes.into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join(" ")));
    }
    item
}

/// LumaKit's modules from its interface file: `lumakit.<module>` as a mod's `use` names it, with each `pub`
/// declaration (its first line, `…` when it goes on) and the comment above it. The version is the file's first line's
/// (`// lumakit 1.2.2: ...`).
fn kit_modules(kit: &str) -> Vec<Item> {
    let id = lumascript::check::LUMAKIT;
    // The permission a function needs of the mod that calls it, said first as a service function's is (MODQA-050).
    let permissions = lumascript::lumi::permissions(kit);
    let version = kit.lines().next().and_then(|l| l.strip_prefix(&format!("// {id} "))).and_then(|l| l.split(':').next()).unwrap_or("?");
    let mut out = Vec::new();
    for part in lumascript::lumi::parts(kit) {
        let mut entries = Vec::new();
        let mut comment: Vec<&str> = Vec::new();
        for line in part.text.lines() {
            let line = line.trim_end();
            if let Some(words) = line.trim_start().strip_prefix("//") {
                // A divider (`// ---- the interface ----`) is no declaration's.
                if words.trim_start().starts_with("--") {
                    comment.clear();
                } else {
                    comment.push(words.trim());
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("pub ") {
                // The build's hash of the declaration (`// lumi1:...`) is the checker's, not the reader's.
                let said = rest.split("  // lumi1:").next().unwrap_or(rest).trim_end();
                let open = said.matches(['{', '(', '<']).count();
                let shut = said.matches(['}', ')', '>']).count() - said.matches("->").count();
                let said = if open > shut { format!("{said} …") } else { said.to_string() };
                let name = rest.split_whitespace().nth(1).map(|n| n.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or("")).unwrap_or("");
                let mut note: Vec<String> = permissions
                    .iter()
                    .filter(|p| p.module == part.path && p.name == name && (rest.starts_with("fn ") || rest.starts_with("task ")))
                    .map(|p| if p.outside_dev { say!("LumaLink.Explore.FunctionPermissionPlay", name = p.permission) } else { say!("LumaLink.Explore.FunctionPermission", name = p.permission) })
                    .collect();
                note.push(comment.join(" "));
                entries.push((said, note.into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join(" ")));
            }
            comment.clear();
        }
        let mut item = Item::new(format!("{id}.{}", part.path), say!("LumaLink.Explore.KitModule", version = version, count = entries.len()));
        item.entries = entries;
        out.push(item);
    }
    out
}

/// A header comment split in two: what the function does, as a script calls it, and the sentences only C reads (from
/// the first status, `LUMA_OK`, `LUMA_PENDING` or `LUMA_E_*`, and any naming `*out`, `user` or a C callback).
/// " into *out" is the script's result, so it is left out of the first.
fn script_and_c(comment: &str) -> (String, String) {
    let status = ["LUMA_OK", "LUMA_PENDING", "LUMA_E_"].iter().filter_map(|s| comment.find(s)).min().unwrap_or(comment.len());
    let (does, rest) = comment.split_at(status);
    let mut script = Vec::new();
    let mut c = Vec::new();
    for sentence in does.split_inclusive(". ").map(str::trim).filter(|s| !s.is_empty()) {
        let sentence = sentence.replace(" into *out", "");
        if sentence.contains("*out") || sentence.contains("`user`") || sentence.contains("fn(user") {
            c.push(sentence);
        } else {
            script.push(sentence);
        }
    }
    let rest = rest.trim();
    if !rest.is_empty() {
        c.push(rest.to_string());
    }
    (script.join(" "), c.join(" "))
}

/// A file's size as people read it, in the window's language, with its bytes: "277.5 MB (290948256 bytes)".
pub fn file_size(bytes: u64) -> String {
    let (amount, unit) = match bytes {
        0..1024 => return say!("LumaLink.Explore.Bytes", size = bytes),
        1024..1_048_576 => (bytes as f64 / 1024.0, "LumaLink.Explore.KB"),
        1_048_576..1_073_741_824 => (bytes as f64 / 1_048_576.0, "LumaLink.Explore.MB"),
        _ => (bytes as f64 / 1_073_741_824.0, "LumaLink.Explore.GB"),
    };
    // The decimal mark of the language's own writing.
    let mut amount = format!("{amount:.1}");
    if matches!(crate::text::language(), "UsFrench" | "EuFrench" | "UsSpanish" | "EuSpanish" | "EuGerman" | "EuItalian" | "EuDutch" | "UsPortuguese") {
        amount = amount.replace('.', ",");
    }
    say!("LumaLink.Explore.Size", amount = crate::text::say(unit, &[("n", &amount)]), bytes = say!("LumaLink.Explore.Bytes", size = bytes))
}

fn messages(store: &Path, language: Option<&str>) -> Result<Vec<(String, String)>> {
    let language = language.unwrap_or("UsEnglish");
    Ok(inspect::list_messages(store, language)?.into_iter().map(|(id, words, _)| (id, words)).collect())
}

/// The game's music tracks: its streams' names, as a mod's stream `replace` takes them.
fn streams(store: &Path) -> Result<Vec<String>> {
    let mut names: Vec<String> = crate::game_store::GameStore::disc_files(store)?
        .into_iter()
        .filter_map(|(path, _, _)| {
            let lower = path.to_ascii_lowercase();
            let rest = lower.strip_prefix("audiores/stream/")?;
            rest.strip_suffix(".ast").filter(|n| !n.contains('/'))?;
            Some(path["AudioRes/Stream/".len()..path.len() - ".ast".len()].to_string())
        })
        .collect();
    names.sort();
    Ok(names)
}

/// The galaxies, by the names their messages give them (`GalaxyName_<stage>`), each with its stars
/// (`ScenarioName_<stage><n>`) and the folder its stage is in.
/// A model's texture, made small to show: its name and size, and its picture at most `largest` on a side (RGBA,
/// row by row).
pub struct Picture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub shown: [u32; 2],
    pub rgba: Vec<u8>,
}

/// The textures of the game's model `path` (a model's name as `items` gives it), each made at most `largest` on a side:
/// each picture once, by the first name it has (a record named twice, or a name whose copies look the same). The store holds the model as Nebula cooked it: TEXR names each
/// texture and, in its second word, where its record lies in the model.
pub fn model_textures(store: &Path, path: &str, largest: u32) -> Result<Vec<Picture>> {
    use nebula_import::cook::{budget, model_write, texture};
    let bytes = game_file(store, path)?;
    let _scope = budget::scope(budget::MOD_FILE);
    let names = model_write::names(&bytes)?.textures;
    let table = model_write::sections(&bytes)?;
    let texr = model_write::section(&table, b"TEXR")?;
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for (i, name) in names.into_iter().enumerate() {
        let word = texr.at as usize + i * texr.stride as usize + 4;
        let Some(four) = bytes.get(word..word + 4) else { break };
        let at = u32::from_le_bytes([four[0], four[1], four[2], four[3]]) as usize;
        if !seen.insert(at) {
            continue;
        }
        let Some((width, height, texels)) = bytes.get(at..).and_then(texture::record_level0) else { continue };
        let (shown, rgba) = smaller(width, height, &texels, largest);
        // The model can hold a texture twice, each with its own record: shown once.
        if out.iter().any(|p: &Picture| p.name == name && p.rgba == rgba) {
            continue;
        }
        out.push(Picture { name, width, height, shown, rgba });
    }
    Ok(out)
}

/// The bytes of the game's file `path` in the store, as the game reads them.
fn game_file(store: &Path, path: &str) -> Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let files = crate::game_store::GameStore::disc_files(store)?;
    let Some((_, position, size)) = files.iter().find(|(p, _, _)| p == path) else {
        anyhow::bail!(say!("LumaLink.Explore.NotInGame", path = path))
    };
    let mut bytes = vec![0u8; usize::try_from(*size)?];
    let mut pak = std::fs::File::open(store).map_err(|e| anyhow::anyhow!("{}: {e}", store.display()))?;
    pak.seek(SeekFrom::Start(*position))?;
    pak.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The game's music track `name` (a stream, `AudioRes/Stream/<name>.ast`) as a WAV file to play: [`stream_wav`].
pub fn music_wav(store: &Path, name: &str) -> Result<Vec<u8>> {
    let path = format!("AudioRes/Stream/{name}.ast");
    stream_wav(&game_file(store, &path)?).ok_or_else(|| anyhow::anyhow!(say!("LumaLink.Explore.NotPlayable", path = path)))
}

/// A stream as the store holds it, as a WAV file of its sound: the store's stream is a 32-byte header of little-endian
/// words (the tag `RTSN`, channels, sample rate, frames, loop flag, loop start, loop end, volume) then 16-bit samples,
/// the channels interleaved. A stream of more than two channels (a track of layers, each a pair) is its first pair,
/// which plays first. None when the bytes are not one, or hold fewer samples than the header says.
pub fn stream_wav(stream: &[u8]) -> Option<Vec<u8>> {
    let word = |i: usize| stream.get(i * 4..i * 4 + 4).map(|w| u32::from_le_bytes(w.try_into().expect("four bytes")));
    if stream.get(..4)? != b"RTSN" {
        return None;
    }
    let (channels, rate, frames) = (word(1)?, word(2)?, word(3)?);
    if !(1..=8).contains(&channels) || !(1000..=192_000).contains(&rate) {
        return None;
    }
    let samples = stream.get(32..32 + usize::try_from(u64::from(frames) * u64::from(channels) * 2).ok()?)?;
    let kept = channels.min(2);
    let block = kept * 2;
    let size = u32::try_from(u64::from(frames) * u64::from(block)).ok().filter(|s| *s <= u32::MAX - 44)?;
    let mut wav = Vec::with_capacity(44 + samples.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + size).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&(kept as u16).to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * block).to_le_bytes());
    wav.extend_from_slice(&(block as u16).to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&size.to_le_bytes());
    if kept == channels {
        wav.extend_from_slice(samples);
    } else {
        for frame in samples.chunks_exact(channels as usize * 2) {
            wav.extend_from_slice(&frame[..block as usize]);
        }
    }
    Some(wav)
}

/// `texels` (`width` by `height`) at most `largest` on a side, each pixel the mean of the texels it covers.
fn smaller(width: u32, height: u32, texels: &[[u8; 4]], largest: u32) -> ([u32; 2], Vec<u8>) {
    let scale = (width.max(height) as f32 / largest.max(1) as f32).max(1.0);
    let w = ((width as f32 / scale).round() as u32).max(1);
    let h = ((height as f32 / scale).round() as u32).max(1);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let (y0, y1) = (y * height / h, ((y + 1) * height / h).max(y * height / h + 1));
        for x in 0..w {
            let (x0, x1) = (x * width / w, ((x + 1) * width / w).max(x * width / w + 1));
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let t = texels[(sy * width + sx) as usize];
                    for c in 0..4 {
                        sum[c] += u32::from(t[c]);
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            rgba.extend(sum.iter().map(|v| ((v + n / 2) / n) as u8));
        }
    }
    ([w, h], rgba)
}

fn galaxies(messages: &[(String, String)]) -> Vec<Item> {
    let words: BTreeMap<&str, &str> = messages.iter().map(|(id, w)| (id.as_str(), w.as_str())).collect();
    let mut out = Vec::new();
    for (id, name) in &words {
        let Some(stage) = id.strip_prefix("GalaxyName_") else { continue };
        let mut item = Item::new(stage, *name);
        item.more.push(say!("LumaLink.Explore.StageFolder", folder = format!("StageData/{stage}")));
        for star in 1.. {
            let Some(star_name) = words.get(format!("ScenarioName_{stage}{star}").as_str()) else { break };
            item.more.push(say!("LumaLink.Explore.Star", number = star, name = star_name));
        }
        out.push(item);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn galaxies_come_from_their_names_with_their_stars() {
        let messages: Vec<(String, String)> = [
            ("GalaxyName_EggStarGalaxy", "Good Egg Galaxy"),
            ("GalaxyNameShort_EggStarGalaxy", "Good Egg"),
            ("ScenarioName_EggStarGalaxy1", "Dino Piranha"),
            ("ScenarioName_EggStarGalaxy2", "A Snack"),
            ("ScenarioName_EggStarGalaxy4", "Not after a gap"),
            ("GalaxyName_AstroDome", "Observation Dome"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        let found = galaxies(&messages);
        assert_eq!(found.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["AstroDome", "EggStarGalaxy"]);
        let egg = &found[1];
        assert_eq!(egg.detail, "Good Egg Galaxy");
        assert_eq!(egg.more.len(), 3, "the folder and two stars: {:?}", egg.more);
        assert!(egg.more[2].contains("A Snack"));
        assert!(egg.matches("snack egg") && !egg.matches("snack dome"));
        assert!(egg.matches("  "));
    }

    #[test]
    fn a_texture_is_made_small_by_the_mean_of_what_each_pixel_covers() {
        // 4 by 2: the left half black, the right half white; made at most 2 on a side, it is 2 by 1.
        let texels: Vec<[u8; 4]> = (0..8).map(|i| if i % 4 < 2 { [0, 0, 0, 255] } else { [255, 255, 255, 255] }).collect();
        let (shown, rgba) = smaller(4, 2, &texels, 2);
        assert_eq!(shown, [2, 1]);
        assert_eq!(rgba, [0, 0, 0, 255, 255, 255, 255, 255]);
        // Each pixel of a checkerboard covers two black and two white texels: grey.
        let board: Vec<[u8; 4]> = (0..16).map(|i: u32| if (i % 4 + i / 4).is_multiple_of(2) { [0, 0, 0, 0] } else { [255, 255, 255, 255] }).collect();
        let (shown, rgba) = smaller(4, 4, &board, 2);
        assert_eq!(shown, [2, 2]);
        assert!(rgba.iter().all(|&v| v == 128), "{rgba:?}");
        // Smaller than the largest: as it is. Long and thin: at least one pixel across.
        assert_eq!(smaller(2, 2, &board[..4], 96).0, [2, 2]);
        assert_eq!(smaller(512, 1, &vec![[9, 9, 9, 9]; 512], 64).0, [64, 1]);
    }

    #[test]
    fn lumakits_modules_are_its_pub_declarations_each_with_the_comment_above_it() {
        let kit = "// lumakit 1.2.2: what it gives other mods. Declarations only;\n// runtime layout 4\n\nmodule actor\nuse svc.mods\n\
            // ---- the interface ----\npub struct Kind {\n    name: text                 // the class name\n    // more on it\n}\n\
            // Which attack it is.\n// Or none.\npub fn attack_of(msg: u32) -> Attack?  // lumi1:39ad4bff42ba48bf\n\
            pub enum Shot { Look(frames: u32),\n                Wait(frames: u32) }\nfn hidden()\nmodule hud/panel\n\
            pub fn ping()  // lumi1:0011223344556677\n";
        let found = kit_modules(kit);
        assert_eq!(found.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["lumakit.actor", "lumakit.hud/panel"]);
        let actor = &found[0];
        assert_eq!(actor.detail, say!("LumaLink.Explore.KitModule", version = "1.2.2", count = 3));
        let entries: Vec<(&str, &str)> = actor.entries.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(
            entries,
            [
                // A comment that is a line of its own above a declaration is its, but not a divider; the struct's
                // own lines are not.
                ("struct Kind { …", ""),
                ("fn attack_of(msg: u32) -> Attack?", "Which attack it is. Or none."),
                ("enum Shot { Look(frames: u32), …", ""),
            ]
        );
        assert_eq!(found[1].entries, [("fn ping()".to_string(), String::new())]);
        // A search for one function finds its module and shows that function alone under it.
        assert!(actor.matches("ATTACK_of"));
        assert!(!actor.matches("ping"));
        assert_eq!(actor.entries_for("attack_of").len(), 1);
        assert_eq!(actor.entries_for("actor").len(), 3);
        assert_eq!(actor.entries_for("").len(), 3);
        // MODQA-050: a function that needs a permission of the calling mod says so first, as a service's does.
        let kit = "// lumakit 1.2.2: x\nmodule progress\n// The count shown. In dev mode, or for a calling mod the player granted the\n// permission inspect.progress; false otherwise.\npub fn set_grand_stars(count: u32) -> bool  // lumi1:00\n// The count.\npub fn shown() -> u32  // lumi1:01\n";
        let progress = &kit_modules(kit)[0];
        assert!(progress.entries[0].1.starts_with(&say!("LumaLink.Explore.FunctionPermissionPlay", name = "inspect.progress")), "{:?}", progress.entries);
        assert_eq!(progress.entries[1].1, "The count.");
    }

    #[test]
    fn a_c_comment_is_split_into_what_a_script_reads_and_what_c_reads() {
        // MODQA-050: svc.inspect.grand_stars() -> u32 read "... into *out ... LUMA_OK; a null out: ...".
        let (script, c) = script_and_c("The Grand Stars the Observatory counts now (0 to 6) into *out: the save's, or the count set_grand_stars gave this session. LUMA_OK; a null out: LUMA_E_ARGUMENT, reported.");
        assert_eq!(script, "The Grand Stars the Observatory counts now (0 to 6): the save's, or the count set_grand_stars gave this session.");
        assert_eq!(c, "LUMA_OK; a null out: LUMA_E_ARGUMENT, reported.");
        let (script, c) = script_and_c("Game thread. The play's events come to fn(user, event) at a frame's start (`fn` null: none; `user` null: given back null). LUMA_OK and *out.");
        assert_eq!(script, "Game thread.");
        assert_eq!(c, "The play's events come to fn(user, event) at a frame's start (`fn` null: none; `user` null: given back null). LUMA_OK and *out.");
        assert_eq!(script_and_c("Plain words."), ("Plain words.".to_string(), String::new()));
    }

    #[test]
    fn a_files_size_reads_as_people_read_it() {
        assert_eq!(file_size(500), say!("LumaLink.Explore.Bytes", size = 500));
        let mb = say!("LumaLink.Explore.MB", n = "277.5");
        assert_eq!(file_size(290_948_256), say!("LumaLink.Explore.Size", amount = mb, bytes = say!("LumaLink.Explore.Bytes", size = 290_948_256)));
        assert!(file_size(2048).starts_with(&say!("LumaLink.Explore.KB", n = "2.0")));
        assert!(file_size(3 * 1_073_741_824).starts_with(&say!("LumaLink.Explore.GB", n = "3.0")));
    }

    #[test]
    fn a_stream_of_the_store_becomes_a_wav_of_its_samples() {
        let samples: Vec<u8> = (0..12u8).collect();
        let mut stream = b"RTSN".to_vec();
        for w in [2u32, 32000, 3, 1, 0, 3, 127] {
            stream.extend_from_slice(&w.to_le_bytes());
        }
        stream.extend_from_slice(&samples);
        let wav = stream_wav(&stream).expect("a stream");
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        // PCM, 2 channels, 32000 a second, 4 bytes a frame, 16 bits.
        assert_eq!(&wav[20..24], [1, 0, 2, 0]);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 32000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 128_000);
        assert_eq!(&wav[32..36], [4, 0, 16, 0]);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 12);
        assert_eq!(&wav[44..], samples);
        // More bytes than its frames: the frames only.
        let mut longer = stream.clone();
        longer.extend_from_slice(&[9; 8]);
        assert_eq!(stream_wav(&longer).unwrap(), wav);
        // Not one: another tag, too few samples, no channels, a rate no sound has.
        let mut other = stream.clone();
        other[..4].copy_from_slice(b"STRM");
        assert_eq!(stream_wav(&other), None);
        assert_eq!(stream_wav(&stream[..stream.len() - 1]), None);
        let mut none = stream.clone();
        none[4] = 0;
        assert_eq!(stream_wav(&none), None);
        let mut slow = stream.clone();
        slow[8..12].copy_from_slice(&5u32.to_le_bytes());
        assert_eq!(stream_wav(&slow), None);
        assert_eq!(stream_wav(&stream[..20]), None);
        // Four channels (two layers): the first pair of each frame.
        let mut layers = stream.clone();
        layers[4..8].copy_from_slice(&4u32.to_le_bytes());
        layers[12..16].copy_from_slice(&2u32.to_le_bytes());
        layers.extend_from_slice(&[12, 13, 14, 15]);
        let wav = stream_wav(&layers).expect("a stream of layers");
        assert_eq!(&wav[20..24], [1, 0, 2, 0]);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
        assert_eq!(&wav[44..], [0, 1, 2, 3, 8, 9, 10, 11]);
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
    }

    #[test]
    fn with_no_sdk_and_no_lumakit_there_are_no_functions_to_show() {
        assert_eq!(functions(None, None).unwrap_err().to_string(), say!("LumaLink.Explore.NoSdk"));
        assert_eq!(functions(None, Some("// lumakit 1.0.0: x\nmodule a\npub fn b()\n")).unwrap().len(), 1);
    }

    #[test]
    fn the_sdks_services_list_their_functions_as_a_script_calls_them() {
        let Some(sdk) = std::env::var_os("LUMA_SDK").map(std::path::PathBuf::from) else {
            eprintln!("skipped: LUMA_SDK is not set (the SDK's headers)");
            return;
        };
        let (services, unread) = crate::build::services_of_sdk(&sdk);
        assert!(unread.is_empty(), "{unread:?}");
        let found = functions(Some(&sdk), None).unwrap();
        assert_eq!(found.len(), services.faces.len());
        assert!(found.len() >= 30, "{}", found.len());
        let inspect = found.iter().find(|s| s.name == "svc.inspect").expect("svc.inspect");
        let face = &services.faces["inspect"];
        assert_eq!(inspect.entries.len(), face.functions.len());
        assert_eq!(inspect.detail, say!("LumaLink.Explore.Service", version = face.version, count = face.functions.len(), header = "luma_inspect.h"));
        // A function's permission outside Dev Mode is said with it, and only with it.
        let (said, does) = inspect.entries.iter().find(|(s, _)| s.starts_with("svc.inspect.set_grand_stars(")).expect("set_grand_stars");
        assert_eq!(said, "svc.inspect.set_grand_stars(count: u32) -> bool");
        assert!(does.starts_with(&say!("LumaLink.Explore.FunctionPermissionPlay", name = "inspect.progress")), "{does}");
        // MODQA-050: the script's words first; the header's statuses and outs after, labelled as C's.
        let (_, does) = inspect.entries.iter().find(|(s, _)| s.starts_with("svc.inspect.grand_stars(")).expect("grand_stars");
        let in_c = say!("LumaLink.Explore.InC", header = "luma_inspect.h", text = "");
        let at = does.find(in_c.trim_end()).unwrap_or_else(|| panic!("{does}"));
        assert!(!does[..at].contains("*out") && !does[..at].contains("LUMA_"), "{does}");
        assert_eq!(inspect.entries.iter().filter(|(_, d)| d.contains("inspect.progress")).count(), 1);
        // A service for C mods alone says so on each of its functions.
        let native = found.iter().find(|s| s.name == "svc.draw.native").expect("svc.draw.native");
        assert!(!native.entries.is_empty());
        assert!(native.entries.iter().all(|(_, d)| d.starts_with(&say!("LumaLink.Explore.COnly"))));
        assert!(native.more.iter().any(|l| l.contains("native")), "{:?}", native.more);
        // Every function is said as a call, with what its comment says.
        for s in &found {
            for (said, does) in &s.entries {
                assert!(said.starts_with(&format!("{}.", s.name)), "{said}");
                assert!(!does.is_empty(), "{said}");
                assert!(!does.contains("/*") && !does.contains("  "), "{said}: {does}");
                assert!(!does.starts_with(|c: char| c.is_ascii_digit()), "{said}: {does}");
            }
        }
    }

    #[test]
    #[ignore = "needs your imported game: LUMALINK_TEST_GAME, a game.pak"]
    fn every_message_has_a_name() {
        // MODQA-050: the game's message file starts with an entry of no id and no words; it is no row.
        let game = std::path::PathBuf::from(std::env::var_os("LUMALINK_TEST_GAME").expect("LUMALINK_TEST_GAME"));
        let messages = items(Kind::Messages, &game, &ColumnNames::none(), None).unwrap();
        assert!(messages.len() > 2000, "{}", messages.len());
        assert!(messages.iter().all(|m| !m.name.is_empty()), "{:?}", messages.iter().find(|m| m.name.is_empty()));
    }

    #[test]
    #[ignore = "needs your imported game: LUMALINK_TEST_GAME, a game.pak"]
    fn the_games_files_say_their_sizes_as_people_read_them() {
        // MODQA-050: "290948256 bytes" read as 277.5 MB first.
        let game = std::path::PathBuf::from(std::env::var_os("LUMALINK_TEST_GAME").expect("LUMALINK_TEST_GAME"));
        let files = items(Kind::Files, &game, &ColumnNames::none(), None).unwrap();
        let ending = files.iter().find(|f| f.name == "MovieData/EndingA.thp").expect("EndingA.thp");
        assert!(ending.detail.starts_with(&say!("LumaLink.Explore.MB", n = "277.5")), "{}", ending.detail);
    }

    #[test]
    #[ignore = "needs your imported game: LUMALINK_TEST_GAME, a game.pak"]
    fn each_music_track_of_the_game_plays_as_a_wav() {
        let game = std::path::PathBuf::from(std::env::var_os("LUMALINK_TEST_GAME").expect("LUMALINK_TEST_GAME"));
        let sounds = items(Kind::Sounds, &game, &ColumnNames::none(), None).unwrap();
        let tracks: Vec<&str> = sounds.iter().filter_map(|s| s.music.as_deref()).collect();
        assert!(tracks.len() >= 50, "{}", tracks.len());
        assert!(sounds.iter().filter(|s| s.music.is_none()).all(|s| s.detail == say!("LumaLink.Explore.SoundEffect")));
        for track in &tracks {
            let wav = music_wav(&game, track).unwrap_or_else(|e| panic!("{track}: {e:#}"));
            let rate = u32::from_le_bytes(wav[24..28].try_into().unwrap());
            let data = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
            assert_eq!(data, wav.len() - 44, "{track}");
            // Longer than a second, and not silence.
            assert!(data > rate as usize * 2, "{track}");
            assert!(wav[44..].iter().any(|&b| b != 0), "{track}");
        }
        assert!(music_wav(&game, "NoSuchTrack").is_err());
    }

    #[test]
    #[ignore = "needs your imported game: LUMALINK_TEST_GAME, a game.pak"]
    fn a_models_textures_are_read_from_the_game_each_once() {
        let game = std::path::PathBuf::from(std::env::var_os("LUMALINK_TEST_GAME").expect("LUMALINK_TEST_GAME"));
        let toad = model_textures(&game, "ObjectData/Kinopio.arc/kinopio.bdl", 96).unwrap();
        assert!(!toad.is_empty());
        let mut names: Vec<&str> = toad.iter().map(|p| p.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), toad.len(), "each picture once: {names:?}");
        for p in &toad {
            assert!(p.shown[0] <= 96 && p.shown[1] <= 96 && p.shown[0] > 0, "{} {:?}", p.name, p.shown);
            assert_eq!(p.rgba.len(), (p.shown[0] * p.shown[1] * 4) as usize);
            assert!(p.rgba.as_chunks::<4>().0.iter().any(|t| t[..3] != [0, 0, 0]), "{} is not all black", p.name);
        }
        // Refused, not a panic: a model the game lacks, and a file that is no model.
        let missing = model_textures(&game, "ObjectData/NoSuch.arc/nosuch.bdl", 96).err().unwrap();
        assert!(format!("{missing:#}").contains("NoSuch"), "{missing:#}");
        assert!(model_textures(&game, "StageData/ObjNameTable/objnametable.tbl", 96).is_err());
    }
}
