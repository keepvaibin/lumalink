// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Cheat and code lists (Gecko codes), as `.gct` files and as Dolphin's game settings: each plain write in one is a memory write like any patch's,
//! read for what it changes in the game. Anything else in a list (a condition, a jump, inserted code) can't be read that way and is counted.

use crate::say;

/// A write a code list makes, and how many lines of it weren't plain writes.
#[derive(Debug, Default, PartialEq)]
pub struct CodeList {
    pub writes: Vec<(u32, Vec<u8>)>,
    pub other: usize,
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// The most bytes one list's writes come to: the whole of the 32 MiB a code's address can name. A list past it is
/// damaged (a real one writes kilobytes); its further lines are counted, not read, so a small file can't make
/// gigabytes of writes (N-4052).
pub const LIST_BYTES: usize = 0x0200_0000;

/// The pairs of words of a list, in order; `left`: how many bytes of writes the list may still make (LIST_BYTES
/// for a whole list).
fn read_pairs(pairs: &[(u32, u32)], left: &mut usize) -> CodeList {
    let mut list = CodeList::default();
    let mut at = 0;
    let mut push = |list: &mut CodeList, address: u32, bytes: Vec<u8>| {
        if bytes.len() > *left {
            list.other += 1;
            return;
        }
        *left -= bytes.len();
        list.writes.push((address, bytes));
    };
    while at < pairs.len() {
        let (first, second) = pairs[at];
        at += 1;
        if first == 0xF000_0000 {
            break;
        }
        let kind = first >> 24;
        let base = kind & 0xFE;
        // A base of 0x80000000 only: bit 28 is the pointer form, which needs the running game.
        if first & 0x1000_0000 != 0 && matches!(base & 0xF0, 0x00 | 0x10) {
            list.other += 1;
            continue;
        }
        let address = 0x8000_0000 | (first & 0x01FF_FFFF);
        // A fill (8 or 16 bits, 1 to 65 536 times) is one write of its whole run, as a run of bytes (06) is.
        let times = (second >> 16) as usize + 1;
        match base {
            0x00 => push(&mut list, address, vec![second as u8; times]),
            0x02 => push(&mut list, address, (second as u16).to_be_bytes().repeat(times)),
            0x04 => push(&mut list, address, second.to_be_bytes().to_vec()),
            0x06 => {
                // A run of bytes, in the pairs that follow.
                let size = second as usize;
                let lines = size.div_ceil(8);
                // No more room than the list has lines for: a damaged size may say four gigabytes.
                let mut bytes = Vec::with_capacity(lines.min(pairs.len().saturating_sub(at)) * 8);
                for pair in pairs.iter().skip(at).take(lines) {
                    bytes.extend_from_slice(&pair.0.to_be_bytes());
                    bytes.extend_from_slice(&pair.1.to_be_bytes());
                }
                at += lines;
                bytes.truncate(size);
                push(&mut list, address, bytes);
            }
            // Inserted code: its lines come after, and it's counted once.
            0xC2 | 0xF2 => {
                at += second as usize;
                list.other += 1;
            }
            _ => list.other += 1,
        }
    }
    list
}

/// A `.gct`: a header, then pairs of words.
pub fn from_gct(bytes: &[u8]) -> CodeList {
    let start = if bytes.len() >= 8 && bytes[..8] == [0x00, 0xD0, 0xC0, 0xDE, 0x00, 0xD0, 0xC0, 0xDE] { 8 } else { 0 };
    let pairs: Vec<(u32, u32)> = bytes[start..].as_chunks::<8>().0.iter().map(|p| (word(&p[..4]), word(&p[4..]))).collect();
    read_pairs(&pairs, &mut LIST_BYTES.clone())
}

/// Where Nebula does a popular code natively.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// A mod of mod code (LumaScript) of its own. Until it is generated, the report says the
    /// code has to be written again as mod code.
    Example(&'static str),
    /// One of Nebula's own settings, by its LumaLink row (the name Nebula's settings show, in every language).
    Setting(&'static str),
}

/// A popular code Nebula does natively: where, and what that is (a LumaLink row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnownCode {
    pub route: Route,
    pub what: &'static str,
}

impl KnownCode {
    /// What a converted mod's report says in place of the code.
    pub fn advice(&self, code: &str) -> String {
        match self.route {
            Route::Example(_) => say!("LumaLink.Gecko.ToModCode", code = code, what = crate::text::say(self.what, &[])),
            Route::Setting(setting) => say!("LumaLink.Gecko.ToSetting", code = code, what = crate::text::say(self.what, &[]), setting = crate::text::say(setting, &[])),
        }
    }
}

/// Popular codes by the words their names use in shared lists (all of a row's words, in any case and order).
const KNOWN: &[(&[&str], KnownCode)] = &[
    (&["moon", "jump"], KnownCode { route: Route::Example("gecko-moon-jump"), what: "LumaLink.Gecko.What.MoonJump" }),
    (&["infinite", "health"], KnownCode { route: Route::Example("gecko-infinite-health"), what: "LumaLink.Gecko.What.NoDamage" }),
    (&["inf", "health"], KnownCode { route: Route::Example("gecko-infinite-health"), what: "LumaLink.Gecko.What.NoDamage" }),
    (&["invincib"], KnownCode { route: Route::Example("gecko-infinite-health"), what: "LumaLink.Gecko.What.NoDamage" }),
    (&["lives"], KnownCode { route: Route::Example("gecko-infinite-lives"), what: "LumaLink.Gecko.What.Lives99" }),
    (&["star", "bit"], KnownCode { route: Route::Example("gecko-max-star-bits"), what: "LumaLink.Gecko.What.StarBits" }),
    (&["coin"], KnownCode { route: Route::Example("gecko-max-star-bits"), what: "LumaLink.Gecko.What.StarBits" }),
    (&["gravity"], KnownCode { route: Route::Example("gecko-low-gravity"), what: "LumaLink.Gecko.What.Gravity" }),
    (&["rainbow"], KnownCode { route: Route::Example("gecko-rainbow-forever"), what: "LumaLink.Gecko.What.Rainbow" }),
    (&["power", "up", "never"], KnownCode { route: Route::Example("gecko-power-ups-last"), what: "LumaLink.Gecko.What.PowerUpsLast" }),
    (&["infinite", "power"], KnownCode { route: Route::Example("gecko-power-ups-last"), what: "LumaLink.Gecko.What.PowerUpsLast" }),
    (&["fire", "mario"], KnownCode { route: Route::Example("gecko-power-up-anywhere"), what: "LumaLink.Gecko.What.PowerUpAnywhere" }),
    (&["bee", "mario"], KnownCode { route: Route::Example("gecko-power-up-anywhere"), what: "LumaLink.Gecko.What.PowerUpAnywhere" }),
    (&["boo", "mario"], KnownCode { route: Route::Example("gecko-power-up-anywhere"), what: "LumaLink.Gecko.What.PowerUpAnywhere" }),
    (&["ice", "mario"], KnownCode { route: Route::Example("gecko-power-up-anywhere"), what: "LumaLink.Gecko.What.PowerUpAnywhere" }),
    (&["power", "up", "anywhere"], KnownCode { route: Route::Example("gecko-power-up-anywhere"), what: "LumaLink.Gecko.What.PowerUpAnywhere" }),
    (&["timer"], KnownCode { route: Route::Example("gecko-freeze-timer"), what: "LumaLink.Gecko.What.FreezeTimer" }),
    (&["free", "cam"], KnownCode { route: Route::Example("gecko-free-camera"), what: "LumaLink.Gecko.What.FreeCamera" }),
    (&["fov"], KnownCode { route: Route::Example("gecko-wide-fov"), what: "LumaLink.Gecko.What.WideFov" }),
    (&["hud"], KnownCode { route: Route::Example("gecko-hide-hud"), what: "LumaLink.Gecko.What.HideHud" }),
    (&["fall"], KnownCode { route: Route::Example("gecko-no-fall-death"), what: "LumaLink.Gecko.What.NoFallDeath" }),
    (&["slow", "motion"], KnownCode { route: Route::Example("gecko-slow-motion"), what: "LumaLink.Gecko.What.SlowMotion" }),
    (&["frame", "advance"], KnownCode { route: Route::Example("gecko-slow-motion"), what: "LumaLink.Gecko.What.SlowMotion" }),
    (&["speed", "hack"], KnownCode { route: Route::Example("gecko-slow-motion"), what: "LumaLink.Gecko.What.SlowMotion" }),
    (&["position"], KnownCode { route: Route::Example("gecko-position-display"), what: "LumaLink.Gecko.What.Position" }),
    (&["coordinates"], KnownCode { route: Route::Example("gecko-position-display"), what: "LumaLink.Gecko.What.Position" }),
    (&["freeze", "enem"], KnownCode { route: Route::Example("gecko-freeze-enemies"), what: "LumaLink.Gecko.What.FreezeEnemies" }),
    (&["stage", "select"], KnownCode { route: Route::Example("gecko-warp-anywhere"), what: "LumaLink.Gecko.What.Warp" }),
    (&["level", "select"], KnownCode { route: Route::Example("gecko-warp-anywhere"), what: "LumaLink.Gecko.What.Warp" }),
    (&["warp"], KnownCode { route: Route::Example("gecko-warp-anywhere"), what: "LumaLink.Gecko.What.Warp" }),
    (&["mario", "size"], KnownCode { route: Route::Example("gecko-mario-size"), what: "LumaLink.Gecko.What.MarioSize" }),
    (&["big", "mario"], KnownCode { route: Route::Example("gecko-mario-size"), what: "LumaLink.Gecko.What.MarioSize" }),
    (&["giant", "mario"], KnownCode { route: Route::Example("gecko-mario-size"), what: "LumaLink.Gecko.What.MarioSize" }),
    (&["tiny", "mario"], KnownCode { route: Route::Example("gecko-mario-size"), what: "LumaLink.Gecko.What.MarioSize" }),
    (&["mini", "mario"], KnownCode { route: Route::Example("gecko-mario-size"), what: "LumaLink.Gecko.What.MarioSize" }),
    (&["spin", "cooldown"], KnownCode { route: Route::Example("gecko-no-spin-cooldown"), what: "LumaLink.Gecko.What.NoSpinCooldown" }),
    (&["always", "spin"], KnownCode { route: Route::Example("gecko-no-spin-cooldown"), what: "LumaLink.Gecko.What.NoSpinCooldown" }),
    (&["infinite", "spin"], KnownCode { route: Route::Example("gecko-no-spin-cooldown"), what: "LumaLink.Gecko.What.NoSpinCooldown" }),
    (&["star", "pointer"], KnownCode { route: Route::Example("gecko-spin-and-pointer"), what: "LumaLink.Gecko.What.SpinAndPointer" }),
    (&["spin", "start"], KnownCode { route: Route::Example("gecko-spin-and-pointer"), what: "LumaLink.Gecko.What.SpinAndPointer" }),
    (&["fast", "text"], KnownCode { route: Route::Setting("LumaLink.Gecko.Setting.TextSpeed"), what: "LumaLink.Gecko.What.FastText" }),
    (&["fps"], KnownCode { route: Route::Setting("LumaLink.Gecko.Setting.FrameRate"), what: "LumaLink.Gecko.What.FrameRate" }),
    (&["frame", "rate"], KnownCode { route: Route::Setting("LumaLink.Gecko.Setting.FrameRate"), what: "LumaLink.Gecko.What.FrameRate" }),
    (&["widescreen"], KnownCode { route: Route::Setting("LumaLink.Gecko.Setting.AspectRatio"), what: "LumaLink.Gecko.What.Widescreen" }),
    (&["16:9"], KnownCode { route: Route::Setting("LumaLink.Gecko.Setting.AspectRatio"), what: "LumaLink.Gecko.What.Widescreen" }),
    (&["bloom"], KnownCode { route: Route::Setting("LumaLink.Gecko.Setting.Bloom"), what: "LumaLink.Gecko.What.Bloom" }),
    (&["text", "speed"], KnownCode { route: Route::Setting("LumaLink.Gecko.Setting.TextSpeed"), what: "LumaLink.Gecko.What.FastText" }),
    (&["instant", "text"], KnownCode { route: Route::Setting("LumaLink.Gecko.Setting.TextSpeed"), what: "LumaLink.Gecko.What.FastText" }),
];

/// The native way of a code its name says it is, if it is one of the popular codes.
pub fn known_code(name: &str) -> Option<KnownCode> {
    let lower = name.to_ascii_lowercase();
    KNOWN.iter().find(|(words, _)| words.iter().all(|w| lower.contains(w))).map(|(_, code)| *code)
}

/// The three kinds of code Dolphin's game settings hold, by their sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeKind {
    /// `[Gecko]`: Gecko codes, pairs of words.
    Gecko,
    /// `[ActionReplay]`: Action Replay codes, pairs of words of another form.
    ActionReplay,
    /// `[OnFrame]`: Dolphin's own patches, `0xADDRESS:byte|word|dword:0xVALUE`.
    OnFrame,
}

