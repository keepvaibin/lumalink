// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! The game's messages as a mod writes them in `text` rows and messages merges: words with the game's message tags in
//! brackets, the same words Nebula reads (native/include/nebula_text_tags.h):
//!
//! `[wait 30]` `[page]` `[center]` `[sound SE_NAME]` `[icon 7]` `[small]` `[normal]` `[large]` `[player]` `[color 1]`, and
//! `[tag G T u...]` for any other tag (group, tag number, its 16-bit parameter units). `[[` is one `[`.
//!
//! One implementation, the cook's (nebula-import cook/message_merge.rs): [`decode`] gives a message's text in those
//! words; [`encode`] is Nebula's reading of them, so a message read out and put back is the game's own, unit for unit.

use crate::say;
use anyhow::{Context, Result};
use nebula_import::cook::message::{Message, Nmsg};
use nebula_import::cook::message_merge;
use nebula_import::cook::table::{column_hash, Cell, TableIr};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// One message's units (to its end, without its 0) as mod text.
pub fn decode(units: &[u16]) -> String {
    message_merge::decode_text(units)
}

/// Mod text as the game's units, without the 0.
pub fn encode(text: &str) -> Vec<u16> {
    message_merge::encode_text(text)
}

/// A language's messages, cooked (`<Language>/MessageData/Message`: message.bmg and messageid.tbl): (id, text) in the id
/// table's order. A message ends at its first 0 outside a tag (tags hold 0s).
pub fn read(message_file: &[u8], id_table: &[u8]) -> Result<Vec<(String, Vec<u16>)>> {
    Ok(read_lines(message_file, id_table)?.lines.into_iter().map(|l| (l.id, l.units)).collect())
}

/// One line of a language's messages: its id, its talk settings (`text` set to 0) and its words (units, without the 0).
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: String,
    pub settings: Message,
    pub units: Vec<u16>,
}

/// A language's lines, and how many talk-flow nodes and branches its file has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub lines: Vec<Line>,
    pub nodes: usize,
    pub branches: usize,
}

fn lines_of(messages: &Nmsg, ids: &TableIr) -> Result<Lines> {
    let column = |name: &str| ids.columns.iter().position(|c| c.hash == column_hash(name)).with_context(|| say!("LumaLink.Messages.NoColumn", name = name));
    let (id_at, index_at) = (column("MessageId")?, column("Index")?);
    let mut lines = Vec::with_capacity(ids.rows.len());
    for row in &ids.rows {
        let (Cell::Text(id), Cell::Bits(index)) = (&row[id_at], &row[index_at]) else {
            continue;
        };
        let Some(message) = messages.messages.get(*index as usize) else {
            continue;
        };
        let units = message_merge::units_at(&messages.text, message.text as usize).to_vec();
        lines.push(Line { id: String::from_utf8_lossy(id).into_owned(), settings: Message { text: 0, ..*message }, units });
    }
    Ok(Lines { lines, nodes: messages.nodes.len(), branches: messages.branches.len() })
}

/// [`read`], with each line's talk settings.
pub fn read_lines(message_file: &[u8], id_table: &[u8]) -> Result<Lines> {
    let messages = Nmsg::from_nmsg(message_file).with_context(|| say!("LumaLink.Messages.File"))?;
    let ids = TableIr::from_ntbl(id_table).with_context(|| say!("LumaLink.Messages.IdTable"))?;
    lines_of(&messages, &ids)
}

/// The language folder of a language's message archive, by its game path (`UsEnglish/MessageData/Message.arc`, any
/// case, with or without its leading `/`).
pub fn archive_language(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    (parts.len() == 3 && parts[1].eq_ignore_ascii_case("MessageData") && parts[2].eq_ignore_ascii_case("Message.arc")).then(|| parts[0].to_string())
}

/// A Wii mod's Message.arc (compressed or not), as the disc keeps it.
#[derive(Debug)]
pub enum Archive {
    /// Its message.bmg and messageid.tbl, read.
    Lines(Lines),
    /// A message.bmg with no messageid.tbl: its lines' words. The game finds a line by its id, so it would find none
    /// of these, nor any line of the game's own in that language.
    NoIds(Vec<String>),
    /// No message.bmg in it.
    NotMessages,
}

