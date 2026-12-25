// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! The LumaLink window: every job the command line does, on what is dropped on it or opened. The mods, published
//! mods and models dropped are tiles; a tile opens its own screen with its jobs and what came of the last, each finding
//! with its file and line (`screen`). The game mods are checked against is the chosen target's (`lumalink_core::targets`):
//! the installed Nebula's when it is the one the target is for, else the disc imported for the target, or a game.pak
//! chosen. Playing needs the installed Nebula the target is for. The jobs are the library's (`lumalink_core::jobs`); the window only shows them,
//! each on a thread of its own so the window never waits.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, Color32, RichText, Stroke};
use lumalink_gui::chrome::Mark;
use lumalink_gui::{look, sky, words};
use updates::Update;
use luma_validate::{Finding, Level, Report};
use lumalink_core::targets::{self, Session};
use lumalink_core::jobs::{self, Convert, Difference, Inputs, Install, LumaList, NewMod, PackOutcome};
use lumalink_core::{say, text};
mod music;
mod screen;
#[cfg(debug_assertions)]
mod shot;
mod updates;

use sky::{AMBER, BLUE_INK, GREEN, INK, RED, SOFT};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// What a dropped or opened path is, which says the jobs it has.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// A folder with a luma.json.
    Folder,
    /// A .luma file.
    Luma,
    /// A modpack: a .lumas file, or a folder with pack.json.
    Modpack,
    /// A rigged model (.glb, .gltf): added to a mod as a character.
    Model,
    /// Anything else: a published mod to convert (Riivolution pack, disc-layout folder, archive, texture pack...).
    Other,
}

impl Kind {
    fn of(path: &Path) -> Kind {
        let lower = path.to_string_lossy().to_ascii_lowercase();
        if path.is_dir() && path.join("luma.json").is_file() {
            Kind::Folder
        } else if lumalink_core::modpack::is_modpack(path) {
            Kind::Modpack
        } else if lower.ends_with(".luma") {
            Kind::Luma
        } else if lower.ends_with(".glb") || lower.ends_with(".gltf") {
            Kind::Model
        } else {
            Kind::Other
        }
    }

    fn label(self) -> String {
        match self {
            Kind::Folder => say!("LumaLink.Window.Kind.Folder"),
            Kind::Luma => say!("LumaLink.Window.Kind.Luma"),
            Kind::Modpack => say!("LumaLink.Window.Kind.Modpack"),
            Kind::Model => say!("LumaLink.Window.Kind.Model"),
            Kind::Other => say!("LumaLink.Window.Kind.Other"),
        }
    }
}

/// One line of what a job said: a finding (level, code, its file and line) or plain words.
#[derive(Clone)]
struct Line {
    color: Color32,
    code: Option<u16>,
    text: String,
    /// The finding's file with its line and column (`file:line:column`), and the file on disk when it is one.
    place: Option<(String, Option<PathBuf>)>,
}

impl Line {
    fn words(text: String, color: Color32) -> Line {
        Line { color, code: None, text, place: None }
    }
}

/// A finding as a line, its file found under the mod's folder when the mod is one.
fn finding(f: &Finding, root: Option<&Path>) -> Line {
    let color = if f.level == Level::Error { RED } else { AMBER };
    let on_disk = root.map(|r| r.join(&f.file)).filter(|p| p.is_file());
    Line { color, code: Some(f.code), text: jobs::finding_line(f), place: Some((jobs::place(f), on_disk)) }
}

/// A report's lines: each finding, each rule not checked, then the count in the colour of the outcome.
fn report(r: &Report, root: Option<&Path>) -> Vec<Line> {
    let mut out: Vec<Line> = r.findings.iter().map(|f| finding(f, root)).collect();
    let all = jobs::report_lines(r);
    // report_lines: the findings, then the rules not checked, then the count.
    for line in &all[r.findings.len()..all.len() - 1] {
        out.push(Line::words(line.clone(), SOFT));
    }
    let color = if !r.passed() { RED } else if r.not_checked.iter().any(luma_validate::NotChecked::needs_input) { AMBER } else { GREEN };
    out.push(Line::words(jobs::summary_line(r), color));
    out
}

/// A modpack's check, its members after its findings.
fn modpack_report(r: &lumalink_core::modpack::PackReport) -> Vec<Line> {
    let mut out: Vec<Line> = r.findings.iter().map(|f| finding(f, None)).collect();
    for m in &r.members {
        let place = m.file.clone().or_else(|| m.url.clone()).unwrap_or_default();
        out.push(Line::words(say!("LumaLink.Modpack.Member", id = m.id, version = m.version, place = place), SOFT));
    }
    let lines = lumalink_core::modpack::report_lines(r);
    out.push(Line::words(lines.last().cloned().unwrap_or_default(), if r.passed() { GREEN } else { RED }));
    out
}

/// A pack's report and what came of it; the .luma written, when one was.
fn pack_lines(r: &Report, outcome: PackOutcome, root: Option<&Path>) -> (Vec<Line>, Option<PathBuf>) {
    let mut lines = report(r, root);
    let mut made = None;
    match outcome {
        PackOutcome::Packed { file, summary } => {
            lines.push(Line::words(say!("LumaLink.Packed", file = file.display(), files = summary.files, bytes = summary.bytes, unpacked = summary.unpacked), GREEN));
            made = Some(file);
        }
        PackOutcome::Errors => lines.push(Line::words(say!("LumaLink.NotPacked.Errors"), RED)),
        PackOutcome::Unchecked => lines.push(Line::words(say!("LumaLink.NotPacked.Unchecked"), RED)),
        PackOutcome::WrittenFails(again) => {
            lines.extend(report(&again, root));
            lines.push(Line::words(say!("LumaLink.WrittenFails"), RED));
        }
    }
    (lines, made)
}

/// A job the window runs, with what it needs beyond the item.
enum Job {
    Check,
    Build,
    /// The .luma at `to` (beside the folder when None), its code built first when it changed.
    Pack { to: Option<PathBuf> },
    /// A modpack folder as a .lumas beside it.
    PackModpack,
    /// Into the installed game, and with `play` started with it: a folder in Dev Mode on `saves`, with the dev
    /// toolkit when `toolkit` (and the target has one).
    Install { play: bool, saves: lumalink_core::dev::Saves, toolkit: bool },
    /// A published mod as a mod folder, to work on.
    Convert { folder: PathBuf, accept_losses: bool },
    /// A published mod as a .luma: converted in a folder of its own that goes away, then packed to `luma`.
    MakeLuma { luma: PathBuf, accept_losses: bool },
    AddCharacter { folder: PathBuf, replaces: String },
    /// A new mod beside the model, with the model as the character it stands in for.
    CharacterMod { replaces: String },
    Verify { folder: PathBuf },
    List,
    Extract { into: PathBuf },
    Explain(u16),
}

impl Job {
    /// The job's name in its job file (lumalink_core::running), for whoever reads the file.
    fn name(&self) -> &'static str {
        match self {
            Job::Check => "check",
            Job::Build => "build",
            Job::Pack { .. } => "pack",
            Job::PackModpack => "pack-modpack",
            Job::Install { .. } => "install",
            Job::Convert { .. } => "convert",
            Job::MakeLuma { .. } => "make-luma",
            Job::AddCharacter { .. } => "add-character",
            Job::CharacterMod { .. } => "character-mod",
            Job::Verify { .. } => "verify",
            Job::List => "list",
            Job::Extract { .. } => "extract",
            Job::Explain(_) => "explain",
        }
    }
}

/// What came back from a job's thread.
struct Done {
    item: u64,
    /// More lines of a job still going (dev mode's watch): added to the ones shown, the item still busy.
    more: bool,
    lines: Vec<Line>,
    /// A path the job made (a .luma, a mod folder): shown beside the result, and added to the list when it is a mod.
    made: Option<PathBuf>,
}