impl CodeKind {
    fn of(section: &str) -> Option<CodeKind> {
        match section {
            "gecko" => Some(CodeKind::Gecko),
            "actionreplay" => Some(CodeKind::ActionReplay),
            "onframe" => Some(CodeKind::OnFrame),
            _ => None,
        }
    }

    /// The section's name as Dolphin writes it.
    pub fn section(self) -> &'static str {
        match self {
            CodeKind::Gecko => "Gecko",
            CodeKind::ActionReplay => "ActionReplay",
            CodeKind::OnFrame => "OnFrame",
        }
    }
}

/// One code of Dolphin's game settings: its `$name` (without any `[author]` after it; a code with none is named by
/// its section and place, `[Gecko] 1`), its kind, its pairs (a Dolphin patch's writes instead), and whether it is on.
#[derive(Debug, PartialEq)]
pub struct NamedCode {
    pub name: String,
    pub kind: CodeKind,
    pub pairs: Vec<(u32, u32)>,
    pub writes: Vec<(u32, Vec<u8>)>,
    pub enabled: bool,
}

/// A Dolphin patch line, `0xADDRESS:byte|word|dword:0xVALUE`, as the write it makes.
fn patch_write(line: &str) -> Option<(u32, Vec<u8>)> {
    let mut parts = line.split(':');
    let hex = |s: &str| u32::from_str_radix(s.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok();
    let address = hex(parts.next()?)?;
    let kind = parts.next()?.trim().to_ascii_lowercase();
    let value = hex(parts.next()?)?;
    let bytes = match kind.as_str() {
        "byte" => vec![u8::try_from(value).ok()?],
        "word" => u16::try_from(value).ok()?.to_be_bytes().to_vec(),
        "dword" => value.to_be_bytes().to_vec(),
        _ => return None,
    };
    Some((address | 0x8000_0000, bytes))
}

/// Dolphin's game settings, code by code: `[Gecko]`, `[ActionReplay]` and `[OnFrame]`, each kind on as its own
/// `_Enabled` section lists (all of it when it has none), off when its `_Disabled` section names it.
pub fn ini_codes(text: &str) -> Vec<NamedCode> {
    let mut section = String::new();
    let mut codes: Vec<NamedCode> = Vec::new();
    let mut enabled: Vec<(CodeKind, String)> = Vec::new();
    let mut disabled: Vec<(CodeKind, String)> = Vec::new();
    let mut says_enabled: Vec<CodeKind> = Vec::new();
    let name_of = |line: &str| line.split('[').next().unwrap_or(line).trim().to_string();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.trim_matches(['[', ']']).to_ascii_lowercase();
            if let Some(kind) = section.strip_suffix("_enabled").and_then(CodeKind::of) {
                says_enabled.push(kind);
            }
            continue;
        }
        if let Some(kind) = section.strip_suffix("_enabled").and_then(CodeKind::of) {
            if let Some(name) = line.strip_prefix('$') {
                enabled.push((kind, name_of(name)));
            }
            continue;
        }
        if let Some(kind) = section.strip_suffix("_disabled").and_then(CodeKind::of) {
            if let Some(name) = line.strip_prefix('$') {
                disabled.push((kind, name_of(name)));
            }
            continue;
        }
        let Some(kind) = CodeKind::of(&section) else { continue };
        if let Some(name) = line.strip_prefix('$') {
            codes.push(NamedCode { name: name_of(name), kind, pairs: Vec::new(), writes: Vec::new(), enabled: true });
            continue;
        }
        // A code's lines before any name: a code of its own, named by its place.
        let unnamed = |codes: &mut Vec<NamedCode>| {
            if codes.last().is_none_or(|c| c.kind != kind) {
                let place = codes.iter().filter(|c| c.kind == kind).count() + 1;
                codes.push(NamedCode { name: format!("[{}] {place}", kind.section()), kind, pairs: Vec::new(), writes: Vec::new(), enabled: true });
            }
        };
        if kind == CodeKind::OnFrame {
            if let Some(write) = patch_write(line) {
                unnamed(&mut codes);
                if let Some(last) = codes.last_mut() {
                    last.writes.push(write);
                }
            }
        } else if let Some((a, b)) = line.split_once(' ') {
            if let (Ok(a), Ok(b)) = (u32::from_str_radix(a.trim(), 16), u32::from_str_radix(b.trim(), 16)) {
                unnamed(&mut codes);
                if let Some(last) = codes.last_mut() {
                    last.pairs.push((a, b));
                }
            }
        }
    }
    for code in &mut codes {
        if says_enabled.contains(&code.kind) {
            code.enabled = enabled.iter().any(|(k, n)| *k == code.kind && *n == code.name);
        }
        if disabled.iter().any(|(k, n)| *k == code.kind && *n == code.name) {
            code.enabled = false;
        }
    }
    codes
}

