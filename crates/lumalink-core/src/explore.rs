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
                let mut item = Item::new(m.path.clone(), lines.first().cloned().unwrap_or_default());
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
}