/// Reads a Wii mod's message archive. Err: a message.bmg or messageid.tbl that cannot be read.
pub fn read_archive(bytes: &[u8]) -> Result<Archive> {
    use nebula_import::cook::{archive, budget};
    // The limits of one mod file, for this file alone.
    let _scope = budget::scope(budget::MOD_FILE);
    let expanded = if archive::is_compressed(bytes) { archive::expand(bytes)? } else { bytes.to_vec() };
    if !archive::is_archive(&expanded) {
        return Ok(Archive::NotMessages);
    }
    let members = archive::members(&expanded)?;
    let find = |name: &str| members.iter().find(|m| m.path.rsplit('/').next().is_some_and(|f| f.eq_ignore_ascii_case(name))).map(|m| m.bytes.as_slice());
    let Some(file) = find("message.bmg") else {
        return Ok(Archive::NotMessages);
    };
    let messages = Nmsg::from_disc(file).with_context(|| say!("LumaLink.Messages.File"))?;
    let Some(table) = find("messageid.tbl") else {
        return Ok(Archive::NoIds(messages.messages.iter().map(|m| decode(message_merge::units_at(&messages.text, m.text as usize))).collect()));
    };
    let ids = TableIr::from_bcsv(table).with_context(|| say!("LumaLink.Messages.IdTable"))?.with_context(|| say!("LumaLink.Messages.IdTable"))?;
    Ok(Archive::Lines(lines_of(&messages, &ids)?))
}

/// The names a messages merge gives `talk` and `camera`, by their numbers (nebula-import's message_merge, in its order).
const TALK: [&str; 6] = ["normal", "short", "event", "compose", "flow", "null"];
const CAMERA: [&str; 3] = ["normal", "event", "none"];

/// A new line of a mod's message file: its id, its words, and every talk setting.
pub type NewLine = (String, String, Map<String, Value>);

/// What a Wii mod's message file changes in the game's.
#[derive(Debug, Default)]
pub struct Merge {
    /// Lines the game has whose words or talk settings differ: id to words, or to `{ "default": words, settings }`
    /// with only the settings that differ (and words only when they do).
    pub changed: Map<String, Value>,
    /// Lines the game does not have.
    pub added: Vec<NewLine>,
}

/// The settings of `now` that differ from `before` (all of them for a new line), as a merge line's keys.
fn settings_of(now: &Message, before: Option<&Message>, out: &mut Map<String, Value>) {
    let named = |list: &[&str], n: u8| list.get(usize::from(n)).map(|s| Value::from(*s)).unwrap_or_else(|| Value::from(n));
    if before.map(|b| b.talk) != Some(now.talk) {
        out.insert("talk".into(), named(&TALK, now.talk));
    }
    if before.map(|b| b.camera) != Some(now.camera) {
        out.insert("camera".into(), named(&CAMERA, now.camera));
    }
    for (key, a, b) in [
        ("balloon", i64::from(now.balloon), before.map(|b| i64::from(b.balloon))),
        ("camera_set", i64::from(now.camera_set), before.map(|b| i64::from(b.camera_set))),
        ("sound", i64::from(now.sound), before.map(|b| i64::from(b.sound))),
        ("area", i64::from(now.area), before.map(|b| i64::from(b.area))),
        ("already_read", i64::from(now.already_read), before.map(|b| i64::from(b.already_read))),
    ] {
        if b != Some(a) {
            out.insert(key.into(), Value::from(a));
        }
    }
}

