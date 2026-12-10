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
use std::sync::mpsc::{channel, Receiver, Sender};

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
                            match session.target.folder.as_deref().and_then(dev::toolkit) {
                                Some(kit) => {
                                    lines.push(Line::words(say!("LumaLink.Run.Toolkit", file = kit.display()), SOFT));
                                    plan.mandatory.push(kit);
                                }
                                None => lines.push(Line::words(say!("LumaLink.Run.NoToolkit"), AMBER)),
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
    /// The bytes done and the whole as they come, then the answer.
    Working(Receiver<ImportNews>, (u64, u64)),
    /// What came of it, and its colour.
    Said(String, Color32),
}

enum ImportNews {
    Progress(u64, u64),
    Done(Result<String, String>),
}

impl DiscImport {
    fn start(target: targets::Target, disc: PathBuf) -> DiscImport {
        let (sender, news) = channel();
        std::thread::spawn(move || {
            let progress = sender.clone();
            let mut told = std::time::Instant::now();
            let done = targets::import_disc(&target, &disc, &mut |done, whole| {
                if told.elapsed().as_millis() >= 200 {
                    told = std::time::Instant::now();
                    let _ = progress.send(ImportNews::Progress(done, whole));
                }
                true
            });
            let said = done.map(|made| say!("LumaLink.Import.Done", name = target.name(), game = made.game_id, path = made.pak.display()));
            let _ = sender.send(ImportNews::Done(said.map_err(|e| format!("{e:#}"))));
        });
        DiscImport::Working(news, (0, 0))
    }

    /// The news since the last frame; true when the import ended.
    fn poll(&mut self) -> bool {
        let DiscImport::Working(news, at) = self else { return false };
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
        let added: Vec<u64> = paths.map(|p| app.add(p)).collect();
        // One path given opens its screen.
        if let [one] = added[..] {
            app.chosen = Some(one);
        }
        app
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
            let mut app = App::with(session, std::env::args_os().skip(1).map(PathBuf::from));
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
    }

    impl Screen {
        fn new(app: App) -> Screen {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            look::setup(&ctx);
            let mut screen = Screen { ctx, app, nodes: vec![], events: vec![], dropped: vec![] };
            screen.frame();
            screen
        }

        /// One frame of the window at its first size, with what was dropped and pressed since the last.
        fn frame(&mut self) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 700.0))),
                events: std::mem::take(&mut self.events),
                dropped_files: std::mem::take(&mut self.dropped),
                ..Default::default()
            };
            let app = &mut self.app;
            let out = self.ctx.run(input, |ctx| app.ui(ctx));
            if let Some(update) = out.platform_output.accesskit_update {
                self.nodes = update.nodes;
            }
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
        text::set_language("UsEnglish");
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
        text::set_language("UsEnglish");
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
        text::set_language("UsEnglish");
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