/// Runs a job on `path` and says what came of it; every word is the library's or a row's.
fn run(job: Job, path: &Path, inputs: &Inputs, session: &Session, more: &dyn Fn(Vec<Line>)) -> anyhow::Result<(Vec<Line>, Option<PathBuf>)> {
    let root = path.is_dir().then_some(path);
    Ok(match job {
        Job::Check if lumalink_core::modpack::is_modpack(path) => (modpack_report(&lumalink_core::modpack::check(path, inputs)?), None),
        Job::Check => (report(&jobs::validate(path, inputs)?, root), None),
        Job::PackModpack => {
            let (r, packed) = lumalink_core::modpack::pack_modpack(path, None, inputs)?;
            let mut lines = modpack_report(&r);
            match packed {
                Some(p) => {
                    lines.push(Line::words(say!("LumaLink.Modpack.Packed", file = p.file.display(), members = p.members, bytes = p.bytes), GREEN));
                    (lines, Some(p.file))
                }
                None => {
                    lines.push(Line::words(say!("LumaLink.Modpack.NotPacked"), RED));
                    (lines, None)
                }
            }
        }
        Job::Verify { folder } if lumalink_core::modpack::is_modpack(path) => {
            if lumalink_core::modpack::verify(path, &folder)? {
                let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                (vec![Line::words(say!("LumaLink.Verify.Same", luma = path.display(), folder = folder.display(), bytes = bytes), GREEN)], None)
            } else {
                (vec![Line::words(say!("LumaLink.Verify.Not", luma = path.display(), folder = folder.display()), RED)], None)
            }
        }
        Job::List if lumalink_core::modpack::is_modpack(path) => {
            let (stored, deflate) = (say!("LumaLink.Method.Stored"), say!("LumaLink.Method.Deflate"));
            let mut lines: Vec<Line> = lumalink_core::luma_file::list(path)?
                .iter()
                .map(|e| Line::words(format!("{:>10} {:>10}  {}  {}", e.unpacked, e.packed, if e.stored { &stored } else { &deflate }, e.name), INK))
                .collect();
            lines.extend(modpack_report(&lumalink_core::modpack::check(path, inputs)?));
            (lines, None)
        }
        Job::Build => {
            let (mut lines, ok) = build_lines(path, session)?;
            if ok {
                lines.push(Line::words(say!("LumaLink.Window.Built"), GREEN));
            }
            (lines, None)
        }
        Job::Pack { to } => {
            let (mut lines, ok) = build_if_changed(path, session)?;
            if !ok {
                return Ok((lines, None));
            }
            let (r, outcome) = jobs::pack(path, to, inputs)?;
            let (packed, made) = pack_lines(&r, outcome, root);
            lines.extend(packed);
            (lines, made)
        }
        Job::Install { play, saves, toolkit } => {
            // Installing and playing need the installed Nebula the target is for; checking, building and packing do not.
            let Some(found) = session.installed() else {
                return Ok((vec![Line::words(session.link.refusal().unwrap_or_else(|| session.no_game()), RED)], None));
            };
            let (mut lines, ok) = build_if_changed(path, session)?;
            if !ok {
                return Ok((lines, None));
            }
            let (id, mods) = match jobs::install(path, inputs, found, &[])? {
                Install::Imported { luma, id, mods, first } => {
                    lines.extend(first.into_iter().map(|line| Line::words(line, GREEN)));
                    lines.push(Line::words(say!("LumaLink.Run.Imported", file = luma.display()), GREEN));
                    (id, mods)
                }
                Install::NotImported { luma, why } => {
                    lines.push(Line::words(say!("LumaLink.Run.NotImported", file = luma.display(), why = why), RED));
                    return Ok((lines, None));
                }
                Install::NotPacked(r, outcome) => return Ok((pack_lines(&r, outcome, root).0, None)),
                Install::Refused(r) => return Ok((report(&r, root), None)),
                Install::PackRefused(r) => return Ok((modpack_report(&r), None)),
            };
            if play {
                // A mod folder plays in dev mode (lumalink_core::dev) until the game is closed: with a Nebula that has
                // Dev Mode, in a session on saves of its own with the target's dev toolkit, each change reloaded by kind;
                // with an older one, a folder with code, each change of its code.
                use lumalink_core::dev;
                let coded = path.is_dir() && jobs::has_source(path);
                let dev_mode = path.is_dir() && found.dev_mode();
                let dev = if coded || dev_mode { id } else { None };
                if (coded || dev_mode) && dev.is_none() {
                    lines.push(Line::words(say!("LumaLink.Run.NoDevId"), AMBER));
                }
                let mut args: Vec<std::ffi::OsString> = dev.iter().flat_map(|id| ["--mod-dev".into(), id.into()]).collect();
                let mut dev_session = None;
                if let Some(id) = &dev {
                    if dev_mode {
                        let mut plan = dev::Plan { dev_mods: vec![id.clone()], watch: vec![path.to_path_buf()], saves, ..dev::Plan::default() };
                        if toolkit {
                            match dev::toolkit_for(session.target.folder.as_deref(), id) {
                                dev::Toolkit::Bundled(kit) => {
                                    lines.push(Line::words(say!("LumaLink.Run.Toolkit", file = kit.display()), SOFT));
                                    plan.mandatory.push(kit);
                                }
                                dev::Toolkit::Own(kit) => lines.push(Line::words(say!("LumaLink.Run.OwnToolkit", file = kit.display()), SOFT)),
                                dev::Toolkit::None => lines.push(Line::words(say!("LumaLink.Run.NoToolkit"), AMBER)),
                            }
                        }
                        let written = dev::Session::write(&dev::sessions_folder(), &plan)?;
                        args.extend(written.args());
                        dev_session = Some(written);
                    } else {
                        lines.push(Line::words(say!("LumaLink.Run.NoDevMode"), AMBER));
                    }
                }
                let pak = inputs.game.clone().unwrap_or_else(|| found.pak.clone());
                let (program, mut game) = jobs::start_game(found, &pak, &args)?;
                lines.push(Line::words(say!("LumaLink.Run.Started", program = program.display()), GREEN));
                if let Some(id) = dev {
                    let mut served = found.reload_kinds();
                    if let Some(written) = dev_session {
                        more(std::mem::take(&mut lines));
                        if written.wait(&mut game, dev::TAKE_WITHIN) == dev::Took::Taken {
                            lines.push(Line::words(dev::session_words(saves), GREEN));
                        } else {
                            lines.push(Line::words(say!("LumaLink.Run.DevSessionOff"), AMBER));
                            served = [dev::Kind::Code].into();
                        }
                        written.end();
                    }
                    lines.push(Line::words(dev::playing(&id, &served), SOFT));
                    more(std::mem::take(&mut lines));
                    watch(path, &id, &mods, game, &served, inputs, session, more)?;
                }
            }
            (lines, None)
        }
        Job::Convert { folder, accept_losses } => {
            let given = lumalink_core::convert::Given { name: None, authors: vec![], accept_losses, base: None };
            match jobs::convert(path, &folder, &given, inputs)? {
                Convert::Losses(losses) => {
                    let mut lines: Vec<Line> = losses.0.iter().map(|(p, why)| Line::words(say!("LumaLink.Convert.LeftOut", path = p, why = why), AMBER)).collect();
                    lines.push(Line::words(losses.to_string(), RED));
                    (lines, None)
                }
                Convert::NeedsGame(why) => (needs_game(&why), None),
                Convert::Done { converted, report: r } => {
                    let mut lines: Vec<Line> = converted
                        .notes
                        .iter()
                        .map(|n| match n.level {
                            lumalink_core::plan::Level::Info => Line::words(format!("{}: {}", say!("LumaLink.Level.Note"), n.text), SOFT),
                            lumalink_core::plan::Level::Lost => Line::words(format!("{}: {}", say!("LumaLink.Level.LeftOut"), n.text), AMBER),
                            lumalink_core::plan::Level::Blocked => Line::words(format!("{}: {}", say!("LumaLink.Level.Error"), n.text), RED),
                        })
                        .collect();
                    lines.extend(converted.left_out.iter().map(|(p, why)| Line::words(say!("LumaLink.Convert.LeftOut", path = p, why = why), AMBER)));
                    lines.push(Line::words(lumalink_core::convert::done_line(&folder, &converted), GREEN));
                    lines.extend(report(&r, Some(&folder)));
                    (lines, Some(folder))
                }
            }
        }
        Job::MakeLuma { luma, accept_losses } => {
            let work = tempfile::tempdir()?;
            let stem = luma.file_stem().map_or_else(|| "mod".into(), |s| s.to_string_lossy().into_owned());
            let folder = work.path().join(&stem);
            let given = lumalink_core::convert::Given { name: None, authors: vec![], accept_losses, base: None };
            match jobs::convert(path, &folder, &given, inputs)? {
                Convert::Losses(losses) => {
                    let mut lines: Vec<Line> = losses.0.iter().map(|(p, why)| Line::words(say!("LumaLink.Convert.LeftOut", path = p, why = why), AMBER)).collect();
                    lines.push(Line::words(say!("LumaLink.Window.Losses", switch = say!("LumaLink.Window.AcceptLosses")), RED));
                    (lines, None)
                }
                Convert::NeedsGame(why) => (needs_game(&why), None),
                Convert::Done { converted, .. } => {
                    let mut lines: Vec<Line> = converted
                        .notes
                        .iter()
                        .filter(|n| n.level != lumalink_core::plan::Level::Info)
                        .map(|n| match n.level {
                            lumalink_core::plan::Level::Lost => Line::words(format!("{}: {}", say!("LumaLink.Level.LeftOut"), n.text), AMBER),
                            _ => Line::words(format!("{}: {}", say!("LumaLink.Level.Error"), n.text), RED),
                        })
                        .collect();
                    lines.extend(converted.left_out.iter().map(|(p, why)| Line::words(say!("LumaLink.Convert.LeftOut", path = p, why = why), AMBER)));
                    let (r, outcome) = jobs::pack(&folder, Some(luma.clone()), inputs)?;
                    let (packed, made) = pack_lines(&r, outcome, None);
                    lines.extend(packed);
                    if made.is_some() {
                        lines.push(Line::words(say!("LumaLink.Window.LumaReady", file = luma.display()), GREEN));
                    }
                    (lines, made)
                }
            }
        }
        Job::CharacterMod { replaces } => {
            let Some(pak) = inputs.game.clone() else { return Ok((vec![Line::words(session.no_game(), RED)], None)) };
            let stem = path.file_stem().map_or_else(|| "character".into(), |s| s.to_string_lossy().into_owned());
            let parent = path.parent().unwrap_or(Path::new("."));
            let folder = character_folder(parent, &stem);
            let author = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_else(|_| say!("LumaLink.Window.Me"));
            let who = if replaces == "luigi" { say!("LumaLink.Window.Luigi") } else { say!("LumaLink.Window.Mario") };
            let summary = say!("LumaLink.Window.CharacterSummary", name = stem, who = who);
            match jobs::new_mod(&folder, &mod_id(&stem), &stem, &summary, &[author])? {
                NewMod::Refused(r) => (report(&r, None), None),
                NewMod::Made(folder) => {
                    let made = jobs::add_character(path, &folder, &replaces, None, &[], &pak, inputs)?;
                    let mut lines: Vec<Line> = made.lines.iter().map(|l| Line::words(l.clone(), INK)).collect();
                    lines.extend(report(&made.report, Some(&folder)));
                    lines.push(Line::words(say!("LumaLink.Window.ModMade", folder = folder.display()), GREEN));
                    (lines, Some(folder))
                }
            }
        }
        Job::AddCharacter { folder, replaces } => {
            let Some(pak) = inputs.game.clone() else { return Ok((vec![Line::words(session.no_game(), RED)], None)) };
            let made = jobs::add_character(path, &folder, &replaces, None, &[], &pak, inputs)?;
            let mut lines: Vec<Line> = made.lines.iter().map(|l| Line::words(l.clone(), INK)).collect();
            lines.push(Line::words(say!("LumaLink.Character.Written", file = made.file.display(), report = made.report_file.display()), GREEN));
            lines.extend(report(&made.report, Some(&folder)));
            (lines, Some(folder))
        }
        Job::Verify { folder } => match jobs::verify(path, &folder)? {
            Ok(bytes) => (vec![Line::words(say!("LumaLink.Verify.Same", luma = path.display(), folder = folder.display(), bytes = bytes), GREEN)], None),
            Err(differences) => {
                let mut lines: Vec<Line> = differences
                    .into_iter()
                    .map(|d| match d {
                        Difference::OnlyInLuma(entry) => Line::words(say!("LumaLink.Verify.OnlyIn", place = path.display(), entry = entry), AMBER),
                        Difference::OnlyInFolder(entry) => Line::words(say!("LumaLink.Verify.OnlyIn", place = folder.display(), entry = entry), AMBER),
                        Difference::Differs(entry) => Line::words(say!("LumaLink.Verify.Differs", entry = entry), AMBER),
                    })
                    .collect();
                lines.push(Line::words(say!("LumaLink.Verify.Not", luma = path.display(), folder = folder.display()), RED));
                (lines, None)
            }
        },
        Job::List => match jobs::list_luma(path)? {
            LumaList::Entries { entries, damaged } => {
                let (stored, deflate) = (say!("LumaLink.Method.Stored"), say!("LumaLink.Method.Deflate"));
                let mut lines: Vec<Line> = entries
                    .iter()
                    .map(|e| Line::words(format!("{:>10} {:>10}  {}  {}", e.unpacked, e.packed, if e.stored { &stored } else { &deflate }, e.name), INK))
                    .collect();
                lines.extend(damaged.iter().map(|f| finding(f, None)));
                (lines, None)
            }
            LumaList::Unreadable(r) => (report(&r, None), None),
        },
        Job::Extract { into } => match jobs::extract_luma(path, &[], &into)? {
            Ok(written) => (vec![Line::words(say!("LumaLink.Extracted", folder = into.display(), count = written.len()), GREEN)], Some(into)),
            Err(container) => {
                let mut lines: Vec<Line> = container.iter().map(|f| finding(f, None)).collect();
                lines.push(Line::words(say!("LumaLink.NotExtracted"), RED));
                (lines, None)
            }
        },
        Job::Explain(code) => {
            let (number, level, template) = jobs::explain(&code.to_string())?;
            let kind = if level == Level::Error { say!("LumaLink.Explain.Error") } else { say!("LumaLink.Explain.Note") };
            (vec![Line::words(format!("L{number} ({kind})"), BLUE_INK), Line::words(template, INK)], None)
        }
    })
}

/// A mod id from a name: its letters and digits in lowercase, others as `-`, after `prefix`; at least 3 long,
/// starting with a letter, and never a name Windows keeps (`con`, `com1`: `-mod` after it), so the build takes it.
fn id_from(prefix: &str, name: &str) -> String {
    let mut body = String::new();
    for c in name.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_alphanumeric() {
            body.push(c);
        } else if !body.is_empty() && !body.ends_with('-') {
            body.push('-');
        }
    }
    let body = body.trim_start_matches(|c: char| !c.is_ascii_lowercase()).trim_end_matches('-');
    let kept = |b: &str| matches!(b, "con" | "prn" | "aux" | "nul") || (b.len() == 4 && (b.starts_with("com") || b.starts_with("lpt")) && (b'1'..=b'9').contains(&b.as_bytes()[3]));
    let body = match body.len() {
        0 => "mod".to_string(),
        1 | 2 => format!("{body}-mod"),
        _ if prefix.is_empty() && kept(body) => format!("{body}-mod"),
        _ => body.to_string(),
    };
    format!("{prefix}{body}").chars().take(64).collect::<String>().trim_end_matches('-').to_string()
}

/// A character mod's id: `character.` and the model's name.
/// The folder a character mod made from the model `stem` goes in, beside the model: `<stem> mod`, or `<stem> mod 2`...
/// when that is taken; when every one is, the first, which `new` refuses as there already (it was the empty path, so
/// the mod was made in the program's current folder).
fn character_folder(parent: &Path, stem: &str) -> PathBuf {
    screen::free_folder(parent, &format!("{stem} mod"))
}

fn mod_id(name: &str) -> String {
    id_from("character.", name)
}