/// The mod's lines that differ from the game's, and its new lines. Lines the game has and the mod's file lacks are not
/// named: they stay the game's.
pub fn merge_of(game: &Lines, mods: &Lines) -> Merge {
    let by_id: HashMap<&str, &Line> = game.lines.iter().map(|l| (l.id.as_str(), l)).collect();
    let mut merge = Merge::default();
    for line in &mods.lines {
        let mut settings = Map::new();
        let Some(before) = by_id.get(line.id.as_str()) else {
            settings_of(&line.settings, None, &mut settings);
            merge.added.push((line.id.clone(), decode(&line.units), settings));
            continue;
        };
        settings_of(&line.settings, Some(&before.settings), &mut settings);
        let words_differ = before.units != line.units;
        if !words_differ && settings.is_empty() {
            continue;
        }
        let value = if settings.is_empty() {
            Value::from(decode(&line.units))
        } else {
            if words_differ {
                settings.insert("default".into(), Value::from(decode(&line.units)));
            }
            Value::Object(settings)
        };
        merge.changed.insert(line.id.clone(), value);
    }
    merge
}

/// A messages merge of these lines: `{ "lines": lines }`.
pub fn lines_json(lines: &Map<String, Value>) -> Value {
    serde_json::json!({ "lines": lines })
}

/// The new lines of each language's file (language folder, its new lines), first language first, as one merge for every
/// language (`MessageData/messages.json`): each line's words under its language folder's name, `default` the first
/// language's words that has the line (for a language the mod has no words for), and the talk settings it has there.
pub fn new_lines_json(languages: &[(&str, &[NewLine])]) -> Value {
    let mut lines = Map::new();
    for (language, added) in languages {
        for (id, words, settings) in added.iter() {
            let entry = lines.entry(id.clone()).or_insert_with(|| {
                let mut first = settings.clone();
                first.insert("default".into(), Value::from(words.as_str()));
                Value::Object(first)
            });
            if let Some(entry) = entry.as_object_mut() {
                entry.insert((*language).to_string(), Value::from(words.as_str()));
            }
        }
    }
    lines_json(&lines)
}

