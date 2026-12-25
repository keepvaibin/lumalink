// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! A converted mod's rules of the game, set by its code: `source/converted_patches.lum`. The Wii mod wrote them into
//! the game's tables in memory; the mod sets them again by name with the game service (`game` 1.0) from its start:
//! the galaxies it adds, its progression rows, its comet schedules, and each layer's object swaps, comet time limits
//! and player constants while that layer's `when` holds. Nothing goes into luma.json's `pre_standard`.
//!
//! The order in the start is the service's: galaxies first, then progression rows, then comets (a row or a comet may
//! name a galaxy added before it), then each layer's rows.

use crate::known_patches::{CometLimitRow, CometRow, EventFlagRow, ObjectChangeRow};
use crate::numbers_code::{condition, quoted};
use crate::player_constants::Constants;
use crate::say;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write;

/// Where in the package the program goes.
pub const FILE: &str = "source/converted_patches.lum";

/// One layer's rows: its name, its `when` as luma.json has it, and what it sets.
pub struct LayerRows<'a> {
    pub layer: String,
    pub when: Option<Value>,
    pub object_changes: &'a [ObjectChangeRow],
    pub comet_limits: &'a [CometLimitRow],
    pub player_constants: &'a Constants,
}

impl LayerRows<'_> {
    fn is_empty(&self) -> bool {
        self.object_changes.is_empty() && self.comet_limits.is_empty() && self.player_constants.values().all(|f| f.values().all(|l| l.iter().all(Option::is_none)))
    }
}

/// What the whole mod sets, whatever its layers.
#[derive(Default)]
pub struct ModRows<'a> {
    pub galaxies: &'a [String],
    pub event_flags: &'a [EventFlagRow],
    pub comet_schedule: Option<&'a BTreeMap<u32, Vec<CometRow>>>,
}

/// What `text` made: the program (none when there is nothing to set), how many calls it makes, and the layers
/// whose `when` the program cannot test (a language, a platform or the Korean disc), whose rows are left out.
#[derive(Default)]
pub struct Made {
    pub program: Option<String>,
    pub count: usize,
    pub untested: Vec<String>,
}

/// Where an object swap applies, as `set_object_change` numbers it.
fn place(within: Option<&str>) -> u32 {
    match within {
        Some("display_models") => 1,
        Some("treasure_boxes") => 2,
        _ => 0,
    }
}

/// A character of the constants table, as `set_player_constant` numbers it.
fn character(who: &str) -> Option<u32> {
    match who {
        "mario" => Some(0),
        "luigi" => Some(1),
        _ => None,
    }
}

/// An f32 literal that reads back to the same float.
fn float(value: f64) -> String {
    let v = value as f32;
    if v.fract() == 0.0 && v.abs() < 1e7 {
        format!("{v:.1}")
    } else {
        format!("{v:?}")
    }
}

/// Whether there is anything to set.
pub fn any(rows: &ModRows, layers: &[LayerRows]) -> bool {
    !rows.galaxies.is_empty() || !rows.event_flags.is_empty() || rows.comet_schedule.is_some_and(|c| !c.is_empty()) || layers.iter().any(|l| !l.is_empty())
}