/// A conversion that waits for the player's game: what it waits for, and where in the window the game is given. In
/// amber, not red: nothing is wrong with the mod.
fn needs_game(why: &lumalink_core::convert::NeedsGame) -> Vec<Line> {
    vec![Line::words(why.to_string(), AMBER), Line::words(say!("LumaLink.Window.GiveGame"), AMBER)]
}

/// A mod folder's code built (`lumalink build`, every platform) with the target's names; its lines and whether it
/// built.
fn build_lines(folder: &Path, session: &Session) -> anyhow::Result<(Vec<Line>, bool)> {
    let Some(names) = session.names() else { return Ok((vec![Line::words(session.no_names(), RED)], false)) };
    let built = jobs::build_mod(folder, &names, jobs::sdk_folder(None, Some(&names)), None, None, &[], &jobs::NeedsFrom::default())?;
    let mut lines: Vec<Line> = built.lines.iter().map(|l| Line::words(l.text.trim_end().to_string(), if l.error { RED } else { SOFT })).collect();
    if let Some(jobs::BuildFailed::Platforms(why)) = &built.failed {
        lines.push(Line::words(why.clone(), RED));
    }
    Ok((lines, built.failed.is_none()))
}

/// Dev mode in the window: the folder watched until the game is closed, each thing seen sent as lines.
#[allow(clippy::too_many_arguments)]
fn watch(path: &Path, id: &str, mods: &Path, game: jobs::Game, served: &std::collections::BTreeSet<lumalink_core::dev::Kind>, inputs: &Inputs, session: &Session, more: &dyn Fn(Vec<Line>)) -> anyhow::Result<()> {
    use lumalink_core::dev::{Event, Kind, Watch};
    let root = Some(path);
    let Some(found) = session.installed() else { return Ok(()) };
    let mut watch = Watch::new(path, id, mods, game).serving(served);
    let mut build = |folder: &Path| -> anyhow::Result<(Vec<jobs::BuildLine>, bool)> {
        let Some(names) = session.names() else {
            return Ok((vec![jobs::BuildLine { text: session.no_names(), error: true, to_stderr: true }], false));
        };
        let built = jobs::build_mod(folder, &names, jobs::sdk_folder(None, Some(&names)), None, None, &[], &jobs::NeedsFrom::default())?;
        let mut lines = built.lines;
        if let Some(jobs::BuildFailed::Platforms(why)) = &built.failed {
            lines.push(jobs::BuildLine { text: why.clone(), error: true, to_stderr: true });
        }
        Ok((lines, built.failed.is_none()))
    };
    let refused: std::cell::RefCell<Vec<Line>> = Default::default();
    let mut install = |folder: &Path| -> anyhow::Result<Option<String>> {
        Ok(match jobs::install_for_reload(folder, inputs, found, &[])? {
            Install::Imported { .. } => None,
            Install::NotImported { why, .. } => Some(why),
            Install::NotPacked(r, outcome) => {
                *refused.borrow_mut() = pack_lines(&r, outcome, root).0;
                Some(say!("LumaLink.Run.NotPacked"))
            }
            Install::Refused(r) => {
                *refused.borrow_mut() = report(&r, root);
                Some(say!("LumaLink.Run.NotPacked"))
            }
            Install::PackRefused(r) => {
                *refused.borrow_mut() = modpack_report(&r);
                Some(say!("LumaLink.Run.NotPacked"))
            }
        })
    };
    while !watch.ended() {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let mut lines = vec![];
        for event in watch.poll(&mut build, &mut install)? {
            match event {
                Event::Building => lines.push(Line::words(say!("LumaLink.Run.Building"), SOFT)),
                Event::Built { lines: built, ok } => {
                    lines.extend(built.iter().filter(|l| l.error || !ok).map(|l| Line::words(l.text.trim_end().to_string(), if l.error { RED } else { SOFT })));
                }
                Event::NotInstalled(why) => {
                    lines.append(&mut refused.borrow_mut());
                    lines.push(Line::words(say!("LumaLink.Run.NotReloaded", why = why), RED));
                }
                Event::Asked { n, kind: Kind::Code, .. } => lines.push(Line::words(say!("LumaLink.Run.Asked", n = n), SOFT)),
                Event::Asked { n, kind, paths } => lines.push(Line::words(say!("LumaLink.Run.AskedFiles", kind = kind.words(), count = paths, n = n), SOFT)),
                Event::Reloaded(answer) if answer.ok && answer.kind == Kind::Code => lines.push(Line::words(say!("LumaLink.Run.Reloaded"), GREEN)),
                Event::Reloaded(answer) if answer.ok => {
                    lines.push(Line::words(say!("LumaLink.Run.ReloadedKind", kind = answer.kind.words(), count = answer.count, ms = answer.ms), GREEN));
                    if !answer.why.is_empty() {
                        lines.push(Line::words(answer.why.clone(), SOFT));
                    }
                    if answer.restart {
                        lines.push(Line::words(say!("LumaLink.Run.Restart"), AMBER));
                    }
                }
                Event::Reloaded(answer) => lines.push(Line::words(say!("LumaLink.Run.NotReloaded", why = answer.why), RED)),
                Event::Later(kind) => lines.push(Line::words(say!("LumaLink.Run.KindLater", kind = kind.words()), AMBER)),
                Event::GameEnded => lines.push(Line::words(say!("LumaLink.Run.GameEnded"), SOFT)),
            }
        }
        if !lines.is_empty() {
            more(lines);
        }
    }
    Ok(())
}

/// Builds a mod folder's code when its last build was made from anything else (`jobs::code_out_of_date`: its source,
/// LumaLink, the target's self-description); nothing for a .luma or a mod without code. Its lines and whether the mod
/// can go on.
fn build_if_changed(path: &Path, session: &Session) -> anyhow::Result<(Vec<Line>, bool)> {
    if !path.is_dir() || !jobs::has_source(path) {
        return Ok((vec![], true));
    }
    // With no self-description, build_lines says so.
    let names = session.names();
    if names.as_deref().is_some_and(|n| !jobs::code_out_of_date(path, n, jobs::sdk_folder(None, Some(n)).as_deref(), &jobs::NeedsFrom::default())) {
        return Ok((vec![], true));
    }
    build_lines(path, session)
}

struct Item {
    /// Never reused, so a job's answer finds its item after others have gone.
    id: u64,
    path: PathBuf,
    /// What its tile and screen call it: the mod's own name, else the file's (MODQA-050).
    name: String,
    kind: Kind,
    busy: bool,
    lines: Vec<Line>,
    made: Option<PathBuf>,
    /// How its last job went, shown on its tile.
    mark: Option<Mark>,
}

/// The New mod form.
#[derive(Default)]
struct NewForm {
    /// The folder the mod's folder is made in.
    place: Option<PathBuf>,
    id: String,
    name: String,
    summary: String,
    authors: String,
    /// The template it is made from (`lumalink_core::templates::NAMES`); none: the blank one.
    template: Option<&'static str>,
    refused: Vec<Line>,
}

/// A template's name in the New mod form's list, in the person's language.
fn template_label(name: &str) -> String {
    match name {
        "texture-pack" => say!("LumaLink.Window.Template.texture-pack"),
        "music-pack" => say!("LumaLink.Window.Template.music-pack"),
        "gameplay-script" => say!("LumaLink.Window.Template.gameplay-script"),
        "custom-actor" => say!("LumaLink.Window.Template.custom-actor"),
        "custom-galaxy" => say!("LumaLink.Window.Template.custom-galaxy"),
        "hud-overlay" => say!("LumaLink.Window.Template.hud-overlay"),
        "library" => say!("LumaLink.Window.Template.library"),
        "modpack" => say!("LumaLink.Window.Template.modpack"),
        _ => say!("LumaLink.Window.Template.blank"),
    }
}

/// The id the New mod form gives a mod named `name` made from `template` when no id is typed: a library's one word
/// (its id is written in `use <id>.<module>`), any other's from `id_from`.
fn template_id(template: &str, name: &str) -> String {
    let id = id_from("", name);
    let word_id = lumalink_core::templates::spec(template).is_ok_and(|s| s.word_id);
    if word_id { id.replace('-', "") } else { id }
}

/// The folders the New mod form adds to the list after making `folder` from `template`: a modpack's pack and its
/// members (each its own mod folder), any other template's folder itself.
fn made_folders(template: &str, folder: &Path) -> Vec<PathBuf> {
    if template != "modpack" {
        return vec![folder.to_path_buf()];
    }
    let mut members: Vec<PathBuf> = std::fs::read_dir(folder.join("members")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    members.sort();
    members.into_iter().chain([folder.join("pack")]).collect()
}

/// Settings' Add LumaScript to Visual Studio Code (lumalink_core::vscode).
enum VsCode {
    Idle,
    /// VS Code is installing it on a thread of its own (a few seconds).
    Working(Receiver<Result<Result<(), lumalink_core::vscode::Missing>, String>>),
    /// What came of it, and its colour.
    Said(String, Color32),
}

impl VsCode {
    fn start() -> VsCode {
        let (sender, answer) = channel();
        std::thread::spawn(move || {
            let _ = sender.send(lumalink_core::vscode::install().map_err(|e| format!("{e:#}")));
        });
        VsCode::Working(answer)
    }

    fn working(&self) -> bool {
        matches!(self, VsCode::Working(_))
    }

    /// The answer, once it came.
    fn poll(&mut self) {
        let VsCode::Working(answer) = self else { return };
        let said = match answer.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Ok(Ok(Ok(()))) => (say!("LumaLink.Window.VsCode.Done"), GREEN),
            Ok(Ok(Err(lumalink_core::vscode::Missing::Code))) => (say!("LumaLink.Window.VsCode.NoCode"), AMBER),
            Ok(Ok(Err(lumalink_core::vscode::Missing::Extension))) => (say!("LumaLink.Window.VsCode.NoExtension"), AMBER),
            Ok(Err(why)) => (say!("LumaLink.Window.VsCode.Failed", why = why), RED),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => (say!("LumaLink.Window.VsCode.Failed", why = "-"), RED),
        };
        *self = VsCode::Said(said.0, said.1);
    }
}

/// Settings' Import disc: the player's disc prepared as the target's game files, on a thread of its own (minutes).
enum DiscImport {
    Idle,
    /// The bytes done and the whole as they come, then the answer; Cancel sets the flag its progress reads, and the
    /// import stops at its next step, changing nothing (targets::import_disc).
    Working(Receiver<ImportNews>, (u64, u64), Arc<AtomicBool>),
    /// What came of it, and its colour.
    Said(String, Color32),
}

enum ImportNews {
    Progress(u64, u64),
    Done(Result<String, String>),
}

impl DiscImport {
    fn start(target: targets::Target, disc: PathBuf) -> DiscImport {
        DiscImport::start_job(move |progress| {
            let done = targets::import_disc(&target, &disc, progress);
            done.map(|made| say!("LumaLink.Import.Done", name = target.name(), game = made.game_id, path = made.pak.display())).map_err(|e| format!("{e:#}"))
        })
    }

    /// `job` on a thread of its own, told the bytes done and the whole as it goes: what it says to that is false once
    /// Cancel is pressed.
    fn start_job(job: impl FnOnce(&mut dyn FnMut(u64, u64) -> bool) -> Result<String, String> + Send + 'static) -> DiscImport {
        let (sender, news) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::spawn(move || {
            let progress = sender.clone();
            let mut told: Option<std::time::Instant> = None;
            let done = job(&mut |done, whole| {
                if told.is_none_or(|t| t.elapsed().as_millis() >= 200) {
                    told = Some(std::time::Instant::now());
                    let _ = progress.send(ImportNews::Progress(done, whole));
                }
                !stop.load(Ordering::Relaxed)
            });
            let _ = sender.send(ImportNews::Done(done));
        });
        DiscImport::Working(news, (0, 0), cancel)
    }

    fn working(&self) -> bool {
        matches!(self, DiscImport::Working(..))
    }