/// Dolphin's settings that are the player's choice in Nebula too: (section, key) in lower case, and the LumaLink row
/// of the setting's name on Nebula's settings screen.
const DOLPHIN_SETTINGS: &[(&str, &str, &str)] = &[
    ("video_settings", "internalresolution", "LumaLink.Gecko.Setting.InternalResolution"),
    ("video_settings", "aspectratio", "LumaLink.Gecko.Setting.AspectRatio"),
    ("video_settings", "msaa", "LumaLink.Gecko.Setting.AntiAliasing"),
    ("video_settings", "ssaa", "LumaLink.Gecko.Setting.AntiAliasing"),
    ("video_enhancements", "maxanisotropy", "LumaLink.Gecko.Setting.TextureFiltering"),
    ("video_enhancements", "forcetexturefiltering", "LumaLink.Gecko.Setting.TextureFiltering"),
    ("video_enhancements", "forcefiltering", "LumaLink.Gecko.Setting.TextureFiltering"),
    ("video_enhancements", "disablebloom", "LumaLink.Gecko.Setting.Bloom"),
];

/// Nebula's setting for one of Dolphin's, by its section and key: the row of its name, when it has one.
pub fn dolphin_setting(section: &str, key: &str) -> Option<&'static str> {
    let (section, key) = (section.to_ascii_lowercase(), key.to_ascii_lowercase());
    DOLPHIN_SETTINGS.iter().find(|(s, k, _)| *s == section && *k == key).map(|(_, _, row)| *row)
}

