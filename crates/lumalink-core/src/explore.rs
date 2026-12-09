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
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Galaxies, Kind::Tables, Kind::Models, Kind::Messages, Kind::Sounds, Kind::Files];

    /// Its name on the explorer's tab.
    pub fn word(self) -> String {
        match self {
            Kind::Galaxies => say!("LumaLink.Explore.Galaxies"),
            Kind::Tables => say!("LumaLink.Explore.Tables"),
            Kind::Models => say!("LumaLink.Explore.Models"),
            Kind::Messages => say!("LumaLink.Explore.Messages"),
            Kind::Sounds => say!("LumaLink.Explore.Sounds"),
            Kind::Files => say!("LumaLink.Explore.Files"),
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
}

impl Item {
    fn new(name: impl Into<String>, detail: impl Into<String>) -> Item {
        Item { name: name.into(), detail: detail.into(), more: Vec::new(), table: None }
    }

    /// Whether `search` (any case; every word of it) is in its name, its detail or its lines.
    pub fn matches(&self, search: &str) -> bool {
        let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return true;
        }
        let all = format!("{}\n{}\n{}", self.name, self.detail, self.more.join("\n")).to_lowercase();
        words.iter().all(|w| all.contains(w.as_str()))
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
            let mut out: Vec<Item> = streams(store)?.into_iter().map(|name| Item::new(name, say!("LumaLink.Explore.MusicTrack"))).collect();
            out.extend(inspect::list_sounds(store, None)?.into_iter().map(|name| Item::new(name, say!("LumaLink.Explore.SoundEffect"))));
            out
        }
        Kind::Files => crate::game_store::GameStore::disc_files(store)?
            .into_iter()
            .map(|(path, _, size)| Item::new(path, say!("LumaLink.Explore.Bytes", size = size)))
            .collect(),
    })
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
    use std::io::{Read, Seek, SeekFrom};
    let files = crate::game_store::GameStore::disc_files(store)?;
    let Some((_, position, size)) = files.iter().find(|(p, _, _)| p == path) else {
        anyhow::bail!(say!("LumaLink.Explore.NotInGame", path = path))
    };
    let mut bytes = vec![0u8; usize::try_from(*size)?];
    let mut pak = std::fs::File::open(store).map_err(|e| anyhow::anyhow!("{}: {e}", store.display()))?;
    pak.seek(SeekFrom::Start(*position))?;
    pak.read_exact(&mut bytes)?;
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