    /// Cancel: the import stops at its next step.
    fn cancel(&self) {
        if let DiscImport::Working(_, _, cancel) = self {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Cancel was pressed and the import has not stopped yet.
    fn cancelling(&self) -> bool {
        matches!(self, DiscImport::Working(_, _, cancel) if cancel.load(Ordering::Relaxed))
    }

    /// The progress line while it runs; once Cancel is pressed, that it is stopping.
    fn progress(&self) -> Option<String> {
        let DiscImport::Working(_, (done, whole), _) = self else { return None };
        if self.cancelling() {
            return Some(say!("LumaLink.Import.Stopping"));
        }
        let percent = if *whole == 0 { 0 } else { done * 100 / whole };
        Some(say!("LumaLink.Import.Progress", percent = percent))
    }

    /// The news since the last frame; true when the import ended.
    fn poll(&mut self) -> bool {
        let DiscImport::Working(news, at, _) = self else { return false };
        loop {
            match news.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return false,
                Ok(ImportNews::Progress(done, whole)) => *at = (done, whole),
                Ok(ImportNews::Done(Ok(said))) => {
                    *self = DiscImport::Said(said, GREEN);
                    return true;
                }
                Ok(ImportNews::Done(Err(why))) => {
                    *self = DiscImport::Said(why, RED);
                    return true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    *self = DiscImport::Said(say!("LumaLink.Window.Crashed"), RED);
                    return true;
                }
            }
        }
    }
}

struct App {
    items: Vec<Item>,
    next_id: u64,
    chosen: Option<u64>,
    /// The chosen target with the installed game against it.
    session: Session,
    /// A game.pak chosen in place of the target's.
    game: Option<PathBuf>,
    /// Settings' Import disc, while it runs and what came of it.
    import: DiscImport,
    /// The window was asked to close while the disc import writes: it stays open, and says why.
    close_held: bool,
    /// The data folder the tiles and the chosen language are kept in (MODQA-061), and the tiles last kept there. None:
    /// nothing kept (the window's tests).
    keep_in: Option<PathBuf>,
    kept_tiles: Vec<PathBuf>,
    /// What came of Settings' Add target SDK, and its colour.
    target_said: Option<(String, Color32)>,
    replaces: String,
    accept_losses: bool,
    /// Play's Dev Mode choices for a mod folder: the saves, and whether the dev toolkit is loaded.
    dev_saves: lumalink_core::dev::Saves,
    dev_toolkit: bool,
    new_form: Option<NewForm>,
    /// The Add mods choices (files, a folder, a new mod) are open.
    add_menu: bool,
    sender: Sender<Done>,
    receiver: Receiver<Done>,
    /// A newer LumaLink and the person's answer (the banner along the top).
    update: Update,
    /// The settings' "check for updates when LumaLink opens".
    check_for_updates: bool,
    /// Settings' Add LumaScript to Visual Studio Code: its answer while it runs, then what came of it.
    vscode: VsCode,
    /// Home, Settings or the languages (a mod's own screen is `chosen`).
    view: screen::View,
    /// The explorer, while it is open (its view), with what it has read of the game.
    explorer: Option<screen::Explorer>,
    /// The page of tiles shown, and the wheel turned toward the next.
    sheet: usize,
    /// Tiles on a page in the shape the window had at the last frame.
    per_page: usize,
    wheel: f32,
    /// The height of the chosen mod's card at the last frame (it stands in the middle while it is alone).
    card_height: f32,
}

impl App {
    /// The window on a target with the installed game against it, the paths given added.
    fn with(session: Session, paths: impl Iterator<Item = PathBuf>) -> Self {
        let (sender, receiver) = channel();
        let mut app = App {
            items: vec![],
            next_id: 0,
            chosen: None,
            session,
            game: None,
            import: DiscImport::Idle,
            close_held: false,
            keep_in: None,
            kept_tiles: Vec::new(),
            target_said: None,
            replaces: "mario".into(),
            accept_losses: false,
            dev_saves: lumalink_core::dev::Saves::Isolated,
            dev_toolkit: true,
            new_form: None,
            add_menu: false,
            sender,
            receiver,
            update: Update::Quiet,
            check_for_updates: lumalink_core::update::Settings::load().check_for_updates,
            vscode: VsCode::Idle,
            view: screen::View::Home,
            explorer: None,
            sheet: 0,
            per_page: 12,
            wheel: 0.0,
            card_height: 0.0,
        };
        app.open_given(paths);
        app
    }

    /// Paths given to the program: each a tile; one alone opens its screen.
    fn open_given(&mut self, paths: impl Iterator<Item = PathBuf>) {
        let added: Vec<u64> = paths.map(|p| self.add(p)).collect();
        if let [one] = added[..] {
            self.chosen = Some(one);
        }
    }

    /// The tiles kept in `folder` back on Home (those still there), and the tiles kept there from now on.
    fn restore(&mut self, folder: PathBuf) {
        let kept = lumalink_core::update::Settings::load_from(&folder).window_tiles;
        for path in kept.into_iter().filter(|p| p.exists()) {
            self.add(path);
        }
        self.kept_tiles = self.items.iter().map(|i| i.path.clone()).collect();
        self.keep_in = Some(folder);
    }

    /// The tiles, kept when they changed since they last were.
    fn keep_tiles(&mut self) {
        let Some(folder) = &self.keep_in else { return };
        let tiles: Vec<PathBuf> = self.items.iter().map(|i| i.path.clone()).collect();
        if tiles == self.kept_tiles {
            return;
        }
        let mut settings = lumalink_core::update::Settings::load_from(folder);
        settings.window_tiles = tiles.clone();
        // A folder that cannot be written keeps nothing; the window goes on.
        let _ = std::fs::create_dir_all(folder).map_err(anyhow::Error::from).and_then(|_| settings.save_to(folder));
        self.kept_tiles = tiles;
    }

    /// The language chosen in Settings, kept for the next start.
    fn keep_language(&self, language: &str) {
        let Some(folder) = &self.keep_in else { return };
        let mut settings = lumalink_core::update::Settings::load_from(folder);
        settings.window_language = Some(language.to_string());
        let _ = std::fs::create_dir_all(folder).map_err(anyhow::Error::from).and_then(|_| settings.save_to(folder));
    }

    /// The validator's inputs: the game.pak chosen, else the target's, with its self-description.
    fn inputs(&self) -> Inputs {
        Inputs { names: None, platforms: vec![], game: self.game.clone(), no_installed: false, nebula: None, mods: None }.resolved(&self.session)
    }

    /// `target` chosen, saved in the settings, with the installed game found again against it.
    fn choose_target(&mut self, target: targets::Target) {
        match targets::use_target(target.id()) {
            Ok(target) => self.session = Session::of(target, lumalink_core::installed::Installed::find()),
            Err(e) => self.target_said = Some((format!("{e:#}"), RED)),
        }
    }

    /// The installed game looked for again (a Nebula installed or updated while the window is open).
    fn look_again(&mut self) {
        self.session = Session::of(self.session.target.clone(), lumalink_core::installed::Installed::find());
    }

    /// The mods of jobs the last LumaLink did not finish (the system ended it: lumalink_core::running), each added
    /// with that said.
    fn add_stopped(&mut self, left_over: Vec<(String, PathBuf)>) {
        for (_, path) in left_over {
            let id = self.add(path);
            if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                item.lines = vec![Line::words(say!("LumaLink.Window.StoppedLastTime"), RED)];
            }
        }
    }

    /// Adds a path (once); its id.
    fn add(&mut self, path: PathBuf) -> u64 {
        if let Some(item) = self.items.iter().find(|i| i.path == path) {
            return item.id;
        }
        let id = self.next_id;
        self.next_id += 1;
        // A folder by the mod's name; a .luma by its file's, which tells one version from another.
        let name = path.is_dir().then(|| lumalink_core::jobs::mod_name(&path)).flatten().unwrap_or_else(|| screen::name_of(&path));
        self.items.push(Item { id, kind: Kind::of(&path), path, name, busy: false, lines: vec![], made: None, mark: None });
        id
    }

    fn start(&mut self, id: u64, job: Job) {
        let inputs = self.inputs();
        let Some(item) = self.items.iter_mut().find(|i| i.id == id) else { return };
        if item.busy {
            return;
        }
        item.busy = true;
        item.lines = vec![Line::words(say!("LumaLink.Window.Working"), SOFT)];
        let (path, session, sender) = (item.path.clone(), self.session.clone(), self.sender.clone());
        std::thread::spawn(move || {
            // A job that panics is said as one, never silently lost; one the system ends with LumaLink (memory ran
            // out) is said at the next start, from its job file.
            let _running = lumalink_core::running::Running::start(lumalink_core::update::data_folder().as_deref(), id, job.name(), &path);
            let more = |lines: Vec<Line>| {
                let _ = sender.send(Done { item: id, more: true, lines, made: None });
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(job, &path, &inputs, &session, &more)));
            let (lines, made) = match result {
                Ok(Ok(done)) => done,
                Ok(Err(error)) => (vec![Line::words(format!("{error:#}"), RED)], None),
                Err(_) => (vec![Line::words(say!("LumaLink.Window.Crashed"), RED)], None),
            };
            let _ = sender.send(Done { item: id, more: false, lines, made });
        });
    }

    fn take_done(&mut self) {
        while let Ok(mut done) = self.receiver.try_recv() {
            if done.more {
                if let Some(item) = self.items.iter_mut().find(|i| i.id == done.item) {
                    // The first lines replace "Working"; later ones follow them, the last 200 kept.
                    if item.lines.len() == 1 && item.lines[0].text == say!("LumaLink.Window.Working") {
                        item.lines.clear();
                    }
                    item.lines.append(&mut done.lines);
                    let over = item.lines.len().saturating_sub(200);
                    item.lines.drain(..over);
                    item.mark = screen::mark_of(&item.lines);
                }
                continue;
            }
            // A job that ended after sending more keeps what it sent before its last lines.
            if let Some(item) = self.items.iter_mut().find(|i| i.id == done.item && i.busy) {
                if !(item.lines.len() == 1 && item.lines[0].text == say!("LumaLink.Window.Working")) && !done.lines.is_empty() {
                    let mut kept = std::mem::take(&mut item.lines);
                    kept.append(&mut done.lines);
                    done.lines = kept;
                } else if !(item.lines.len() == 1 && item.lines[0].text == say!("LumaLink.Window.Working")) {
                    done.lines = std::mem::take(&mut item.lines);
                }
            }
            let made = done.made.clone();
            if let Some(item) = self.items.iter_mut().find(|i| i.id == done.item) {
                item.busy = false;
                item.mark = screen::mark_of(&done.lines);
                item.lines = done.lines;
                item.made = done.made;
            }
            // A mod folder a job made is a mod to work on next: a tile of its own.
            if let Some(made) = made.filter(|m| matches!(Kind::of(m), Kind::Folder | Kind::Luma | Kind::Modpack)) {
                self.add(made);
            }
        }
    }
}

/// The file in the system's file browser.
fn show_file(file: &Path) {
    let result = if cfg!(windows) {
        std::process::Command::new("explorer").arg("/select,").arg(file).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(file).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(file.parent().unwrap_or(file)).spawn()
    };
    if let Err(error) = result {
        eprintln!("{error}");
    }
}

/// The window as eframe runs it.
struct Window {
    app: App,
    #[cfg(debug_assertions)]
    shot: Option<shot::Shot>,
}

impl eframe::App for Window {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.app.ui(ctx);
        #[cfg(debug_assertions)]
        if let Some(shot) = self.shot.as_mut() {
            shot.frame(&mut self.app, ctx);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.95, 0.96, 0.97, 1.0]
    }
}