/// The settings of Dolphin's game settings that are not codes: section, key and value, in order.
pub fn ini_settings(text: &str) -> Vec<(String, String, String)> {
    let mut section = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.trim_matches(['[', ']']).to_string();
            continue;
        }
        let lower = section.to_ascii_lowercase();
        let base = lower.trim_end_matches("_enabled").trim_end_matches("_disabled");
        if CodeKind::of(base).is_some() || line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            out.push((section.clone(), key.trim().to_string(), value.trim().to_string()));
        }
    }
    out
}

/// The writes of a list of pairs, one code of a list: `left` is shared by the list's codes (LIST_BYTES to start).
pub fn from_pairs(pairs: &[(u32, u32)], left: &mut usize) -> CodeList {
    read_pairs(pairs, left)
}

/// Dolphin's game settings: lines of two hex words under `[Gecko]`, and `[Gecko_Enabled]` saying which by their `$name`. A list with no enabled section has all on.
pub fn from_ini(text: &str) -> CodeList {
    let mut list = CodeList::default();
    let mut left = LIST_BYTES;
    for code in ini_codes(text).into_iter().filter(|c| c.enabled && c.kind == CodeKind::Gecko) {
        let one = read_pairs(&code.pairs, &mut left);
        list.writes.extend(one.writes);
        list.other += one.other;
    }
    list
}