/// `jsons` merged in turn into the game's cooked file of `language`, as the game merges them: how many of the mod's
/// lines do not come back as the mod has them (words and talk settings). Err: the game refuses a merge.
pub fn lines_not_kept(game_file: &[u8], game_ids: &[u8], jsons: &[&[u8]], language: &str, mods: &Lines) -> Result<usize> {
    let (mut file, mut ids) = (game_file.to_vec(), game_ids.to_vec());
    for json in jsons {
        (file, ids) = message_merge::merge(&file, &ids, json, language)?;
    }
    let merged = read_lines(&file, &ids)?;
    let by_id: HashMap<&str, &Line> = merged.lines.iter().map(|l| (l.id.as_str(), l)).collect();
    Ok(mods.lines.iter().filter(|l| by_id.get(l.id.as_str()).is_none_or(|m| m.units != l.units || m.settings != l.settings)).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_read_out_goes_back_the_same() {
        let units = encode("Hi [player]! [[sic] [color 3]Star[color 0][wait 20][page][icon 12][tag 6 5 0 1 0 0][sound SE_SV_TICO]");
        let text = decode(&units);
        assert_eq!(text, "Hi [player]! [[sic] [color 3]Star[color 0][wait 20][page][icon 12][tag 6 5 0 1 0 0][sound SE_SV_TICO]");
        assert_eq!(encode(&text), units);
    }

    /// A game of two lines (cooked): Game_A and Game_B.
    fn game() -> (Vec<u8>, Vec<u8>) {
        let mut nmsg = Nmsg::default();
        for (i, words) in ["First", "Second"].iter().enumerate() {
            nmsg.messages.push(Message::from_disc(nmsg.text.len() as u32, 7, &[3, 0, 4, 5, 1, i as u8]));
            nmsg.text.extend(encode(words));
            nmsg.text.push(0);
        }
        let table = TableIr::from_json(br#"{"columns":{"MessageId":"string","Index":"int"},"rows":[{"MessageId":"Game_A","Index":0},{"MessageId":"Game_B","Index":1}]}"#).unwrap();
        (nmsg.to_bytes().unwrap(), table.to_ntbl())
    }

    /// A disc message.bmg (INF1 of 12-byte items, DAT1 in UTF-16, a tag's size unit little-end first) of these lines:
    /// words, camera set, the six setting bytes.
    fn disc_bmg(lines: &[(&str, u16, [u8; 6])]) -> Vec<u8> {
        let mut text = vec![0u8, 0];
        let mut items = Vec::new();
        for (words, camera_set, settings) in lines {
            items.extend((text.len() as u32).to_be_bytes());
            items.extend(camera_set.to_be_bytes());
            items.extend(settings);
            let mut after_tag = false;
            for unit in encode(words) {
                text.extend(if after_tag { unit.to_le_bytes() } else { unit.to_be_bytes() });
                after_tag = unit == 0x1A && !after_tag;
            }
            text.extend([0, 0]);
        }
        let mut inf1 = b"INF1".to_vec();
        inf1.extend(((16 + items.len()) as u32).to_be_bytes());
        inf1.extend((lines.len() as u16).to_be_bytes());
        inf1.extend(12u16.to_be_bytes());
        inf1.extend([0; 4]);
        inf1.extend(items);
        let mut dat1 = b"DAT1".to_vec();
        dat1.extend(((8 + text.len()) as u32).to_be_bytes());
        dat1.extend(text);
        let mut out = b"MESGbmg1".to_vec();
        out.extend(((0x20 + inf1.len() + dat1.len()) as u32).to_be_bytes());
        out.extend(2u32.to_be_bytes());
        out.push(2);
        out.extend([0; 15]);
        out.extend(inf1);
        out.extend(dat1);
        out
    }

    /// A disc messageid.tbl (BCSV): MessageId (a string) and Index, a row for each id in turn.
    fn disc_ids(ids: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for value in [ids.len() as u32, 2, 16 + 24, 8] {
            out.extend(value.to_be_bytes());
        }
        for (name, offset, kind) in [("MessageId", 0u16, 6u8), ("Index", 4, 0)] {
            out.extend(column_hash(name).to_be_bytes());
            out.extend(u32::MAX.to_be_bytes());
            out.extend(offset.to_be_bytes());
            out.extend([0, kind]);
        }
        let mut strings = Vec::new();
        for (index, id) in ids.iter().enumerate() {
            out.extend((strings.len() as u32).to_be_bytes());
            out.extend((index as u32).to_be_bytes());
            strings.extend(id.as_bytes());
            strings.push(0);
        }
        out.extend(strings);
        out
    }

    /// An uncompressed RARC of one folder holding these files.
    fn rarc(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let pad = |v: &mut Vec<u8>| v.resize(v.len().div_ceil(32) * 32, 0);
        let mut strings = b"root\0".to_vec();
        let (mut entries, mut data) = (Vec::new(), Vec::new());
        for (index, (name, bytes)) in files.iter().enumerate() {
            let name_at = strings.len() as u32;
            strings.extend(name.as_bytes());
            strings.push(0);
            entries.extend((index as u16).to_be_bytes());
            entries.extend([0, 0]);
            entries.extend((0x1100_0000 | name_at).to_be_bytes());
            entries.extend((data.len() as u32).to_be_bytes());
            entries.extend((bytes.len() as u32).to_be_bytes());
            entries.extend([0; 4]);
            data.extend(bytes);
            pad(&mut data);
        }
        pad(&mut entries);
        pad(&mut strings);
        let (entries_at, strings_at) = (0x60, 0x60 + entries.len());
        let data_at = strings_at + strings.len();
        let mut out = b"RARC".to_vec();
        for value in [data_at + data.len(), 0x20, data_at - 0x20, data.len(), data.len(), 0, 0] {
            out.extend((value as u32).to_be_bytes());
        }
        for value in [1, 0x20, files.len(), entries_at - 0x20, strings.len(), strings_at - 0x20, files.len(), 0] {
            out.extend((value as u32).to_be_bytes());
        }
        out.extend(b"ROOT");
        out.extend(0u32.to_be_bytes());
        out.extend(0u16.to_be_bytes());
        out.extend((files.len() as u16).to_be_bytes());
        out.extend(0u32.to_be_bytes());
        out.resize(0x60, 0);
        out.extend(entries);
        out.extend(strings);
        out.extend(data);
        out
    }

    /// The mod's file: Game_A's words changed, Game_B the same, and a new line with its own talk.
    fn mod_archive(with_ids: bool) -> Vec<u8> {
        let bmg = disc_bmg(&[
            ("First, [color 1]changed[color 0]", 7, [3, 0, 4, 5, 1, 0]),
            ("Second", 7, [3, 0, 4, 5, 1, 1]),
            ("Qa Galaxy", 3, [255, 1, 2, 9, 255, 255]),
        ]);
        let mut files = vec![("message.bmg", bmg)];
        if with_ids {
            files.push(("messageid.tbl", disc_ids(&["Game_A", "Game_B", "QaGalaxy_Name"])));
        }
        rarc(&files)
    }

    #[test]
    fn a_mods_message_file_becomes_a_merge_of_what_it_changes() {
        let (file, table) = game();
        let game_lines = read_lines(&file, &table).unwrap();
        let Archive::Lines(mods) = read_archive(&mod_archive(true)).unwrap() else { panic!("not read as lines") };
        assert_eq!(mods.lines.len(), 3);
        let merge = merge_of(&game_lines, &mods);
        assert_eq!(merge.changed.len(), 1);
        assert_eq!(merge.changed["Game_A"], "First, [color 1]changed[color 0]", "words alone: its talk stays");
        assert!(!merge.changed.contains_key("Game_B"), "a line the same as the game's is not named");
        let new = new_lines_json(&[("UsEnglish", &merge.added), ("UsFrench", &[])]);
        assert_eq!(new["lines"]["QaGalaxy_Name"]["talk"], "event");
        assert_eq!(new["lines"]["QaGalaxy_Name"]["default"], "Qa Galaxy");
        // Merged as the game merges them, every line of the mod comes back as the mod has it, talk settings too; and
        // in a language the mod has no file for, the new line is there with the default words.
        let changed = serde_json::to_vec(&lines_json(&merge.changed)).unwrap();
        let new_bytes = serde_json::to_vec(&new).unwrap();
        assert_eq!(lines_not_kept(&file, &table, &[&changed, &new_bytes], "UsEnglish", &mods).unwrap(), 0);
        let (french, french_ids) = message_merge::merge(&file, &table, &new_bytes, "UsFrench").unwrap();
        let french = read_lines(&french, &french_ids).unwrap();
        assert!(french.lines.iter().any(|l| l.id == "QaGalaxy_Name" && decode(&l.units) == "Qa Galaxy"));
        // A merge that leaves out a new line's settings does not give it back as the mod has it.
        let mut thin = new.clone();
        thin["lines"]["QaGalaxy_Name"] = Value::from("Qa Galaxy");
        let thin = serde_json::to_vec(&thin).unwrap();
        assert_eq!(lines_not_kept(&file, &table, &[&changed, &thin], "UsEnglish", &mods).unwrap(), 1);
        // A file with no ids is told apart, with its words.
        let Archive::NoIds(words) = read_archive(&mod_archive(false)).unwrap() else { panic!("no ids not seen") };
        assert_eq!(words[2], "Qa Galaxy");
        assert!(matches!(read_archive(&rarc(&[("other.bin", vec![1, 2])])).unwrap(), Archive::NotMessages));
        assert_eq!(archive_language("/UsEnglish/MessageData/Message.arc").as_deref(), Some("UsEnglish"));
        assert_eq!(archive_language("EuFrench/messagedata/message.arc").as_deref(), Some("EuFrench"));
        assert_eq!(archive_language("/ObjectData/Message.arc"), None);
    }

    #[test]
    fn a_message_ends_at_its_first_0_outside_a_tag() {
        let mut text = encode("[color 1]A[color 0]");
        text.push(0);
        text.extend(encode("B"));
        assert_eq!(decode(message_merge::units_at(&text, 0)), "[color 1]A[color 0]");
        assert_eq!(decode(message_merge::units_at(&text, text.len() - 1)), "B");
    }
}