fn main() -> eframe::Result<()> {
    text::set_language(words::language());
    #[cfg(debug_assertions)]
    let size = shot::size().unwrap_or([1024.0, 700.0]);
    #[cfg(not(debug_assertions))]
    let size = [1024.0, 700.0];
    let viewport = egui::ViewportBuilder::default().with_title("LumaLink").with_app_id(look::APP_ID).with_inner_size(size).with_min_inner_size([480.0, 420.0]).with_drag_and_drop(true).with_icon(look::icon());
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "LumaLink",
        options,
        Box::new(|creation| {
            look::setup(&creation.egui_ctx);
            // Paths given to the program (a file dropped on its icon, "Open with") are added as dropped ones are.
            // The chosen target, else the newest (a LUMALINK_TARGET that names none is the command line's to refuse).
            let session = Session::find(None).unwrap_or_else(|_| Session::of(targets::all().remove(0), lumalink_core::installed::Installed::find()));
            // The tiles of the last start first (MODQA-061), then the paths given.
            let mut app = App::with(session, std::iter::empty());
            if let Some(folder) = lumalink_core::update::data_folder() {
                app.restore(folder);
            }
            app.open_given(std::env::args_os().skip(1).map(PathBuf::from));
            app.add_stopped(lumalink_core::running::left_over(lumalink_core::update::data_folder().as_deref()));
            app.update = Update::at_start();
            Ok(Box::new(Window {
                app,
                #[cfg(debug_assertions)]
                shot: shot::asked(),
            }))
        }),
    )
}

#[cfg(test)]
mod tests {
    //! The window as a person uses it, with no screen: egui's frames with AccessKit on (the window as a
    //! screen reader reads it), a folder and a .luma dropped on it, its buttons pressed by their words, and what it says
    //! read back from that tree, each answer checked against the library's own for the same job.
    use super::*;
    use eframe::egui::accesskit::{Action, ActionRequest, Node, NodeId, Role};
    use screen::View;