/// `length` bytes of a program file (main.dol) at `address`, when one of its sections holds them all.
pub fn program_bytes(program: &[u8], address: u32, length: usize) -> Option<&[u8]> {
    if program.len() < 0x100 {
        return None;
    }
    let number = |at: usize| u32::from_be_bytes([program[at], program[at + 1], program[at + 2], program[at + 3]]);
    (0..18).find_map(|i| {
        let (offset, start, size) = (number(i * 4) as usize, number(0x48 + i * 4), number(0x90 + i * 4) as usize);
        let inside = address.checked_sub(start)? as usize;
        if size == 0 || inside + length > size {
            return None;
        }
        program.get(offset + inside..offset + inside + length)
    })
}

/// What a changed program writes, against the game's own: for the program's code each changed word, for its data each changed run.
pub fn program_changes(changed: &[u8], original: &[u8]) -> Option<Vec<(u32, Vec<u8>)>> {
    let header = |bytes: &[u8]| -> Option<Vec<(usize, u32, usize)>> {
        if bytes.len() < 0x100 {
            return None;
        }
        let number = |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        Some((0..18).map(|i| (number(i * 4) as usize, number(0x48 + i * 4), number(0x90 + i * 4) as usize)).collect())
    };
    let (new_sections, old_sections) = (header(changed)?, header(original)?);
    let mut out = Vec::new();
    for (section, (new, old)) in new_sections.iter().zip(&old_sections).enumerate() {
        let (new_at, address, size) = *new;
        let (old_at, old_address, old_size) = *old;
        if size == 0 || address != old_address {
            continue;
        }
        let same = size.min(old_size);
        let new_bytes = changed.get(new_at..new_at + same)?;
        let old_bytes = original.get(old_at..old_at + same)?;
        let is_code = section < 7;
        let mut at = 0;
        while at + 4 <= same {
            if new_bytes[at..at + 4] == old_bytes[at..at + 4] {
                at += 4;
                continue;
            }
            let start = at;
            at += 4;
            if !is_code {
                while at + 4 <= same && new_bytes[at..at + 4] != old_bytes[at..at + 4] {
                    at += 4;
                }
            }
            out.push((address.checked_add(u32::try_from(start).ok()?)?, new_bytes[start..at].to_vec()));
        }
        if size > old_size {
            out.push((address.checked_add(u32::try_from(same).ok()?)?, changed.get(new_at + same..new_at + size)?.to_vec()));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    /// A damaged list or program is read as far as it goes, never trusted for its sizes.
    #[test]
    fn damaged_sizes_are_not_trusted() {
        let list = read_pairs(&[(0x0600_1000, 0xFFFF_FFFF), (0x1122_3344, 0x5566_7788)], &mut LIST_BYTES.clone());
        assert_eq!(list.writes, vec![(0x8000_1000, vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88])]);
        // N-4052: a fill is one write of its whole run, up to 65 536 times (cut at 4 096 before, one write per
        // byte, so a 1 MB list of fills made 500 million writes), and a list's writes stop at LIST_BYTES.
        let list = read_pairs(&[(0x0000_2000, 0xFFFF_00AB), (0x0200_4000, 0x0002_1234)], &mut LIST_BYTES.clone());
        assert_eq!(list.writes, vec![(0x8000_2000, vec![0xAB; 0x1_0000]), (0x8000_4000, [0x12, 0x34].repeat(3))]);
        let fills = vec![(0x0200_0000, 0xFFFF_0000); 600];
        let list = read_pairs(&fills, &mut LIST_BYTES.clone());
        assert_eq!((list.writes.len(), list.other), (LIST_BYTES / 0x2_0000, 600 - LIST_BYTES / 0x2_0000));
        assert_eq!(list.writes.iter().map(|w| w.1.len()).sum::<usize>(), LIST_BYTES);
        let mut original = vec![0u8; 0x200];
        original[0x48..0x4C].copy_from_slice(&0xFFFF_FFF0u32.to_be_bytes());
        original[0..4].copy_from_slice(&0x100u32.to_be_bytes());
        original[0x90..0x94].copy_from_slice(&0x100u32.to_be_bytes());
        let mut changed = original.clone();
        changed[0x1F0] = 1;
        assert_eq!(program_changes(&changed, &original), None);
    }

    use super::*;

    #[test]
    fn a_list_reads_as_writes() {
        let mut gct = vec![0x00, 0xD0, 0xC0, 0xDE, 0x00, 0xD0, 0xC0, 0xDE];
        gct.extend_from_slice(&[0x04, 0x5B, 0x06, 0x70, 0x42, 0x20, 0, 0]); // 32 bits at 805B0670
        gct.extend_from_slice(&[0x02, 0x00, 0x10, 0x00, 0, 0, 0xAB, 0xCD]); // 16 bits
        gct.extend_from_slice(&[0x20, 0x00, 0, 0, 0, 0, 0, 1]); // a condition
        gct.extend_from_slice(&[0xF0, 0, 0, 0, 0, 0, 0, 0]);
        let list = from_gct(&gct);
        assert_eq!(list.writes[0], (0x805B_0670, vec![0x42, 0x20, 0, 0]));
        assert_eq!(list.writes[1], (0x8000_1000, vec![0xAB, 0xCD]));
        assert_eq!(list.other, 1);
    }

    #[test]
    fn every_kind_of_code_and_setting_is_read_by_name() {
        let text = "[Core]\nCPUThread = True\n[Video_Settings]\nInternalResolution = 3\n[OnFrame]\n$No Bloom\n0x8004A1C0:dword:0x60000000\n0x80001000:byte:0x7\n[OnFrame_Enabled]\n$No Bloom\n[ActionReplay]\n$Health (AR)\n04382F14 00000003\n[Gecko]\n0400D2AC 38600001\n$On\n04000000 00000001\n$Off\n04000004 00000001\n[Gecko_Enabled]\n$On\n$Off\n[Gecko_Disabled]\n$Off\n";
        let codes = ini_codes(text);
        let seen: Vec<(&str, CodeKind, bool)> = codes.iter().map(|c| (c.name.as_str(), c.kind, c.enabled)).collect();
        assert_eq!(
            seen,
            [
                ("No Bloom", CodeKind::OnFrame, true),
                ("Health (AR)", CodeKind::ActionReplay, true),
                ("[Gecko] 1", CodeKind::Gecko, false),
                ("On", CodeKind::Gecko, true),
                ("Off", CodeKind::Gecko, false),
            ],
            "an unnamed code is named by its place; one the enabled list leaves out is off; _Disabled turns one off"
        );
        assert_eq!(codes[0].writes, vec![(0x8004_A1C0, vec![0x60, 0, 0, 0]), (0x8000_1000, vec![7])]);
        assert_eq!(patch_write("0x80001000:word:0x12345"), None, "a value too big for its size");
        let settings = ini_settings(text);
        assert_eq!(settings, vec![("Core".to_string(), "CPUThread".to_string(), "True".to_string()), ("Video_Settings".to_string(), "InternalResolution".to_string(), "3".to_string())]);
        assert_eq!(dolphin_setting("Video_Settings", "InternalResolution"), Some("LumaLink.Gecko.Setting.InternalResolution"));
        assert_eq!(dolphin_setting("Core", "CPUThread"), None);
    }

    #[test]
    fn dolphin_settings_say_which_are_on() {
        let text = "[Gecko]\n$High jump [someone]\n045B0678 42700000\n$Other\n04000000 00000001\n[Gecko_Enabled]\n$High jump [someone]\n";
        let list = from_ini(text);
        assert_eq!(list.writes, vec![(0x805B_0678, vec![0x42, 0x70, 0, 0])]);
    }

    #[test]
    fn popular_codes_are_known_by_their_names() {
        let route = |name: &str| known_code(name).map(|c| c.route);
        assert_eq!(route("Moon Jump [Ralf]"), Some(Route::Example("gecko-moon-jump")));
        assert_eq!(route("INFINITE HEALTH"), Some(Route::Example("gecko-infinite-health")));
        assert_eq!(route("Low Gravity (hold Z)"), Some(Route::Example("gecko-low-gravity")));
        assert_eq!(route("Stage Select"), Some(Route::Example("gecko-warp-anywhere")));
        assert_eq!(route("Freeze Enemies"), Some(Route::Example("gecko-freeze-enemies")));
        assert_eq!(route("Hide HUD"), Some(Route::Example("gecko-hide-hud")));
        assert_eq!(route("Giant Mario"), Some(Route::Example("gecko-mario-size")));
        assert_eq!(route("No Spin Cooldown"), Some(Route::Example("gecko-no-spin-cooldown")));
        assert_eq!(route("Star Pointer from the start"), Some(Route::Example("gecko-spin-and-pointer")));
        assert_eq!(route("Fast Text"), Some(Route::Setting("LumaLink.Gecko.Setting.TextSpeed")));
        assert_eq!(route("60 FPS [QA]"), Some(Route::Setting("LumaLink.Gecko.Setting.FrameRate")));
        assert_eq!(route("16:9 Widescreen"), Some(Route::Setting("LumaLink.Gecko.Setting.AspectRatio")));
        assert_eq!(route("Widescreen Fix"), Some(Route::Setting("LumaLink.Gecko.Setting.AspectRatio")));
        assert_eq!(route("Disable Bloom (patch)"), Some(Route::Setting("LumaLink.Gecko.Setting.Bloom")));
        // Route::Example names a mod this code becomes.
        let codes = ini_codes("[Gecko]\n$Moon Jump [someone]\n04001000 00000001\n$Other\n04001004 00000002\n[Gecko_Enabled]\n$Moon Jump\n");
        assert_eq!(codes.len(), 2);
        assert_eq!((codes[0].name.as_str(), codes[0].enabled, codes[0].pairs.len()), ("Moon Jump", true, 1));
        assert_eq!((codes[1].name.as_str(), codes[1].enabled), ("Other", false));
    }

    #[test]
    fn a_changed_program_reads_as_writes() {
        let mut original = vec![0u8; 0x200];
        original[0x48..0x4C].copy_from_slice(&0x8000_4000u32.to_be_bytes());
        original[0..4].copy_from_slice(&0x100u32.to_be_bytes());
        original[0x90..0x94].copy_from_slice(&0x100u32.to_be_bytes());
        let mut changed = original.clone();
        changed[0x110..0x114].copy_from_slice(&[0x38, 0x60, 0, 1]);
        assert_eq!(program_changes(&changed, &original).unwrap(), vec![(0x8000_4010, vec![0x38, 0x60, 0, 1])]);
    }
}