/// The program for the mod `name`.
pub fn text(name: &str, rows: &ModRows, layers: &[LayerRows]) -> Made {
    let mut made = Made::default();
    let mut body = String::new();
    let (mut options, mut regions) = (false, false);
    for galaxy in rows.galaxies {
        let _ = writeln!(
            body,
            "    game.add_galaxy(game.Galaxy {{ name: {}, map_pane: \"\", open_conditions: [\"\", \"\", \"\"], stars_to_open: 0, dome: 0, has_map_position: 0, map_position: vec2(0.0, 0.0), hungry_slot: -1, hungry_star_bits: 0 }})",
            quoted(galaxy)
        );
        made.count += 1;
    }
    for flag in rows.event_flags {
        let _ = writeln!(
            body,
            "    game.set_event_flag(game.Flag {{ name: {}, kind: {}, a: {}, b: {}, first: {}, second: {} }})",
            quoted(&flag.name),
            flag.kind,
            flag.a,
            flag.b,
            quoted(flag.first.as_deref().unwrap_or("")),
            quoted(flag.second.as_deref().unwrap_or(""))
        );
        made.count += 1;
    }
    for (dome, comets) in rows.comet_schedule.into_iter().flatten() {
        let list: Vec<String> = comets.iter().map(|c| format!("game.Comet {{ galaxy: {}, purple_coins: {} }}", quoted(&c.galaxy), u32::from(c.coins != 0))).collect();
        let _ = writeln!(body, "    game.set_comet_schedule({dome}, [{}])", list.join(", "));
        made.count += 1;
    }
    for l in layers.iter().filter(|l| !l.is_empty()) {
        let Some(test) = condition(l.when.as_ref(), &mut options, &mut regions) else {
            made.untested.push(l.layer.clone());
            continue;
        };
        let indent = if test.is_some() { "        " } else { "    " };
        let _ = writeln!(body, "    // {}", say!("LumaLink.Numbers.Layer", layer = l.layer));
        if let Some(test) = &test {
            let _ = writeln!(body, "    if {test} {{");
        }
        for change in l.object_changes {
            let _ = writeln!(body, "{indent}game.set_object_change({}, {}, {})", place(change.within), quoted(&change.object), quoted(change.becomes.as_deref().unwrap_or("")));
            made.count += 1;
        }
        for limit in l.comet_limits {
            let _ = writeln!(body, "{indent}game.set_comet_time_limit({}, {}, {})", quoted(&limit.galaxy), limit.mission, limit.seconds);
            made.count += 1;
        }
        for (who, fields) in l.player_constants {
            let Some(c) = character(who) else { continue };
            for (field, list) in fields {
                for (index, value) in list.iter().enumerate() {
                    if let Some(value) = value {
                        let _ = writeln!(body, "{indent}game.set_player_constant({c}, {}, {index}, {})", quoted(field), float(*value));
                        made.count += 1;
                    }
                }
            }
        }
        if test.is_some() {
            body.push_str("    }\n");
        }
    }
    if made.count == 0 {
        return made;
    }
    let mut out = String::new();
    let _ = writeln!(out, "// {}", say!("LumaLink.Rows.Header", name = name));
    out.push_str("use svc.game\n");
    if options {
        out.push_str("use svc.mods\n");
    }
    if regions {
        out.push_str("use svc.system\n");
    }
    out.push_str("\non start {\n");
    out.push_str(&body);
    out.push_str("}\n");
    made.program = Some(out);
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rows_become_game_calls_in_the_services_order() {
        let flags = [EventFlagRow { name: "QAFlag".into(), kind: 4, a: 0, b: 0, first: Some("QAGalaxy".into()), second: None }];
        let schedule = BTreeMap::from([(2, vec![CometRow { galaxy: "QAGalaxy".into(), coins: 1 }, CometRow { galaxy: "EggStarGalaxy".into(), coins: 0 }])]);
        let galaxies = ["QAGalaxy".to_string()];
        let rows = ModRows { galaxies: &galaxies, event_flags: &flags, comet_schedule: Some(&schedule) };
        let changes = [ObjectChangeRow { object: "Kuribo".into(), becomes: None, within: None }, ObjectChangeRow { object: "Coin".into(), becomes: Some("BlueCoin".into()), within: Some("treasure_boxes") }];
        let limits = [CometLimitRow { galaxy: "EggStarGalaxy".into(), mission: 3, seconds: 120 }];
        let constants: Constants = BTreeMap::from([("luigi".into(), BTreeMap::from([("mJumpHeight".into(), vec![None, Some(22.5)])]))]);
        let none = Constants::new();
        let layers = [
            LayerRows { layer: "base".into(), when: None, object_changes: &changes, comet_limits: &[], player_constants: &none },
            LayerRows { layer: "hard".into(), when: Some(json!({ "option": { "hard": ["on"] } })), object_changes: &[], comet_limits: &limits, player_constants: &constants },
            LayerRows { layer: "words".into(), when: Some(json!({ "language": ["EuFrench"] })), object_changes: &changes, comet_limits: &[], player_constants: &none },
        ];
        let made = text("QA", &rows, &layers);
        let p = made.program.unwrap();
        assert_eq!(made.count, 7, "{p}");
        assert_eq!(made.untested, vec!["words".to_string()]);
        let at = |s: &str| p.find(s).unwrap_or_else(|| panic!("{s}\n{p}"));
        assert!(at("game.add_galaxy(game.Galaxy { name: \"QAGalaxy\"") < at("game.set_event_flag(game.Flag { name: \"QAFlag\", kind: 4, a: 0, b: 0, first: \"QAGalaxy\", second: \"\" })"));
        assert!(at("game.set_event_flag") < at("game.set_comet_schedule(2, [game.Comet { galaxy: \"QAGalaxy\", purple_coins: 1 }, game.Comet { galaxy: \"EggStarGalaxy\", purple_coins: 0 }])"));
        at("    game.set_object_change(0, \"Kuribo\", \"\")\n");
        at("    game.set_object_change(2, \"Coin\", \"BlueCoin\")\n");
        at("    if (mods.option(\"hard\") ?? \"\") == \"on\" {\n        game.set_comet_time_limit(\"EggStarGalaxy\", 3, 120)\n");
        at("        game.set_player_constant(1, \"mJumpHeight\", 1, 22.5)\n");
        assert!(p.starts_with("// ") && p.contains("use svc.game\nuse svc.mods\n\non start {\n"), "{p}");
    }

    #[test]
    fn nothing_to_set_no_program() {
        let none = Constants::new();
        let empty = [LayerRows { layer: "base".into(), when: None, object_changes: &[], comet_limits: &[], player_constants: &none }];
        assert!(!any(&ModRows::default(), &empty));
        assert!(text("None", &ModRows::default(), &empty).program.is_none());
    }
}
