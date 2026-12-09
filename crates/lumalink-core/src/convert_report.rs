//! `source/convert-report.md`: what a conversion did, for the person who converted the mod and anyone who picks it up
//! later. The layers it wrote and when each is on, what did not come across and why, the files left out, the code to
//! write again, and the rows kept in the previous engine's form. The game never reads `source/`.

use crate::convert::Converted;
use crate::plan::{Level, Note};
use crate::say;
use serde_json::Value;
use std::fmt::Write;

/// Where in the mod folder the report goes.
pub const FILE: &str = "source/convert-report.md";

/// Markdown's own characters in a line of text, escaped so a path or a name reads as written.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '|' | '#') {
            out.push('\\');
        }
        out.push(if c == '\n' || c == '\r' { ' ' } else { c });
    }
    out
}

fn list(out: &mut String, lines: &[String]) {
    if lines.is_empty() {
        let _ = writeln!(out, "{}\n", say!("LumaLink.Report.Nothing"));
        return;
    }
    for line in lines {
        let _ = writeln!(out, "- {line}");
    }
    out.push('\n');
}

/// A layer's `when` as one line: each test as luma.json writes it.
fn when_line(when: &Value) -> String {
    let Some(fields) = when.as_object() else { return plain(&when.to_string()) };
    fields.iter().map(|(k, v)| format!("{}: {}", plain(k), plain(&v.to_string()))).collect::<Vec<_>>().join("; ")
}

/// The report for a conversion of `from` (the file or folder converted), from the `luma.json` it wrote, what it wrote
/// and every note (the plan's and the writing's).
pub fn text(from: &str, manifest: &Value, out: &Converted, notes: &[Note]) -> String {
    let mut text = String::new();
    let name = manifest.get("name").and_then(Value::as_str).unwrap_or(&out.id);
    let _ = writeln!(text, "# {}\n", say!("LumaLink.Report.Title", name = plain(name)));
    let _ = writeln!(text, "{}\n", say!("LumaLink.Report.From", file = plain(from), id = plain(&out.id)));
    let layers = manifest.get("layers").and_then(Value::as_array).cloned().unwrap_or_default();
    let lost = notes.iter().filter(|n| n.level != Level::Info).count();
    let _ = writeln!(text, "{}\n", say!("LumaLink.Report.Counts", files = out.files, textures = out.textures, layers = layers.len(), lost = lost + out.left_out.len()));

    let _ = writeln!(text, "## {}\n", say!("LumaLink.Report.Layers"));
    let lines: Vec<String> = layers
        .iter()
        .map(|l| {
            let layer = plain(l.get("name").and_then(Value::as_str).unwrap_or(""));
            match l.get("when") {
                Some(when) => say!("LumaLink.Report.LayerWhen", layer = layer, when = when_line(when)),
                None => say!("LumaLink.Report.LayerAlways", layer = layer),
            }
        })
        .collect();
    list(&mut text, &lines);

    let _ = writeln!(text, "## {}\n", say!("LumaLink.Report.Blocked"));
    list(&mut text, &notes.iter().filter(|n| n.level == Level::Blocked).map(|n| plain(&n.text)).collect::<Vec<_>>());
    let _ = writeln!(text, "## {}\n", say!("LumaLink.Report.Lost"));
    list(&mut text, &notes.iter().filter(|n| n.level == Level::Lost).map(|n| plain(&n.text)).collect::<Vec<_>>());
    let _ = writeln!(text, "## {}\n", say!("LumaLink.Report.LeftOut"));
    list(&mut text, &out.left_out.iter().map(|(path, why)| format!("{}: {}", plain(path), plain(why))).collect::<Vec<_>>());

    // Code: the stubs and the numbers program, when the conversion wrote them.
    let _ = writeln!(text, "## {}\n", say!("LumaLink.Report.Code"));
    let mut code = Vec::new();
    if out.code_stubs > 0 {
        code.push(say!("LumaLink.Report.CodeStubs", count = out.code_stubs, file = crate::code_stubs::FILE));
    }
    if out.numbers > 0 {
        code.push(say!("LumaLink.Report.CodeNumbers", count = out.numbers, file = crate::numbers_code::FILE));
    }
    list(&mut text, &code);

    // The previous engine's rows the game still reads from luma.json.
    let mut kept: Vec<String> = Vec::new();
    if let Some(pre) = manifest.get("pre_standard").and_then(Value::as_object) {
        for (key, value) in pre {
            if key == "layers" {
                for (layer, rows) in value.as_object().into_iter().flatten() {
                    for row in rows.as_object().into_iter().flatten().map(|(k, _)| k) {
                        kept.push(format!("pre\\_standard.layers.{}.{}", plain(layer), plain(row)));
                    }
                }
            } else {
                kept.push(format!("pre\\_standard.{}", plain(key)));
            }
        }
    }
    if !kept.is_empty() {
        let _ = writeln!(text, "## {}\n", say!("LumaLink.Report.Kept"));
        let _ = writeln!(text, "{}\n", say!("LumaLink.Report.KeptWhy"));
        list(&mut text, &kept);
    }

    let _ = writeln!(text, "## {}\n", say!("LumaLink.Report.Notes"));
    list(&mut text, &notes.iter().filter(|n| n.level == Level::Info).map(|n| plain(&n.text)).collect::<Vec<_>>());

    let _ = writeln!(text, "## {}\n", say!("LumaLink.Report.Next"));
    let _ = writeln!(text, "{}", say!("LumaLink.Report.NextCheck"));
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn markdown_characters_in_names_are_escaped() {
        assert_eq!(plain("a_b*c [d] <e>"), "a\\_b\\*c \\[d\\] \\<e\\>");
        assert_eq!(plain("two\nlines"), "two lines");
    }

    #[test]
    fn every_part_is_said_and_kept_rows_are_named() {
        let manifest = json!({
            "name": "Night_Pack", "layers": [{"name": "base"}, {"name": "pal", "when": {"region": ["RMGP01"]}}],
            "pre_standard": {"event_flags": [], "layers": {"base": {"player_constants": []}}}
        });
        let out = Converted { id: "night-pack".into(), files: 3, textures: 2, left_out: vec![("AudioRes/x.aw".into(), "empty".into())], code_stubs: 2, numbers: 1, ..Converted::default() };
        let notes = vec![
            Note { level: Level::Lost, text: "lost one".into() },
            Note { level: Level::Info, text: "said one".into() },
        ];
        let text = text("Night Pack.zip", &manifest, &out, &notes);
        assert!(text.starts_with(&format!("# {}", say!("LumaLink.Report.Title", name = "Night\\_Pack"))), "{text}");
        for part in ["- lost one", "- said one", "AudioRes/x.aw: empty", "pre\\_standard.event\\_flags", "pre\\_standard.layers.base.player\\_constants"] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert!(text.contains(&say!("LumaLink.Report.LayerWhen", layer = "pal", when = "region: \\[\"RMGP01\"\\]")), "{text}");
        assert!(text.contains(&say!("LumaLink.Report.CodeStubs", count = 2, file = crate::code_stubs::FILE)), "{text}");
        assert!(text.contains(&say!("LumaLink.Report.Counts", files = 3, textures = 2, layers = 2, lost = 2)), "{text}");
        // No rows kept: no such part.
        let text = super::text("x", &json!({"name": "x"}), &Converted::default(), &[]);
        assert!(!text.contains(&say!("LumaLink.Report.Kept")), "{text}");
    }
}