    /// The window's words are in one language at a time for the whole program: a test that reads them holds this
    /// while it runs, so another test's language never changes them under it.
    fn in_language(language: &str) -> std::sync::MutexGuard<'static, ()> {
        static WORDS: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let held = WORDS.lock().unwrap_or_else(|e| e.into_inner());
        text::set_language(language);
        held
    }

    /// A modpack the pack check passes, written as a .lumas in `dir`.
    fn a_lumas(dir: &Path) -> PathBuf {
        let pack = dir.join("pack");
        std::fs::create_dir_all(pack.join("mods")).unwrap();
        let member = dir.join("member");
        assert!(matches!(jobs::new_mod(&member, "test.member", "Member", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        lumalink_core::luma_file::write(&lumalink_core::luma_file::folder_files(&member).unwrap(), &pack.join("mods").join("member.luma")).unwrap();
        let json = r#"{ "format": "1.0", "id": "test.pack", "version": "1.0.0", "name": "Pack", "summary": "One mod.", "authors": ["Me"], "game": { "id": "RMG" }, "mods": [ { "file": "mods/member.luma" } ] }"#;
        std::fs::write(pack.join("pack.json"), json).unwrap();
        let file = dir.join("test.pack.lumas");
        let (report, packed) = lumalink_core::modpack::pack_modpack(&pack, Some(file.clone()), &jobs::Inputs::none()).unwrap();
        assert!(packed.is_some(), "{:?}", lumalink_core::modpack::report_lines(&report));
        file
    }

    /// Open files takes modpacks, and a .lumas is installed from its screen as a .luma is: Add to Nebula, the main
    /// button too, refused with the game link's words when no Nebula is ready (a .lumas had only Check, List, Extract
    /// and Verify).
    #[test]
    fn a_lumas_opens_and_installs_as_a_luma_does() {
        let _words = in_language("UsEnglish");
        assert!(screen::MOD_FILES.contains(&"lumas") && screen::MOD_FILES.contains(&"luma"));
        let dir = tempfile::tempdir().unwrap();
        let lumas = a_lumas(dir.path());
        assert!(matches!(Kind::of(&lumas), Kind::Modpack));
        let ext = lumas.extension().unwrap().to_string_lossy().into_owned();
        assert!(screen::MOD_FILES.contains(&ext.as_str()), "Open files lists the kind the window takes");
        let mut s = Screen::new(App::with(Session::of(targets::Target::own(), None), std::iter::empty()));
        s.drop_on(&lumas);
        let install = say!("LumaLink.Window.Install");
        // Two: the job and the main button, neither pressable with no Nebula, and why said.
        assert_eq!(s.bounds(&install).len(), 2, "{:?}", s.words());
        assert!(!s.enabled(&install), "{:?}", s.words());
        let why = s.app.session.link.refusal().expect("no Nebula in the test");
        assert!(s.shows(&why), "{:?}", s.words());
        for row in ["LumaLink.Window.List", "LumaLink.Window.Extract", "LumaLink.Window.Verify"] {
            assert!(s.enabled(&text::say(row, &[])), "{row}: {:?}", s.words());
        }
        // Its folder: Add to Nebula too (packed first), refused the same way; its main button makes the .lumas.
        let pack = dir.path().join("pack");
        s.button("LumaLink.Window.Menu");
        s.drop_on(&pack);
        assert!(s.bounds(&install).len() == 1 && !s.enabled(&install), "{:?}", s.words());
        assert_eq!(s.bounds(&say!("LumaLink.Window.PackModpack")).len(), 2, "{:?}", s.words());
        assert!(s.enabled(&say!("LumaLink.Window.PackModpack")) && s.shows(&why), "{:?}", s.words());
        // The install itself refuses a .lumas the pack check refuses before any game is asked.
        std::fs::write(pack.join("mods").join("stray.luma"), b"x").unwrap();
        let refused = dir.path().join("refused.lumas");
        lumalink_core::luma_file::write(&lumalink_core::luma_file::folder_files(&pack).unwrap(), &refused).unwrap();
        let report = lumalink_core::modpack::check(&refused, &jobs::Inputs::none()).unwrap();
        assert!(!report.passed() && !modpack_report(&report).is_empty());
    }

    /// Settings' disc import runs on every screen: heard there, Cancel beside its progress on Home too, the update
    /// waiting for it, the target and game settings locked, the window not closed under it (its close says why); Cancel
    /// stops it, nothing written, and then the window closes again.
    #[test]
    fn the_disc_import_is_heard_everywhere_and_can_be_canceled() {
        let _words = in_language("UsEnglish");
        let mut app = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
        app.import = DiscImport::start_job(|progress| loop {
            if !progress(1, 2) {
                return Err(say!("LumaLink.Import.Stopped"));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        });
        let mut s = Screen::new(app);
        let progress = say!("LumaLink.Import.Progress", percent = 50);
        s.wait_for(&progress);
        let cancel = say!("LumaLink.Window.Cancel");
        assert!(s.enabled(&cancel), "Cancel on Home: {:?}", s.words());
        assert!(s.app.update_waits(), "the update waits for the import");
        // Settings: the import's progress and Cancel; what the import writes to cannot be changed meanwhile.
        s.button("LumaLink.Window.Settings");
        assert!(s.shows(&progress) && s.enabled(&cancel), "{:?}", s.words());
        for row in ["LumaLink.Window.ImportDisc", "LumaLink.Window.ChooseGame", "LumaLink.Window.AddTarget", "LumaLink.Window.SyncTarget"] {
            let words = text::say(row, &[]);
            assert!(!s.bounds(&words).is_empty() && !s.enabled(&words), "{row} is locked: {:?}", s.words());
        }
        // The system's close: refused, and why said.
        s.close = true;
        s.frame();
        assert!(s.commands.contains(&egui::ViewportCommand::CancelClose), "{:?}", s.commands);
        s.frame();
        assert!(s.shows(&say!("LumaLink.Window.CloseWhileImporting")), "{:?}", s.words());
        // Cancel: the job told to stop, which it does; the window says so and can close again.
        s.press(Role::Button, Some(&cancel));
        s.wait_for(&say!("LumaLink.Import.Stopped"));
        assert!(!s.app.import.working() && !s.app.update_waits());
        for row in ["LumaLink.Window.ImportDisc", "LumaLink.Window.AddTarget", "LumaLink.Window.SyncTarget"] {
            assert!(s.enabled(&text::say(row, &[])), "{row}: {:?}", s.words());
        }
        s.close = true;
        s.frame();
        assert!(!s.commands.contains(&egui::ViewportCommand::CancelClose), "{:?}", s.commands);
    }

    /// The import's line and Cancel stand in the middle, under Import your disc in Settings and in the card on Home, in
    /// every language and down to the smallest windows, side by side or one under the other. Once Cancel is pressed the
    /// line says that the import is stopping and Cancel stays, greyed, whatever progress still comes, until the import
    /// has stopped (the row stood at the window's left edge, and the last percentage alone stayed: it looked frozen).
    #[test]
    fn the_import_row_is_in_the_middle_and_says_when_it_is_stopping() {
        let _words = in_language("UsEnglish");
        /// `line` and Cancel, checked against the middle `at` and the room from `left` to `right`; whether they are
        /// side by side.
        fn row(s: &Screen, line: &str, at: f32, (left, right): (f32, f32), told: &str) -> bool {
            let words = s.place_of(Role::Label, line);
            let cancel = s.place_of(Role::Button, &say!("LumaLink.Window.Cancel"));
            let both = words.union(cancel);
            assert!((both.center().x - at).abs() <= 1.0, "{told}: the row {both:?} is not in the middle, {at}");
            assert!(both.left() >= left - 0.5 && both.right() <= right + 0.5, "{told}: the row {both:?} is not between {left} and {right}");
            if words.right() <= cancel.left() {
                assert!((words.center().y - cancel.center().y).abs() <= 1.0, "{told}: {words:?} and {cancel:?} are not level");
                return true;
            }
            assert!(words.bottom() <= cancel.top(), "{told}: {words:?} is over {cancel:?}");
            for one in [words, cancel] {
                assert!((one.center().x - at).abs() <= 1.0, "{told}: {one:?} is not in the middle, {at}");
            }
            false
        }
        let (mut beside, mut under) = (0, 0);
        let mut count = |side_by_side: bool| if side_by_side { beside += 1 } else { under += 1 };
        for ((width, height), language) in [(1024.0, 700.0), (640.0, 560.0), (480.0, 420.0), (384.0, 336.0)].into_iter().flat_map(|size| luma_validate::LANGUAGES.map(move |l| (size, l))) {
            text::set_language(language);
            let mut s = Screen::sized(App::with(Session::of(targets::Target::own(), None), std::iter::empty()), width, height);
            for view in [View::Settings, View::Home] {
                // An import that has heard Cancel and is still at the file it was on.
                let (sender, news) = channel();
                sender.send(ImportNews::Progress(4, 100)).unwrap();
                s.app.import = DiscImport::Working(news, (0, 0), Arc::new(AtomicBool::new(false)));
                s.app.view = view;
                let told = format!("{language} {width} x {height}, {}", if view == View::Home { "Home" } else { "Settings" });
                // Where the row has to be: under Import your disc, else in the middle of the window.
                let place = |s: &Screen| {
                    if view == View::Home {
                        return (width / 2.0, (0.0, width));
                    }
                    let import = s.place_of(Role::Button, &say!("LumaLink.Window.ImportDisc"));
                    let next = s.place_of(Role::Button, &say!("LumaLink.Window.AddTarget"));
                    let cancel = s.place_of(Role::Button, &say!("LumaLink.Window.Cancel"));
                    assert!(import.bottom() <= cancel.top() && cancel.bottom() <= next.top(), "{told}: Cancel {cancel:?} is not between {import:?} and {next:?}");
                    (import.center().x, (import.left(), import.right()))
                };
                for _ in 0..3 {
                    s.frame();
                }
                let cancel = say!("LumaLink.Window.Cancel");
                let progress = |percent: u32| say!("LumaLink.Import.Progress", percent = percent);
                let (at, room) = place(&s);
                count(row(&s, &progress(4), at, room, &told));
                assert!(s.enabled(&cancel), "{told}");
                s.press(Role::Button, Some(&cancel));
                assert!(s.app.import.cancelling(), "{told}: Cancel is heard");
                sender.send(ImportNews::Progress(5, 100)).unwrap();
                for _ in 0..3 {
                    s.frame();
                }
                let (at, room) = place(&s);
                count(row(&s, &say!("LumaLink.Import.Stopping"), at, room, &format!("{told}, stopping")));
                assert!(!s.enabled(&cancel), "{told}: Cancel is greyed");
                assert!(!s.shows(&progress(4)) && !s.shows(&progress(5)), "{told}: {:?}", s.words());
                // Stopped: said in Settings, in the middle too, and Cancel is gone.
                let stopped = say!("LumaLink.Import.Stopped");
                sender.send(ImportNews::Done(Err(stopped.clone()))).unwrap();
                s.frame();
                s.frame();
                assert!(!s.app.import.working() && s.bounds(&cancel).is_empty() && !s.shows(&say!("LumaLink.Import.Stopping")), "{told}: {:?}", s.words());
                if view == View::Settings {
                    let said = s.place_of(Role::Label, &stopped);
                    assert!((said.center().x - at).abs() <= 1.0, "{told}: {said:?} is not in the middle, {at}");
                }
            }
        }
        text::set_language("UsEnglish");
        assert!(beside > 0 && under > 0, "both shapes of the row are tried: {beside} side by side, {under} one under the other");
    }

    /// A job's answer is heard on whatever screen is shown: the import's end on Home, without Settings opened.
    #[test]
    fn the_disc_imports_end_is_heard_away_from_settings() {
        let _words = in_language("UsEnglish");
        let mut app = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
        app.import = DiscImport::start_job(|_| Ok("done".into()));
        let mut s = Screen::new(app);
        for _ in 0..200 {
            s.frame();
            if !s.app.import.working() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(&s.app.import, DiscImport::Said(text, _) if text == "done"));
        assert!(s.app.view == View::Home);
    }

    /// A file dropped while Add mods or the New mod form is open is not taken; one dropped on the explorer leaves it
    /// (its music stopped) for the file's screen.
    #[test]
    fn drops_wait_for_the_dialogs_and_leave_the_explorer() {
        let _words = in_language("UsEnglish");
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("dropped");
        assert!(matches!(jobs::new_mod(&folder, "test.dropped", "Dropped", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let mut s = Screen::new(App::with(Session::of(targets::Target::own(), None), std::iter::empty()));
        s.app.add_menu = true;
        s.drop_on(&folder);
        assert!(s.app.items.is_empty() && s.app.chosen.is_none());
        s.app.add_menu = false;
        s.app.new_form = Some(Default::default());
        s.drop_on(&folder);
        assert!(s.app.items.is_empty() && s.app.chosen.is_none());
        s.app.new_form = None;
        s.app.open_explorer(None);
        s.frame();
        s.drop_on(&folder);
        assert!(s.app.explorer.is_none() && s.app.view == View::Home && s.app.chosen.is_some(), "the explorer left for the mod's screen");
        assert!(s.shows(&say!("LumaLink.Window.Kind.Folder")), "{:?}", s.words());
    }

    /// Esc with Explorer's category list open closes the list only: Explorer stays, the focus on the list's button. The
    /// next Esc goes back (MODQA-073: one Esc did both).
    #[test]
    fn esc_closes_explorers_category_list_before_it_leaves() {
        let _words = in_language("EuGerman");
        // The list shows every kind in its own layer, none under a scroll, in the window's least and at 1024 x 700 on
        // a screen at 150 % (MODQA-073's).
        for (width, height) in [(683.0, 466.0), (480.0, 420.0)] {
            let mut app = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
            app.open_explorer(None);
            let mut s = Screen::sized(app, width, height);
            s.frame();
            s.press(Role::ComboBox, None);
            assert!(s.ctx.memory(|m| m.any_popup_open()), "the list opens: {:?}", s.words());
            for kind in lumalink_core::explore::Kind::ALL {
                let at = s.bounds(&kind.word());
                let shown = at.iter().any(|r| s.in_window(*r) && s.ctx.layer_id_at(r.center()).is_some_and(|l| l.order == egui::Order::Foreground) && s.ctx.layer_id_at(egui::pos2(r.center().x, r.bottom() - 1.0)).is_some_and(|l| l.order == egui::Order::Foreground));
                assert!(shown, "{} is not shown whole in the open list at {width} x {height}: {at:?}", kind.word());
            }
        }
        let mut app = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
        app.open_explorer(None);
        let mut s = Screen::sized(app, 480.0, 420.0);
        s.frame();
        s.press(Role::ComboBox, None);
        assert!(s.ctx.memory(|m| m.any_popup_open()), "the list opens: {:?}", s.words());
        let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        s.events.push(esc.clone());
        s.frame();
        s.frame();
        assert!(!s.ctx.memory(|m| m.any_popup_open()), "Esc closes the list");
        assert!(s.app.view == View::Explorer && s.app.explorer.is_some(), "Explorer stays: {:?}", s.words());
        let combo = s.nodes.iter().find(|(_, n)| n.role() == Role::ComboBox).map(|(id, _)| *id);
        assert!(combo.is_some() && s.focus == combo, "the focus is on the list's button: {:?} {combo:?}", s.focus);
        s.events.push(esc);
        s.frame();
        s.frame();
        assert!(s.app.view != View::Explorer, "the second Esc goes back");
    }

    /// The explorer in the smallest window (480 x 420) in every language: the title, the kinds, the search and Back
    /// whole in the window and apart, the list under them; under 680 points the list and the chosen thing stack, Back
    /// going from the thing to the list and from the list out. In a wide window both stand side by side.
    #[test]
    fn the_explorer_fits_the_smallest_window_in_every_language() {
        let things = || {
            (0..30)
                .map(|n| lumalink_core::explore::Item {
                    name: format!("VeryLongGalaxyNameThatKeepsGoing{n:02}"),
                    detail: "A galaxy with a long description that wraps onto more than one row in a narrow window.".into(),
                    more: vec!["More about it.".into()],
                    table: None,
                    entries: vec![],
                    music: None,
                })
                .collect::<Vec<_>>()
        };
        let _words = in_language("UsEnglish");
        // The window's least, and a 480 x 420 window on a screen at 125 % (MODQA-058).
        for (width, height, language) in [(480.0, 420.0), (384.0, 336.0), (320.0, 280.0)].into_iter().flat_map(|(w, h)| luma_validate::LANGUAGES.map(move |l| (w, h, l))) {
            text::set_language(language);
            let mut app = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
            app.open_explorer(None);
            app.explorer.as_mut().unwrap().read_as(lumalink_core::explore::Kind::Galaxies, things());
            let mut s = Screen::sized(app, width, height);
            s.frame();
            let back = say!("LumaLink.Window.Back");
            let back_at = s.inside(&back);
            // The kinds: one list to open.
            let place = |n: &Node| n.bounds().map(|b| egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32)));
            let window = egui::Rect::from_min_size(egui::Pos2::ZERO, s.size).expand(0.5);
            let kinds: Vec<egui::Rect> = s.nodes.iter().filter(|(_, n)| n.role() == Role::ComboBox).filter_map(|(_, n)| place(n)).collect();
            assert_eq!(kinds.len(), 1, "{language} {width}: {:?}", s.words());
            assert!(window.contains_rect(kinds[0]), "{language} {width}: the kinds at {:?}", kinds[0]);
            let mut top_controls: Vec<(String, egui::Rect)> = vec![("kinds".into(), kinds[0])];
            let search: Vec<egui::Rect> = s.nodes.iter().filter(|(_, n)| n.role() == Role::TextInput).filter_map(|(_, n)| n.bounds()).map(|b| egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32))).collect();
            assert_eq!(search.len(), 1, "{language} {width}");
            assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, s.size).expand(0.5).contains_rect(search[0]), "{language} {width}: the search at {:?}", search[0]);
            top_controls.push(("search".into(), search[0]));
            for (i, (a, ra)) in top_controls.iter().enumerate() {
                for (b, rb) in &top_controls[i + 1..] {
                    assert!(!ra.shrink(1.0).intersects(rb.shrink(1.0)), "{language} {width}: {a} {ra:?} over {b} {rb:?}");
                }
                assert!(ra.bottom() <= back_at.top(), "{language} {width}: {a} under Back");
            }
            let first = "VeryLongGalaxyNameThatKeepsGoing00";
            let row = s.inside(first);
            assert!(top_controls.iter().all(|(_, r)| r.bottom() <= row.top() + 0.5), "{language} {width}: the list starts under the kinds and the search");
            // Rows whole inside the list's own area (it ends at the bar, above Back): two of them, and at 320 x 280 one
            // (a 480 x 420 px window at 150 %, below the window's least size).
            let list_at = screen::explorer::LIST_AT.with(|at| at.get());
            assert!(row.bottom() <= list_at.bottom() + 0.5 && list_at.bottom() <= back_at.top(), "{language} {width}: the first row {row:?} is not whole in the list {list_at:?}; the kinds and the search end at {}", top_controls.iter().map(|(_, r)| r.bottom()).fold(0.0, f32::max));
            if width > 320.0 {
                let second = s.inside("VeryLongGalaxyNameThatKeepsGoing01");
                assert!(second.bottom() <= list_at.bottom() + 0.5, "{language} {width}: the second row {second:?} is not whole in the list {list_at:?}; first {row:?}; strip {top_controls:?}");
            }
            // Chosen: the thing alone, Copy in sight; Back to the list, then out.
            s.press(Role::Button, Some(first));
            // The thing's name in sight; Copy on its card (scrolled to in a short window), and it works.
            let name_at = s.place_of(Role::Label, first);
            assert!(s.in_window(name_at), "{language} {width}");
            assert_eq!(s.bounds(&say!("LumaLink.Explore.Copy")).len(), 1, "{language} {width}");
            assert!(s.scroll_to(name_at.center(), &say!("LumaLink.Explore.Copy")), "{language} {width}: Copy {:?} can't be scrolled into the window", s.bounds(&say!("LumaLink.Explore.Copy")));
            s.press(Role::Button, Some(&say!("LumaLink.Explore.Copy")));
            assert!(s.shows(&say!("LumaLink.Explore.Copied", name = first)), "{language} {width}: {:?}", s.words());
            assert!(s.bounds("VeryLongGalaxyNameThatKeepsGoing01").is_empty(), "{language} {width}: stacked, the list is not under the thing");
            s.press(Role::Button, Some(&back));
            assert!(s.app.view == View::Explorer && s.app.explorer.is_some(), "{language} {width}");
            s.inside("VeryLongGalaxyNameThatKeepsGoing01");
            s.press(Role::Button, Some(&back));
            assert!(s.app.explorer.is_none() && s.app.view == View::Settings, "{language} {width}");
        }
        // Not stacked, but too narrow for the tabs in one row in some languages: the list starts under all of them.
        let mut wrapped = 0;
        for language in luma_validate::LANGUAGES {
            text::set_language(language);
            let mut app = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
            app.open_explorer(None);
            app.explorer.as_mut().unwrap().read_as(lumalink_core::explore::Kind::Galaxies, things());
            let mut s = Screen::sized(app, 760.0, 560.0);
            s.frame();
            let mut strip: Vec<egui::Rect> = lumalink_core::explore::Kind::ALL.iter().map(|k| s.inside(&k.word())).collect();
            strip.extend(s.nodes.iter().filter(|(_, n)| n.role() == Role::TextInput).filter_map(|(_, n)| n.bounds()).map(|b| egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32))));
            assert_eq!(strip.len(), lumalink_core::explore::Kind::ALL.len() + 1, "{language}: the tabs and the search");
            let (top, bottom) = strip.iter().fold((f32::MAX, 0.0f32), |(t, b), r| (t.min(r.top()), b.max(r.bottom())));
            if bottom - top > 1.5 * strip[0].height() {
                wrapped += 1;
            }
            let row = s.inside("VeryLongGalaxyNameThatKeepsGoing00");
            assert!(bottom <= row.top() + 0.5 && s.in_window(row), "{language}: the first row {row:?}; the tabs and the search end at {bottom}");
        }
        assert!(wrapped > 0, "at 760 points the tabs are one row in every language: the wrap is not tried");
        // Wide: the list and the chosen thing side by side.
        text::set_language("UsEnglish");
        let mut app = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
        app.open_explorer(None);
        app.explorer.as_mut().unwrap().read_as(lumalink_core::explore::Kind::Galaxies, things());
        let mut s = Screen::new(app);
        // Each kind a tab of its own.
        for kind in lumalink_core::explore::Kind::ALL {
            s.inside(&kind.word());
        }
        assert!(!s.nodes.iter().any(|(_, n)| n.role() == Role::ComboBox));
        let search: Vec<egui::Rect> = s.nodes.iter().filter(|(_, n)| n.role() == Role::TextInput).filter_map(|(_, n)| n.bounds()).map(|b| egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32))).collect();
        assert!(search.len() == 1 && s.in_window(search[0]), "the search at 1024 x 700: {search:?}");
        s.press(Role::Button, Some("VeryLongGalaxyNameThatKeepsGoing00"));
        let copy = s.inside(&say!("LumaLink.Explore.Copy"));
        let other = s.inside("VeryLongGalaxyNameThatKeepsGoing01");
        assert!(other.right() < copy.left(), "{other:?} {copy:?}");
        s.press(Role::Button, Some(&say!("LumaLink.Window.Back")));
        assert!(s.app.explorer.is_none());
    }

    /// Home and the Add mods sheet at the smallest sizes, in every language: the window's least (480 x 420) and that
    /// of a 480 x 420 window on a screen at 125 % (384 x 336, MODQA-059): the clock between the round buttons, the hint
    /// in the window; the sheet's title, its first choice and Cancel in the window.
    #[test]
    fn home_and_add_mods_fit_the_smallest_windows() {
        let _words = in_language("UsEnglish");
        // The window's least, a 480 x 420 window at 125 %, and that narrow but tall, where the clock is at its full size.
        for (width, height) in [(480.0, 420.0), (384.0, 336.0), (320.0, 280.0), (384.0, 700.0)] {
            for language in luma_validate::LANGUAGES {
                text::set_language(language);
                // The clock at its widest: 12:58 PM in the 12-hour clock, 12:58 in the others.
                screen::CLOCK_AT.with(|at| at.set(Some(jiff::civil::date(2026, 12, 30).at(12, 58, 0, 0))));
                let mut s = Screen::sized(App::with(Session::of(targets::Target::own(), None), std::iter::empty()), width, height);
                s.frame();
                let time = screen::clock().0;
                let clock = s.bounds(&time);
                assert!(!clock.is_empty(), "{language} {width}: no clock {time} in {:?}", s.words());
                let settings = s.place_of(Role::Button, &say!("LumaLink.Window.Settings"));
                // Add mods: the round button on the bar, level with Settings (the grid's first tile says it too, above or
                // below the bar as the system's font for the language lays it out: lower on macOS in Chinese).
                let level = |r: &egui::Rect| (r.center().y - settings.center().y).abs();
                let add = s.bounds(&say!("LumaLink.Window.Add")).into_iter().min_by(|a, b| level(a).total_cmp(&level(b))).expect("Add mods");
                let (left, right) = if settings.left() < add.left() { (settings, add) } else { (add, settings) };
                assert!(
                    s.in_window(clock[0]) && left.right() <= clock[0].left() && clock[0].right() <= right.left(),
                    "{language} {width}: the clock {:?} is not between the buttons {left:?} {right:?}",
                    clock[0]
                );
                // The hint whole, or its first sentence whole: never cut.
                let (whole, short) = (say!("LumaLink.Window.Drop"), say!("LumaLink.Window.DropShort"));
                let shown = [whole, short].into_iter().find(|t| !s.bounds(t).is_empty());
                match shown {
                    Some(shown) => {
                        let hint = s.place_of(Role::Label, &shown);
                        assert!(s.in_window(hint) && !hint.intersects(settings) && !hint.intersects(add) && !hint.intersects(clock[0]), "{language} {width} x {height}: the hint at {hint:?}, the clock at {:?}", clock[0]);
                    }
                    // No room for the hint even in the date's place: the date, and no cut hint.
                    None => {
                        assert!(![(480.0, 420.0), (384.0, 336.0)].contains(&(width, height)), "{language}: no hint at {width} x {height}");
                        assert!(!s.words().iter().any(|w| w.ends_with("...")), "{language} {width}: {:?}", s.words());
                        assert!(s.shows(&screen::clock().1), "{language} {width}: no date in {:?}", s.words());
                    }
                }
                // The sheet.
                s.app.add_menu = true;
                s.frame();
                s.frame();
                let title = s.place_of(Role::Label, &say!("LumaLink.Window.Add"));
                let cancel = s.place_of(Role::Button, &say!("LumaLink.Window.Cancel"));
                let first = s.place_of(Role::Button, &say!("LumaLink.Window.OpenFiles"));
                for (what, at) in [("title", title), ("Cancel", cancel), ("Open mod files", first)] {
                    assert!(s.in_window(at), "{language} {width}: the sheet's {what} at {at:?}");
                }
                assert!(title.bottom() <= first.top() && first.bottom() <= cancel.top(), "{language} {width}");
            }
        }
        screen::CLOCK_AT.with(|at| at.set(None));
        // The hint names modpacks in its short form too (MODQA-057), which is the start of the whole one.
        text::set_language("UsEnglish");
        let s = Screen::new(App::with(Session::of(targets::Target::own(), None), std::iter::empty()));
        assert!(s.words().iter().any(|w| w.starts_with("Drop a mod or modpack here")), "{:?}", s.words());
        for language in luma_validate::LANGUAGES {
            text::set_language(language);
            assert!(say!("LumaLink.Window.Drop").starts_with(&say!("LumaLink.Window.DropShort")), "{language}");
        }
        text::set_language("UsEnglish");
    }

    /// The window keeps its tiles and the language chosen in its Settings in its data folder, and has them again at
    /// the next start (MODQA-061); a kept tile whose file is gone is left out.
    #[test]
    fn the_tiles_and_the_language_are_there_at_the_next_start() {
        let _words = in_language("UsEnglish");
        let keep = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("kept");
        assert!(matches!(jobs::new_mod(&folder, "test.kept", "Kept", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let kept = || lumalink_core::update::Settings::load_from(keep.path());
        let mut app = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
        app.restore(keep.path().to_path_buf());
        let mut s = Screen::new(app);
        s.drop_on(&folder);
        assert_eq!(kept().window_tiles, std::slice::from_ref(&folder));
        s.button("LumaLink.Window.Menu");
        s.button("LumaLink.Window.Settings");
        s.button("LumaLink.Window.Language");
        s.press(Role::Button, Some(words::name("EuGerman")));
        assert_eq!(kept().window_language.as_deref(), Some("EuGerman"));
        text::set_language("UsEnglish");
        // The next start: the tile again; one whose file is gone left out.
        let mut settings = kept();
        settings.window_tiles.push(dir.path().join("gone.luma"));
        settings.save_to(keep.path()).unwrap();
        let mut next = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
        next.restore(keep.path().to_path_buf());
        assert_eq!(next.items.iter().map(|i| i.path.clone()).collect::<Vec<_>>(), std::slice::from_ref(&folder));
        // Taken off the list: kept so.
        let mut s = Screen::new(next);
        s.app.items.clear();
        s.frame();
        assert!(kept().window_tiles.is_empty());
        assert_eq!(kept().window_language.as_deref(), Some("EuGerman"), "the language stays");
    }

    /// A mod of loose files converted before the disc is imported: both of the window's conversions say that they wait
    /// for the player's game and where to give it, in amber, in every language, and write nothing (it said "nothing of
    /// it can be used by the game", as of a mod that is refused).
    #[test]
    fn a_mod_of_loose_files_is_told_to_wait_for_the_game() {
        let _words = in_language("UsEnglish");
        let dir = tempfile::tempdir().unwrap();
        let loose = dir.path().join("loose");
        std::fs::create_dir(&loose).unwrap();
        std::fs::write(loose.join("Kuribo.arc"), b"made up").unwrap();
        let session = Session::of(targets::Target::own(), None);
        let (folder, luma) = (dir.path().join("made"), dir.path().join("made.luma"));
        for language in luma_validate::LANGUAGES {
            text::set_language(language);
            for job in [Job::Convert { folder: folder.clone(), accept_losses: false }, Job::MakeLuma { luma: luma.clone(), accept_losses: true }] {
                let (lines, made) = run(job, &loose, &Inputs::none(), &session, &|_| {}).unwrap();
                let said: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
                assert_eq!(said, [say!("LumaLink.Convert.NeedsGame", path = loose.display(), files = "Kuribo.arc"), say!("LumaLink.Window.GiveGame")], "{language}");
                assert!(screen::mark_of(&lines) == Some(Mark::Warn) && made.is_none() && !folder.exists() && !luma.exists(), "{language}");
            }
        }
        text::set_language("UsEnglish");
    }

    /// A character mod's folder is beside its model whatever is there already: with `hero mod` to `hero mod 99` taken
    /// it was the empty path, and the mod was made in the program's current folder.
    #[test]
    fn a_character_mod_is_made_beside_its_model_when_its_names_are_taken() {
        let place = tempfile::tempdir().unwrap();
        assert_eq!(character_folder(place.path(), "hero"), place.path().join("hero mod"));
        std::fs::create_dir(place.path().join("hero mod")).unwrap();
        for n in 2..100 {
            std::fs::create_dir(place.path().join(format!("hero mod {n}"))).unwrap();
        }
        let folder = character_folder(place.path(), "hero");
        assert_eq!(folder, place.path().join("hero mod 100"));
        assert!(!folder.exists());
    }

    struct Screen {
        ctx: egui::Context,
        app: App,
        nodes: Vec<(NodeId, Node)>,
        events: Vec<egui::Event>,
        dropped: Vec<egui::DroppedFile>,
        size: egui::Vec2,
        /// The system asks the window to close in the next frame (its close button).
        close: bool,
        /// What the window told the system in the last frame (close, cancel a close).
        commands: Vec<egui::ViewportCommand>,
        /// The control with the keyboard focus after the last frame.
        focus: Option<NodeId>,
    }

    impl Screen {
        fn new(app: App) -> Screen {
            Screen::sized(app, 1024.0, 700.0)
        }

        fn sized(app: App, width: f32, height: f32) -> Screen {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            look::setup(&ctx);
            let mut screen = Screen { ctx, app, nodes: vec![], events: vec![], dropped: vec![], size: egui::vec2(width, height), close: false, commands: vec![], focus: None };
            screen.frame();
            screen
        }

        /// One frame of the window at its size, with what was dropped and pressed since the last.
        /// Turns the wheel over `at` until the control `name` is in the window; whether it got there.
        fn scroll_to(&mut self, at: egui::Pos2, name: &str) -> bool {
            for _ in 0..60 {
                if self.bounds(name).first().is_some_and(|r| self.in_window(*r)) {
                    return true;
                }
                self.events.push(egui::Event::PointerMoved(at));
                self.events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -40.0), modifiers: egui::Modifiers::NONE });
                self.frame();
            }
            false
        }

        fn frame(&mut self) {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                events: std::mem::take(&mut self.events),
                dropped_files: std::mem::take(&mut self.dropped),
                ..Default::default()
            };
            if std::mem::take(&mut self.close) {
                input.viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { events: vec![egui::ViewportEvent::Close], ..Default::default() });
            }
            let app = &mut self.app;
            let out = self.ctx.run(input, |ctx| app.ui(ctx));
            self.commands = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
            if let Some(update) = out.platform_output.accesskit_update {
                self.nodes = update.nodes;
                self.focus = Some(update.focus);
            }
        }

        /// Where each control or label named `name` is, in points.
        fn bounds(&self, name: &str) -> Vec<egui::Rect> {
            self.nodes
                .iter()
                .filter(|(_, n)| n.label().or(n.value()) == Some(name))
                .filter_map(|(_, n)| n.bounds())
                .map(|b| egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32)))
                .collect()
        }

        /// The one place of `name`, which must be shown once and whole in the window.
        fn inside(&self, name: &str) -> egui::Rect {
            let found = self.bounds(name);
            assert_eq!(found.len(), 1, "{name}: {found:?} in {:?}", self.words());
            let window = egui::Rect::from_min_size(egui::Pos2::ZERO, self.size).expand(0.5);
            assert!(window.contains_rect(found[0]), "{name} at {:?} is not in the {:?} window", found[0], self.size);
            found[0]
        }

        /// Where the one control or label of `role` named `name` is.
        fn place_of(&self, role: Role, name: &str) -> egui::Rect {
            let found: Vec<egui::Rect> = self
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == role && n.label().or(n.value()) == Some(name))
                .filter_map(|(_, n)| n.bounds())
                .map(|b| egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32)))
                .collect();
            assert_eq!(found.len(), 1, "{role:?} {name}: {found:?} in {:?}", self.words());
            found[0]
        }

        fn in_window(&self, rect: egui::Rect) -> bool {
            egui::Rect::from_min_size(egui::Pos2::ZERO, self.size).expand(0.5).contains_rect(rect)
        }

        /// Whether the control named `name` can be pressed.
        fn enabled(&self, name: &str) -> bool {
            self.nodes.iter().any(|(_, n)| n.label() == Some(name) && !n.is_disabled())
        }

        /// Every word the window shows: its controls' names and its labels' text.
        fn words(&self) -> Vec<String> {
            self.nodes.iter().filter_map(|(_, n)| n.label().or(n.value()).map(str::to_string)).collect()
        }

        fn shows(&self, text: &str) -> bool {
            self.words().iter().any(|w| w.contains(text))
        }

        fn drop_on(&mut self, path: &Path) {
            self.dropped.push(egui::DroppedFile { path: Some(path.to_path_buf()), ..Default::default() });
            self.frame();
        }

        /// The first enabled control of `role` whose name is `name` (any name for None), clicked as a screen reader
        /// clicks it.
        fn press(&mut self, role: Role, name: Option<&str>) {
            let Some((id, _)) = self.nodes.iter().find(|(_, n)| n.role() == role && !n.is_disabled() && name.is_none_or(|w| n.label() == Some(w))) else {
                panic!("no {role:?} {name:?} to press in {:?}", self.words())
            };
            self.events.push(egui::Event::AccessKitActionRequest(ActionRequest { action: Action::Click, target: *id, data: None }));
            // The press is taken in this frame; what it changed is drawn in the next.
            self.frame();
            self.frame();
        }

        fn button(&mut self, row: &str) {
            self.press(Role::Button, Some(&text::say(row, &[])));
        }

        /// Frames until the window shows `text` (a job runs on a thread of its own), for at most a minute.
        fn wait_for(&mut self, text: &str) {
            for _ in 0..1200 {
                self.frame();
                if self.shows(text) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            panic!("the window never showed {text:?}: {:?}", self.words());
        }
    }

    /// A job the system ended with the last LumaLink (its job file left): the next window shows its mod with that said
    /// (M-165).
    #[test]
    fn a_job_the_last_window_did_not_finish_is_said() {
        let _words = in_language("UsEnglish");
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("cut");
        assert!(matches!(jobs::new_mod(&folder, "test.cut", "Cut", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let running = dir.path().join(lumalink_core::running::RUNNING_FOLDER);
        std::fs::create_dir_all(&running).unwrap();
        std::fs::write(running.join("4242-0.txt"), format!("pack\n{}", folder.display())).unwrap();
        let mut app = App::with(Session::of(targets::Target::own(), None), std::iter::empty());
        app.add_stopped(lumalink_core::running::left_over(Some(dir.path())));
        let mut s = Screen::new(app);
        s.drop_on(&folder);
        assert!(s.shows(&say!("LumaLink.Window.StoppedLastTime")), "{:?}", s.words());
    }

    /// The New mod form makes a mod from each template with the id it gives when none is typed (a library's one word),
    /// and lists what it made: a modpack's member as a mod folder and its pack as a modpack.
    #[test]
    fn the_new_mod_form_makes_a_mod_from_every_template() {
        let _words = in_language("UsEnglish");
        let dir = tempfile::tempdir().unwrap();
        for template in lumalink_core::templates::NAMES {
            let name = format!("Moon {template}");
            let id = template_id(template, &name);
            let folder = dir.path().join(template);
            let made = jobs::new_from(&folder, template, &id, &name, "One line.", &["Me".into()]).unwrap();
            assert!(matches!(made, NewMod::Made(_)), "{template} ({id})");
            let listed = made_folders(template, &folder);
            let kinds: Vec<bool> = listed.iter().map(|f| matches!(Kind::of(f), Kind::Folder)).collect();
            if template == "modpack" {
                assert_eq!(listed.len(), 2, "{listed:?}");
                assert!(kinds[0], "{listed:?}");
                assert!(matches!(Kind::of(&listed[1]), Kind::Modpack), "{listed:?}");
            } else {
                assert_eq!(listed, vec![folder.clone()]);
                assert!(kinds[0], "{template}");
            }
            assert!(!template_label(template).is_empty());
        }
        assert_eq!(template_id("library", "Moon tools 2"), "moontools2");
        assert_eq!(template_id("blank", "Moon tools 2"), "moon-tools-2");
    }

    #[test]
    fn a_person_works_on_a_mod_in_the_window() {
        let _words = in_language("UsEnglish");
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("round");
        assert!(matches!(jobs::new_mod(&folder, "test.round", "Round", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let mut s = Screen::new(App::with(Session::of(targets::Target::own(), None), std::iter::empty()));
        // Nothing yet: the home screen says what to do, with Settings and Add mods on its bar.
        assert!(s.shows(&say!("LumaLink.Window.Drop")), "{:?}", s.words());
        assert!(s.shows(&say!("LumaLink.Window.Settings")) && s.shows(&say!("LumaLink.Window.Add")), "{:?}", s.words());

        // The folder dropped: its own screen, its kind and its jobs.
        s.drop_on(&folder);
        assert!(s.shows(&folder.display().to_string()) && s.shows(&say!("LumaLink.Window.Kind.Folder")), "{:?}", s.words());
        for row in ["LumaLink.Window.Check", "LumaLink.Window.Pack", "LumaLink.Window.Install", "LumaLink.Window.Play", "LumaLink.Window.Menu"] {
            assert!(s.shows(&text::say(row, &[])), "{row}: {:?}", s.words());
        }
        // Check: the library's report on the window's own inputs, its count line shown.
        s.button("LumaLink.Window.Check");
        let expected = jobs::summary_line(&jobs::validate(&folder, &s.app.inputs()).unwrap());
        s.wait_for(&expected);

        // Pack: the .luma written beside the folder, named in the window.
        s.button("LumaLink.Window.Pack");
        // Done: the .luma can be opened on its own screen (the button's own words name a .luma too).
        s.wait_for(&say!("LumaLink.Window.OpenMade"));
        let luma = std::fs::read_dir(dir.path()).unwrap().filter_map(|e| e.ok().map(|e| e.path())).find(|p| p.extension().is_some_and(|x| x == "luma")).expect("a .luma beside the folder");
        assert!(s.shows(&luma.display().to_string()), "{:?}", s.words());

        // No Nebula installed: Install and Play cannot be pressed, and the screen says why and what to do.
        let why = s.app.session.link.refusal().expect("no Nebula in the test");
        assert!(s.shows(&why), "{:?}", s.words());

        // Menu: home, the folder's tile there by the mod's own name (luma.json's, not the folder's: MODQA-050).
        s.button("LumaLink.Window.Menu");
        assert!(s.words().iter().any(|w| w == "Round") && !s.words().iter().any(|w| w == "round") && !s.shows(&say!("LumaLink.Window.Kind.Folder")), "{:?}", s.words());

        // The .luma dropped: its own screen; List gives its entries.
        s.drop_on(&luma);
        assert!(s.shows(&say!("LumaLink.Window.Kind.Luma")), "{:?}", s.words());
        s.button("LumaLink.Window.List");
        s.wait_for("luma.json");
        let luma_name = luma.file_name().unwrap().to_string_lossy().into_owned();

        // Another language from Settings: Settings, Language, German; the words are German at the next frame, the
        // list goes back to Settings, and Back to home.
        let english = say!("LumaLink.Window.List");
        s.button("LumaLink.Window.Menu");
        s.button("LumaLink.Window.Settings");
        s.button("LumaLink.Window.Language");
        assert!(s.shows(words::name("EuGerman")), "{:?}", s.words());
        s.press(Role::Button, Some(words::name("EuGerman")));
        assert_eq!(text::language(), "EuGerman");
        assert!(s.shows(&say!("LumaLink.Window.Language")) && !s.shows(words::name("EuDutch")), "{:?}", s.words());
        s.button("LumaLink.Window.Back");
        // The .luma's tile, by its name: its jobs in German.
        s.press(Role::Button, Some(&luma_name));
        let german = say!("LumaLink.Window.List");
        assert_ne!(english, german);
        assert!(s.shows(&german) && !s.shows(&english), "{:?}", s.words());
        // Back to English the same way.
        s.button("LumaLink.Window.Menu");
        s.button("LumaLink.Window.Settings");
        s.button("LumaLink.Window.Language");
        s.press(Role::Button, Some(words::name("UsEnglish")));
        assert_eq!(text::language(), "UsEnglish");
        s.button("LumaLink.Window.Back");

        // Both taken off the list from their own screens: home says what to do again.
        for name in [luma_name.as_str(), "Round"] {
            s.press(Role::Button, Some(name));
            s.button("LumaLink.Window.Remove");
            assert!(!s.shows(name), "{name}: {:?}", s.words());
        }
        assert!(s.shows(&say!("LumaLink.Window.Drop")), "{:?}", s.words());
    }

    /// N-4061: the window's new mod is made in one folder of the place chosen, whatever its name: a name with characters
    /// no system's file names take (a colon, a slash), dots or spaces at its end, or a Windows device's name. Before, the
    /// folder was the name as typed: "Galaxy: Remix" failed with the system's words, "A/B" made two folders.
    /// The id the New mod form makes from a name is one the build takes (build.rs id_ok, L206): a name Windows
    /// keeps (`Con`, `COM1`) gets `-mod` after it.
    #[test]
    fn a_new_mods_id_from_its_name_is_always_one_the_build_takes() {
        assert_eq!(id_from("", "Con"), "con-mod");
        assert_eq!(id_from("", "COM1"), "com1-mod");
        assert_eq!(id_from("", "Lpt9 Port"), "lpt9-port");
        assert_eq!(id_from("", "Coin Rush"), "coin-rush");
        assert_eq!(id_from("character.", "Con"), "character.con");
        for name in ["Con", "aux", "nul", "com1", "LPT3", "x", "", "..", "a.b."] {
            let id = id_from("", name);
            let first = id.split('.').next().unwrap_or("");
            let kept = matches!(first, "con" | "prn" | "aux" | "nul") || (first.len() == 4 && (first.starts_with("com") || first.starts_with("lpt")) && first.as_bytes()[3].is_ascii_digit());
            assert!(!kept && id.len() >= 3 && !id.contains("..") && !id.ends_with('.'), "{name:?} -> {id:?}");
        }
    }

    #[test]
    fn a_new_mods_folder_is_one_folder_whatever_its_name() {
        let cases = [
            ("Moon jump", "Moon jump"),
            ("Galaxy: Remix", "Galaxy Remix"),
            (r"A/B\C", "A B C"),
            ("../up", ".. up"),
            ("What?  *Really*", "What Really"),
            ("Ends in dots...", "Ends in dots"),
            ("con", "con mod"),
            ("Com1.galaxy", "Com1.galaxy mod"),
            ("COM10", "COM10"),
            ("..", "mod"),
            ("\t", "mod"),
            ("スーパーマリオ", "スーパーマリオ"),
        ];
        for (name, folder) in cases {
            assert_eq!(screen::folder_name(name), folder, "{name:?}");
            let place = tempfile::tempdir().unwrap();
            let made = place.path().join(screen::folder_name(name));
            std::fs::create_dir(&made).unwrap_or_else(|e| panic!("{name:?}: {e}"));
            assert_eq!(made.parent(), Some(place.path()), "{name:?}");
            assert_eq!(std::fs::read_dir(place.path()).unwrap().count(), 1, "{name:?}");
        }
    }
}
