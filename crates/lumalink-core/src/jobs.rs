// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! LumaLink's jobs, for its command line and its window alike: each takes paths and inputs and returns what
//! came of it as data, its words in the chosen language. Neither front end has logic of its own: the command line
//! prints what a job returns, the window shows it.

use crate::installed::Installed;
use crate::{character, luma_file, say, text, update};
use anyhow::{bail, Context, Result};
use luma_validate::names::Names;
use luma_validate::{Finding, Level, Report};
use nebula_import::store_view::PakStore;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What the validator is given beyond the mod itself. Each input left out keeps its rules from running, and each such
/// rule is named in the report (docs/modding/format/validator.md, section 2).
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    /// The game's self-description folder (`versions/<v>/luma`): function rows, types, placement facts.
    pub names: Option<PathBuf>,
    /// The platforms to check the code for; all nine when empty.
    pub platforms: Vec<String>,
    /// The imported game (Nebula's game.pak), for the rules on layer files and patches.
    pub game: Option<PathBuf>,
    /// Leave the installed game out: what `game` and `names` do not name is not given.
    pub no_installed: bool,
    /// The Nebula release a mod's own `nebula` range is checked against (L803): the chosen target's first release;
    /// this LumaLink's own when none is given.
    pub nebula: Option<String>,
    /// LumaLink's mod folder: the mods (folders and .luma files) a mod's `needs` are found in (docs/modding/format/validator.md,
    /// "the other mods"). None: each need is looked for where its build finds it (`needed_mods`); one found nowhere is not checked, and the report says so.
    pub mods: Option<PathBuf>,
}

impl Inputs {
    /// No game at all: only the rules that need none run.
    pub fn none() -> Self {
        Self { names: None, platforms: vec![], game: None, no_installed: true, nebula: None, mods: None }
    }

    /// These inputs with the session's game files and self-description folder (the installed game's when it is ready
    /// for the target, else the target's own) in place of the ones not named.
    pub fn resolved(&self, session: &crate::targets::Session) -> Inputs {
        let mut out = self.clone();
        if out.nebula.is_none() {
            out.nebula = Some(session.target.manifest.min_nebula.clone());
        }
        if self.no_installed || (self.game.is_some() && self.names.is_some()) {
            return out;
        }
        if out.game.is_none() {
            out.game = session.game();
        }
        if out.names.is_none() {
            out.names = session.names();
        }
        out
    }
}

/// The mods of LumaLink's mod folder as the validator takes the other installed mods: each folder with a luma.json and
/// each .luma file in it, on, by what its own check says it is (a mod whose luma.json does not read is left out, and
/// its needers find it missing), with what that check found it touches, as the game takes them from each mod's kept
/// report (the files and cells it changes, the data schemas a library gives). The mod being checked is left out of its
/// own list.
pub fn mod_folder(folder: &Path, checked: &Path) -> Result<Vec<luma_validate::Installed>> {
    let entries = std::fs::read_dir(folder).with_context(|| say!("LumaLink.CannotRead", path = folder.display()))?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    let same = |p: &Path| std::fs::canonicalize(p).ok().is_some_and(|a| std::fs::canonicalize(checked).ok().is_some_and(|b| a == b));
    let mut out = Vec::new();
    for p in paths {
        let source = if p.is_dir() && p.join("luma.json").is_file() {
            luma_validate::Source::Folder(&p)
        } else if p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("luma")) {
            luma_validate::Source::File(&p)
        } else {
            continue;
        };
        if same(&p) {
            continue;
        }
        let report = luma_validate::validate(&luma_validate::Input { source, game: None, installed: &[], platforms: &[], options: None, position: None });
        if let Some(a) = report.about {
            let file = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            out.push(luma_validate::Installed { id: a.id, version: a.version, on: true, file, conflicts: a.conflicts, needs: a.needs, touches: report.touches });
        }
    }
    Ok(out)
}

/// With no mod folder given, the mods the mod at `mod_path` needs, found where its build finds them
/// ([`crate::build::needed_folder`]: beside it, the installed game's mods, the mods the game comes with). A need found
/// nowhere is left out, and the validator says it is not checked.
fn needed_mods(mod_path: &Path, inputs: &Inputs) -> Vec<luma_validate::Installed> {
    let manifest = if mod_path.is_dir() { std::fs::read(mod_path.join("luma.json")).ok() } else { crate::luma_file::read_entry(mod_path, "luma.json").ok() };
    found_mods(mod_path, &manifest.map(|b| needs_of(&b)).unwrap_or_default(), inputs)
}

/// The ids a luma.json's `needs` name; none when it does not read.
pub(crate) fn needs_of(manifest: &[u8]) -> Vec<String> {
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(manifest) else { return Vec::new() };
    json.get("needs").and_then(|n| n.as_array()).into_iter().flatten().filter_map(|n| n.get("id")?.as_str().map(str::to_string)).collect()
}

/// The mods of `ids`, each found where the build of the mod at `mod_path` finds it, as the validator takes the other
/// installed mods. One found nowhere is left out.
pub(crate) fn found_mods(mod_path: &Path, ids: &[String], inputs: &Inputs) -> Vec<luma_validate::Installed> {
    let shipped = inputs.names.as_ref().map(|n| n.join("mods")).filter(|p| p.is_dir());
    let places = crate::build::Places { mods: None, no_installed: inputs.no_installed, shipped: shipped.as_deref() };
    let mut out = Vec::new();
    for id in ids {
        let Some(folder) = crate::build::needed_folder(mod_path, id, places) else { continue };
        let report = luma_validate::validate(&luma_validate::Input { source: luma_validate::Source::Folder(&folder), game: None, installed: &[], platforms: &[], options: None, position: None });
        if let Some(a) = report.about {
            let file = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            out.push(luma_validate::Installed { id: a.id, version: a.version, on: true, file, conflicts: a.conflicts, needs: a.needs, touches: report.touches });
        }
    }
    out
}

/// Why the folder of the game's function rows and types file does not read, in the chosen language.
pub fn rows_error(folder: &Path, e: luma_validate::names::RowsError) -> anyhow::Error {
    use luma_validate::names::RowsError;
    let rows = || say!("LumaLink.RowsDoNotRead", folder = folder.display());
    match e {
        RowsError::Read { path, error } => anyhow::Error::new(error).context(say!("LumaLink.CannotRead", path = path.display())).context(rows()),
        RowsError::Line { path, line } => anyhow::anyhow!(say!("LumaLink.Rows.BadLine", path = path.display(), line = line)).context(rows()),
        RowsError::Types { path, error } => anyhow::anyhow!(say!("LumaLink.Rows.BadTypes", path = path.display(), why = error)),
    }
}

/// The validator on a folder or a .luma with exactly the inputs given (resolve them first for the installed game's),
/// then the mod's effects and its source files at game paths cooked as the game's start cooks them.
pub fn validate(path: &Path, inputs: &Inputs) -> Result<Report> {
    validate_as(path, path, inputs)
}

/// `validate` on `path` standing for the mod at `mod_path`: the written .luma of a folder is that folder's mod, so the
/// folder, when it sits in the mod folder, is not another installed mod.
/// What the validator checks a mod against, read from `inputs`: the self-description and the game files, each when
/// given, the Nebula release always, and the platforms.
pub(crate) struct Checked {
    names: Option<Names>,
    store: Option<PakStore>,
    nebula: luma_validate::semver::Version,
    platforms: Vec<&'static str>,
}

impl Checked {
    pub(crate) fn read(inputs: &Inputs) -> Result<Checked> {
        let mut platforms = Vec::new();
        for p in &inputs.platforms {
            match luma_validate::PLATFORMS.iter().find(|known| **known == p.as_str()) {
                Some(known) => platforms.push(*known),
                None => bail!(say!("LumaLink.UnknownPlatform", value = p, list = luma_validate::PLATFORMS.join(", "))),
            }
        }
        // None named: the platforms the game runs on, as `build` makes by default, so a default build checks clean
        // (MODQA-021); a mod's code for another is checked when that platform is named.
        if platforms.is_empty() {
            platforms = luma_validate::target::MOD_PLATFORMS.to_vec();
        }
        let names = match &inputs.names {
            Some(folder) => Some(Names::from_rows_folder(folder, 1).map_err(|e| rows_error(folder, e))?),
            None => None,
        };
        let store = match &inputs.game {
            Some(pak) => {
                // Its header first, in the player's language: a store that is not one, or of another version, by name.
                let mut file = std::fs::File::open(pak).with_context(|| say!("LumaLink.CannotRead", path = pak.display()))?;
                crate::game_store::header(&mut file, pak)?;
                Some(PakStore::open(pak).with_context(|| say!("LumaLink.Store.Not", path = pak.display()))?)
            }
            None => None,
        };
        // The Nebula release is always known (the chosen target's, else this LumaLink's own), so a mod's `nebula`
        // range (L803) is checked with no game files; every other rule reads the self-description, the store or the
        // region, each absent until given.
        let nebula = luma_validate::semver::Version::parse(&inputs.nebula.clone().unwrap_or_else(|| crate::targets::RELEASE.to_string())).expect("a version");
        Ok(Checked { names, store, nebula, platforms })
    }

    pub(crate) fn game(&self) -> luma_validate::Game<'_> {
        luma_validate::Game {
            nebula: self.nebula.clone(),
            // The game the mod is checked against: its program, when the store says it.
            region: self.store.as_ref().map(PakStore::game_id),
            extra_languages: &[],
            // LumaLink checks for every device: no device's features narrow it.
            device_features: None,
            names: self.names.as_ref(),
            store: self.store.as_ref().map(|s| s as &dyn luma_validate::Store),
        }
    }

    pub(crate) fn platforms(&self) -> &[&'static str] {
        &self.platforms
    }
}

fn validate_as(path: &Path, mod_path: &Path, inputs: &Inputs) -> Result<Report> {
    let checked = Checked::read(inputs)?;
    let game = Some(checked.game());
    let platforms = checked.platforms();
    let source = if path.is_dir() {
        luma_validate::Source::Folder(path)
    } else if path.is_file() {
        luma_validate::Source::File(path)
    } else {
        bail!(say!("LumaLink.NotFolderOrFile", path = path.display()));
    };
    let others = match &inputs.mods {
        Some(folder) => mod_folder(folder, mod_path)?,
        None => needed_mods(mod_path, inputs),
    };
    let mut report = luma_validate::validate(&luma_validate::Input { source, game: game.as_ref(), installed: &others, platforms, options: None, position: None });
    if inputs.mods.is_none() {
        // With no mod folder a need cannot be found: L800's "missing" is not checked, not an error of the mod.
        let missing = |f: &Finding| f.code == 800 && f.args.iter().any(|(name, value)| *name == "found" && matches!(value, luma_validate::Arg::Phrase(p) if *p == "Need.Missing"));
        let places = report.findings.iter().filter(|f| missing(f)).count() as u32;
        if places > 0 {
            report.findings.retain(|f| !missing(f));
            report.not_checked.push(luma_validate::NotChecked { code: 800, because: "Missing.ModFolder", places });
            report.not_checked.sort();
        }
    }
    // The mod's effects, cooked as the game's start check cooks them (docs/modding/content/effects.md, section 7).
    let id = report.about.as_ref().map(|a| a.id.clone());
    match crate::effects_check::findings(path, inputs.game.as_deref(), id.as_deref()) {
        Ok(found) => report.findings.extend(found),
        // A mod the validator already refuses (a broken .luma) is said by its findings.
        Err(_) if !report.passed() => {}
        Err(error) => return Err(error),
    }
    // The mod's source files at game paths, cooked as the game's start cooks them (L304, L804). A stage row's
    // arguments by name are read from the game's placement facts in the self-description folder (docs/modding/content/stages.md, section 1).
    if let Some(folder) = &inputs.names {
        nebula_import::cook::placement_args::use_file(folder);
        // A shader material's code is compiled as the game compiles it: with the dxc Nebula installs in the version
        // folder that holds this self-description folder, or one beside LumaLink. With none, a note says so (L804).
        let own = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
        let version = folder.parent().map(Path::to_path_buf);
        let beside: Vec<&Path> = [own.as_deref(), version.as_deref()].into_iter().flatten().collect();
        let found = nebula_import::cook::surface_shader::find_compiler(&beside);
        *nebula_import::cook::surface_shader::CHECK_COMPILER.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
    }
    match crate::files_check::findings(path, inputs.game.as_deref(), id.as_deref()) {
        Ok(found) => report.findings.extend(found),
        Err(_) if !report.passed() => {}
        Err(error) => return Err(error),
    }
    // Without the game the files are not cooked: said as not checked, one place for each file of files/ and assets/
    // (the game always cooks them at its start).
    let places = u32::try_from(report.touches.replaces.len() + report.touches.assets.len()).unwrap_or(u32::MAX);
    if inputs.game.is_none() && places > 0 {
        report.not_checked.push(luma_validate::NotChecked { code: 804, because: "Missing.Store", places });
        report.not_checked.sort();
    }
    Ok(report)
}

/// A finding's file with its line and column, as editors read them (`file:line:column`).
pub fn place(f: &Finding) -> String {
    match (f.line, f.column) {
        (Some(l), Some(c)) => format!("{}:{l}:{c}", f.file),
        (Some(l), None) => format!("{}:{l}", f.file),
        _ => f.file.clone(),
    }
}

/// A finding's level in words.
pub fn level(f: &Finding) -> String {
    if f.level == Level::Error { say!("LumaLink.Level.Error") } else { say!("LumaLink.Level.Note") }
}

/// A finding as one line: its level and code, then the validator's message, which names the mod and the file itself
/// (its template, as the Mods screen shows it). A line and column the template does not show follow it.
pub fn finding_line(f: &Finding) -> String {
    let message = luma_validate::message(f, text::language());
    let template = luma_validate::phrase(&format!("L{}", f.code), "UsEnglish");
    if f.line.is_some() && !template.contains("{line}") {
        say!("LumaLink.FindingAt", level = level(f), code = f.code, message = message, place = place(f))
    } else {
        say!("LumaLink.Finding", level = level(f), code = f.code, message = message)
    }
}

/// A whole report as lines: each finding, each rule not checked with why and where, then the count.
pub fn report_lines(report: &Report) -> Vec<String> {
    let mut lines: Vec<String> = report.findings.iter().map(finding_line).collect();
    for n in &report.not_checked {
        let because = luma_validate::phrase(n.because, text::language());
        let message = say!("LumaLink.Places", because = because, places = n.places);
        lines.push(say!("LumaLink.Finding", level = say!("LumaLink.Level.NotChecked"), code = n.code, message = message));
    }
    lines.push(summary_line(report));
    lines
}

/// The lines of the check `convert` ends with, its count line naming the mod it checked (`Check of <name>: ...`), so
/// that it is not read as a count of the convert's own notes above it (MODQA-019).
pub fn check_of_lines(report: &Report, name: &str) -> Vec<String> {
    let mut lines = report_lines(report);
    lines.pop();
    lines.push(say!("LumaLink.Convert.CheckOf", name = name, summary = summary_line(report)));
    lines
}

/// The report's count line.
pub fn summary_line(report: &Report) -> String {
    let notes = report.findings.len() - report.errors();
    say!("LumaLink.Summary", errors = report.errors(), notes = notes, unchecked = report.not_checked.len())
}

/// The report for tools: codes, levels and places as data (the same in every language), the messages in the one
/// chosen.
pub fn report_json(report: &Report) -> serde_json::Value {
    let language = text::language();
    let findings: Vec<serde_json::Value> = report
        .findings
        .iter()
        .map(|f| {
            serde_json::json!({
                "code": format!("L{}", f.code),
                "level": if f.level == Level::Error { "error" } else { "note" },
                "mod": f.mod_id, "file": f.file, "line": f.line, "column": f.column, "pointer": f.pointer,
                "message": luma_validate::message(f, language),
            })
        })
        .collect();
    let not_checked: Vec<serde_json::Value> = report
        .not_checked
        .iter()
        .map(|n| serde_json::json!({ "code": format!("L{}", n.code), "because": luma_validate::phrase(n.because, language), "places": n.places }))
        .collect();
    serde_json::json!({
        "validator": format!("{}.{}", report.validator.0, report.validator.1),
        "passed": report.passed(), "findings": findings, "not_checked": not_checked,
    })
}

/// What came of `new`: the folder made, or the validator's refusal of the id or name given (nothing written). A
/// report is boxed in every outcome here: it is some 530 bytes, the other variants a few words.
pub enum NewMod {
    Made(PathBuf),
    Refused(Box<Report>),
}

/// A new mod folder from the blank template ([`new_from`]).
pub fn new_mod(folder: &Path, id: &str, name: &str, summary: &str, authors: &[String]) -> Result<NewMod> {
    new_from(folder, crate::templates::DEFAULT, id, name, summary, authors)
}

/// A new mod folder from a template (`crate::templates`): its luma.json with the template's fields, checked before
/// anything is written, then the template's files. The modpack template makes `pack/` (pack.json and `mods/`) and
/// `members/` (a member's source) instead.
pub fn new_from(folder: &Path, template: &str, id: &str, name: &str, summary: &str, authors: &[String]) -> Result<NewMod> {
    use crate::templates;

    if folder.exists() {
        bail!(say!("LumaLink.AlreadyThere", path = folder.display()));
    }
    let spec = templates::spec(template)?;
    if spec.word_id && !templates::word_id_ok(id) {
        bail!(say!("LumaLink.Template.WordId", id = id));
    }
    // In the order of docs/modding/reference/luma-json.md, so the file reads as the page shows it. The mod is for the
    // Nebula release this LumaLink is made for and those after it.
    let mut fields: Vec<(String, serde_json::Value)> = vec![
        ("format".into(), format!("{}.{}", luma_validate::FORMAT.0, luma_validate::FORMAT.1).into()),
        ("id".into(), id.into()),
        ("version".into(), "0.1.0".into()),
        ("name".into(), name.into()),
        ("summary".into(), summary.into()),
        ("authors".into(), authors.into()),
        ("game".into(), serde_json::json!({ "id": "RMG", "regions": luma_validate::REGIONS })),
        ("nebula".into(), format!(">={}", crate::targets::floor()).into()),
    ];
    if spec.pack {
        // A modpack's pack.json: its members are listed by file; pack-modpack fills in each one's id, version and sum.
        fields.truncate(6);
        fields[0].1 = "1.0".into(); // pack.json's own form (CONTRACT-M1-M2 6)
        fields.push(("game".into(), serde_json::json!({ "id": "RMG" })));
        fields.push(("mods".into(), serde_json::json!([{ "file": format!("mods/{id}-textures.luma") }])));
    } else {
        fields.extend(spec.luma.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    let lines: Vec<String> = fields.iter().map(|(k, v)| format!("  \"{k}\": {}", serde_json::to_string(v).expect("JSON"))).collect();
    let text = format!("{{\n{}\n}}\n", lines.join(",\n"));
    let fill = templates::Fill { id, name, author: authors.first().map(String::as_str).unwrap_or_default() };
    // Checked before anything is written: a wrong id or name is said now, not at pack. In the system's temporary folder,
    // not beside the new one: its parent may not be there yet (N-4058). A modpack's member is checked as its own mod.
    let staging = tempfile::tempdir()?;
    let checked = if spec.pack {
        templates::write(template, staging.path(), &fill)?;
        staging.path().join("members").join(format!("{id}-textures"))
    } else {
        std::fs::write(staging.path().join("luma.json"), &text)?;
        staging.path().to_path_buf()
    };
    let report = validate(&checked, &Inputs::none())?;
    if !report.passed() {
        return Ok(NewMod::Refused(Box::new(report)));
    }
    std::fs::create_dir_all(folder).with_context(|| say!("LumaLink.CannotMake", path = folder.display()))?;
    let json = if spec.pack { folder.join("pack").join(crate::modpack::PACK_JSON) } else { folder.join("luma.json") };
    templates::write(template, folder, &fill)?;
    std::fs::write(&json, text).with_context(|| say!("LumaLink.CannotWrite", path = json.display()))?;
    Ok(NewMod::Made(folder.to_path_buf()))
}

/// The folder a path is in, `.` for a bare name.
fn parent_of(path: &Path) -> &Path {
    path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// What came of `pack`, after the folder's report.
pub enum PackOutcome {
    Packed { file: PathBuf, summary: luma_file::WriteSummary },
    /// The report has errors.
    Errors,
    /// Some rule could not be checked: pack refuses (docs/modding/format/validator.md, section 2).
    Unchecked,
    /// The written file did not pass as the folder did; it was removed. Its report.
    WrittenFails(Box<Report>),
}

/// A folder written as a .luma once the validator passes it with every rule checked, the written file checked again.
/// `output` defaults to `<id>-<version>.luma` beside the folder. Returns the folder's report and what came of it.
pub fn pack(folder: &Path, output: Option<PathBuf>, inputs: &Inputs) -> Result<(Report, PackOutcome)> {
    if !folder.is_dir() {
        bail!(say!("LumaLink.NotFolder", path = folder.display()));
    }
    let report = validate(folder, inputs)?;
    if !report.passed() {
        return Ok((report, PackOutcome::Errors));
    }
    // A rule only the player's game can check (a class a mod's code makes, the player's device) is said and packed;
    // one an input of LumaLink's would check refuses.
    if report.not_checked.iter().any(luma_validate::NotChecked::needs_input) {
        return Ok((report, PackOutcome::Unchecked));
    }
    let about = report.about.as_ref().with_context(|| say!("LumaLink.NoAbout"))?;
    let output = output.unwrap_or_else(|| folder.parent().unwrap_or(Path::new(".")).join(format!("{}-{}.luma", about.id, about.version)));
    if output.exists() {
        bail!(say!("LumaLink.AlreadyThere", path = output.display()));
    }
    let files = luma_file::folder_files(folder)?;
    // Removed on every way out but the last: an error writing it or checking it again leaves no .luma.part.
    let temporary = crate::files::Part::at(output.with_extension("luma.part"));
    let summary = luma_file::write(&files, temporary.path())?;
    // The written file is checked again, whole: what is published is what passed.
    let again = validate_as(temporary.path(), folder, inputs)?;
    if !again.passed() || again.not_checked.iter().any(luma_validate::NotChecked::needs_input) {
        return Ok((report, PackOutcome::WrittenFails(Box::new(again))));
    }
    temporary.finish(&output).with_context(|| say!("LumaLink.CannotWrite", path = output.display()))?;
    Ok((report, PackOutcome::Packed { file: output, summary }))
}

/// The platforms a build left out, each group with its reason (the owner's M-006): Windows on ARM runs Nebula's x64
/// build, so a mod's windows-x64 code; iOS runs Nebula but lets no app load code it did not come with; any other the
/// game does not run on yet.
pub fn not_built_lines(left: &[&str]) -> Vec<String> {
    let arm: Vec<&str> = left.iter().copied().filter(|p| *p == "windows-arm64").collect();
    let ios: Vec<&str> = left.iter().copied().filter(|p| p.starts_with("ios-")).collect();
    let other: Vec<&str> = left.iter().copied().filter(|p| !arm.contains(p) && !ios.contains(p)).collect();
    let mut lines = Vec::new();
    if !arm.is_empty() {
        lines.push(say!("LumaLink.Build.NotBuiltForArm", list = arm.join(", ")));
    }
    if !ios.is_empty() {
        lines.push(say!("LumaLink.Build.NotBuiltForIos", list = ios.join(", ")));
    }
    if !other.is_empty() {
        lines.push(say!("LumaLink.Build.NotBuiltFor", list = other.join(", ")));
    }
    lines
}

/// What came of putting a mod into the installed game's mods.
pub enum Install {
    /// The game's mod tool took it: as `id` (its answer's; None from a game that does not say) into `mods` (the game's
    /// mods folder, from its answer; the found data folder's when it does not say). `first`: what was imported before
    /// it, each said (a need the game's mods did not have yet, from the .luma Nebula or the target ships).
    Imported { luma: PathBuf, id: Option<String>, mods: PathBuf, first: Vec<String> },
    /// The game's mod tool refused it, with its words.
    NotImported { luma: PathBuf, why: String },
    /// A folder that does not pack: its report and what came of packing.
    NotPacked(Box<Report>, PackOutcome),
    /// A .luma the validator refuses.
    Refused(Box<Report>),
    /// A .lumas the game's pack check refuses.
    PackRefused(Box<crate::modpack::PackReport>),
}

/// The mod at `path` (a folder, packed first as `pack` packs it, a .luma, or a .lumas modpack checked by the game's
/// pack check) imported into the installed game's mods by the game's own mod tool (`--import-mod`, as the launcher's
/// Mods page does). `inputs` resolved;
/// `game_args` the arguments `start` will give the game (their folder options are the import's too).
pub fn install(path: &Path, inputs: &Inputs, found: &Installed, game_args: &[OsString]) -> Result<Install> {
    install_seen(path, inputs, found, game_args, &mut Vec::new())
}

/// [`install`], with the needs already being imported (`seen`), so a need that needs it back is not imported twice.
fn install_seen(path: &Path, inputs: &Inputs, found: &Installed, game_args: &[OsString], seen: &mut Vec<String>) -> Result<Install> {
    let program = found.program().with_context(|| say!("LumaLink.Run.NoProgram", folder = found.version.as_ref().unwrap_or(&found.data).display()))?;
    let packed = tempfile::tempdir()?;
    let luma = match checked_luma(path, inputs, packed.path())? {
        Ok(luma) => luma,
        Err(not) => return Ok(not),
    };
    // The temporary .luma is gone once this returns: a folder's mod is named by its folder.
    let shown = if path.is_dir() { path.to_path_buf() } else { luma.clone() };
    // A need the game's mods do not have yet (LumaKit before a fresh Nebula's first start) that Nebula or the target
    // ships as a .luma: imported first, so the game's mod tool does not refuse the mod with L800.
    let mut first = Vec::new();
    for (need, bundled) in needs_to_import(&luma, found, inputs, game_args, seen) {
        seen.push(need.clone());
        match install_seen(&bundled, inputs, found, game_args, seen)? {
            Install::Imported { first: before, .. } => {
                first.extend(before);
                first.push(say!("LumaLink.Run.NeedImported", need = need, file = bundled.display()));
            }
            Install::NotImported { why, .. } => {
                return Ok(Install::NotImported { luma: shown, why: say!("LumaLink.Run.NeedNotImported", need = need, file = bundled.display(), why = why) })
            }
            refused => return Ok(refused),
        }
    }
    let pak = inputs.game.clone().unwrap_or_else(|| found.pak.clone());
    // The game's mod tool prints one JSON line: {"ok": ..., "message": ...}. Its mods are those of the data folder
    // found (or the folders `game_args` name), the ones the game `start` starts reads.
    let import = std::process::Command::new(&program)
        .arg("--import-mod")
        .arg(&luma)
        .arg("--pak")
        .arg(&pak)
        .args(folder_args(found, game_args))
        .output()
        .with_context(|| say!("LumaLink.Run.CannotStart", program = program.display()))?;
    let said = String::from_utf8_lossy(&import.stdout).trim().to_string();
    if !import.status.success() {
        return Ok(Install::NotImported { luma: shown, why: refusal_words(&said) });
    }
    // {"folder": <the mods folder>, "results": [{"id": ...}], "ok": true}. Anything else imported nothing, whatever the
    // exit code: a game already running answers its log's "the game is already running" and exits 0 (MODQA-040).
    let answer = tool_answer(&said);
    if answer.is_none() {
        return Ok(Install::NotImported { luma: shown, why: if said.is_empty() { say!("LumaLink.Run.NoAnswer") } else { said } });
    }
    if answer.as_ref().and_then(|a| a.get("ok")).and_then(|o| o.as_bool()) == Some(false) {
        return Ok(Install::NotImported { luma: shown, why: refusal_words(&said) });
    }
    let id = answer.as_ref().and_then(|a| a.pointer("/results/0/id")).and_then(|i| i.as_str()).filter(|i| !i.is_empty()).map(str::to_string);
    let mods = answer.as_ref().and_then(|a| a.get("folder")).and_then(|f| f.as_str()).map(PathBuf::from).unwrap_or_else(|| found.data.join("mods"));
    Ok(Install::Imported { luma: shown, id, mods, first })
}

/// The needs of the .luma at `luma` that the game's mods (for `game_args`) do not have and that Nebula or the target
/// ships as a .luma, each with that file; the ones in `seen` (being imported) left out. A need found nowhere is left to the
/// game's mod tool, which says it (L800).
fn needs_to_import(luma: &Path, found: &Installed, inputs: &Inputs, game_args: &[OsString], seen: &[String]) -> Vec<(String, PathBuf)> {
    let mods = game_mods_folder(found, game_args);
    // A modpack's: its members' needs that no member answers.
    let needs = if crate::modpack::is_modpack(luma) { crate::modpack::outside_needs(luma) } else { needs_of(&luma_file::read_entry(luma, "luma.json").unwrap_or_default()) };
    needs
        .into_iter()
        .filter(|need| !seen.contains(need) && !mods.join(need).is_dir())
        .filter_map(|need| bundled_luma(&need, found, inputs).map(|file| (need, file)))
        .collect()
}

/// A mod Nebula or the target ships as a .luma, by its id: the game's own first (`luma/mods` beside its program, the
/// mods it installs at its start), then the target's (its luma folder's `mods`, the target folder and each folder in
/// it, such as `dev-toolkit`).
fn bundled_luma(id: &str, found: &Installed, inputs: &Inputs) -> Option<PathBuf> {
    let mut folders = Vec::new();
    if let Some(dir) = found.program().as_deref().and_then(Path::parent) {
        folders.push(dir.join("luma").join("mods"));
    }
    if let Some(names) = &inputs.names {
        folders.push(names.join("mods"));
        if let Some(target) = names.parent() {
            folders.push(target.to_path_buf());
            let mut inside: Vec<PathBuf> = std::fs::read_dir(target).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            inside.sort();
            folders.extend(inside);
        }
    }
    let is_it = |file: &Path| {
        let manifest = luma_file::read_entry(file, "luma.json").ok()?;
        let json = serde_json::from_slice::<serde_json::Value>(&manifest).ok()?;
        Some(json.get("id")?.as_str()? == id)
    };
    folders.iter().find_map(|folder| {
        let mut files: Vec<PathBuf> = std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("luma"))).collect();
        files.sort();
        files.into_iter().find(|f| is_it(f) == Some(true))
    })
}

/// The game's mod tool's refusal in words: each finding of its answer as `lumalink check` says one (level, code, text
/// and the file it is about), else each result's message, else the answer's; what it printed when none of that reads.
fn refusal_words(said: &str) -> String {
    let Ok(answer) = serde_json::from_str::<serde_json::Value>(said.lines().last().unwrap_or("").trim()) else {
        return said.to_string();
    };
    let mut lines = Vec::new();
    for result in answer.get("results").and_then(|r| r.as_array()).into_iter().flatten() {
        let findings: Vec<String> = result
            .get("findings")
            .and_then(|f| f.as_array())
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let text = f.get("text")?.as_str()?;
                let level = if f.get("error").and_then(|e| e.as_bool()).unwrap_or(true) { say!("LumaLink.Level.Error") } else { say!("LumaLink.Level.Note") };
                let code = match f.get("code") {
                    Some(serde_json::Value::Number(n)) => n.to_string(),
                    Some(serde_json::Value::String(s)) => s.trim_start_matches('L').to_string(),
                    _ => String::new(),
                };
                Some(match f.get("file").and_then(|p| p.as_str()).filter(|p| !p.is_empty()) {
                    Some(file) => say!("LumaLink.FindingAt", level = level, code = code, message = text, place = file),
                    None => say!("LumaLink.Finding", level = level, code = code, message = text),
                })
            })
            .collect();
        if findings.is_empty() {
            lines.extend(result.get("message").and_then(|m| m.as_str()).filter(|m| !m.is_empty()).map(str::to_string));
        }
        lines.extend(findings);
    }
    if lines.is_empty() {
        lines.extend(answer.get("message").and_then(|m| m.as_str()).filter(|m| !m.is_empty()).map(str::to_string));
    }
    match lines.len() {
        0 => said.to_string(),
        1 => lines.remove(0),
        _ => format!("\n  {}", lines.join("\n  ")),
    }
}

/// The game's mod tool's answer to an import: its last line, a JSON object with `results`; None for anything else.
fn tool_answer(said: &str) -> Option<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(said.lines().last().unwrap_or("").trim()).ok().filter(|a| a.get("results").is_some_and(|r| r.is_array()))
}

/// The mod at `path` checked as [`install`] checks it, as a .luma: a folder packed into `dir`, a .luma validated. Err:
/// what to answer instead (it does not pack, or the validator refuses it).
fn checked_luma(path: &Path, inputs: &Inputs, dir: &Path) -> Result<std::result::Result<PathBuf, Install>> {
    if path.is_dir() && crate::modpack::is_modpack(path) {
        // A modpack folder: packed as `pack-modpack` packs it, the game's pack check passed.
        let output = dir.join("pack.lumas");
        let (report, packed) = crate::modpack::pack_modpack(path, Some(output.clone()), inputs)?;
        if packed.is_none() || !report.passed() {
            return Ok(Err(Install::PackRefused(Box::new(report))));
        }
        Ok(Ok(output))
    } else if path.is_dir() {
        // The game imports a .luma by the id inside it; the file's own name is not read.
        let output = dir.join("mod.luma");
        let (report, outcome) = pack(path, Some(output.clone()), inputs)?;
        if !matches!(outcome, PackOutcome::Packed { .. }) {
            return Ok(Err(Install::NotPacked(Box::new(report), outcome)));
        }
        Ok(Ok(output))
    } else if path.is_file() && crate::modpack::is_modpack(path) {
        // A .lumas: the game's own pack check, as the Mods page runs it before it imports one.
        let report = crate::modpack::check(path, inputs)?;
        if !report.passed() {
            return Ok(Err(Install::PackRefused(Box::new(report))));
        }
        Ok(Ok(path.to_path_buf()))
    } else if path.is_file() {
        let report = validate(path, inputs)?;
        if !report.passed() {
            return Ok(Err(Install::Refused(Box::new(report))));
        }
        Ok(Ok(path.to_path_buf()))
    } else {
        bail!(say!("LumaLink.NotFolderOrFile", path = path.display()));
    }
}

/// The game's mods folder for these arguments: beside its settings (`--settings`, else `--data`, else the found data
/// folder), as the game and its mod tool take it.
fn game_mods_folder(found: &Installed, game_args: &[OsString]) -> PathBuf {
    option_value(game_args, "--settings").or_else(|| option_value(game_args, "--data")).unwrap_or_else(|| found.data.clone()).join("mods")
}

/// `install` for a reload in Dev Mode (CONTRACT-M1-M2 8.3: LumaLink builds into the installed mod folder before it asks
/// the game to reload). The game's mod tool imports nothing while the game runs (it answers "the game is already
/// running"), so every reload loaded the build from before (MODQA-040). LumaLink checks the mod as an import does and
/// writes it into the installed mod's folder itself, in place, file by file; a mod not installed yet is imported.
pub fn install_for_reload(path: &Path, inputs: &Inputs, found: &Installed, game_args: &[OsString]) -> Result<Install> {
    if crate::modpack::is_modpack(path) {
        return install(path, inputs, found, game_args);
    }
    let packed = tempfile::tempdir()?;
    let luma = match checked_luma(path, inputs, packed.path())? {
        Ok(luma) => luma,
        Err(not) => return Ok(not),
    };
    let manifest: serde_json::Value = serde_json::from_slice(&crate::luma_file::read_entry(&luma, "luma.json")?)?;
    let id = manifest.get("id").and_then(|i| i.as_str()).filter(|i| !i.is_empty() && !i.contains(['/', '\\']) && *i != "." && *i != "..").map(str::to_string);
    let mods = game_mods_folder(found, game_args);
    let Some(id) = id.filter(|id| mods.join(id).is_dir()) else {
        return install(path, inputs, found, game_args);
    };
    let shown = if path.is_dir() { path.to_path_buf() } else { luma.clone() };
    let staged = packed.path().join("staged");
    crate::luma_file::extract(&luma, &[], &staged)?;
    if let Err(error) = put_in_place(&staged, &mods.join(&id)) {
        return Ok(Install::NotImported { luma: shown, why: say!("LumaLink.Run.NotInPlace", id = id, why = format!("{error:#}")) });
    }
    Ok(Install::Imported { luma: shown, id: Some(id), mods, first: Vec::new() })
}

/// The mod folder `from` (the new build, unpacked) written over the installed folder `to`: each file
/// that differs, in place (a file of the folder the game holds open keeps its place); then the package's files the
/// update no longer has, under `layers/` and `code/`, are removed. What the game keeps in the folder (names starting with
/// a dot, such as `.cooked`) stays. `from` is removed once all of it is in place.
fn put_in_place(from: &Path, to: &Path) -> Result<()> {
    fn files(root: &Path) -> Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(folder) = stack.pop() {
            for (path, is_folder) in entries_of(&folder).with_context(|| folder.display().to_string())? {
                if is_folder {
                    stack.push(path);
                } else if let Ok(relative) = path.strip_prefix(root) {
                    out.push(relative.to_path_buf());
                }
            }
        }
        Ok(out)
    }
    let wanted = files(from)?;
    for relative in &wanted {
        let (source, target) = (from.join(relative), to.join(relative));
        let bytes = std::fs::read(&source).with_context(|| source.display().to_string())?;
        if std::fs::read(&target).is_ok_and(|now| now == bytes) {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).with_context(|| parent.display().to_string())?;
        }
        std::fs::write(&target, &bytes).with_context(|| target.display().to_string())?;
    }
    for relative in files(to)? {
        let first = relative.components().next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default();
        if (first == "layers" || first == "code") && !wanted.contains(&relative) {
            let stale = to.join(&relative);
            std::fs::remove_file(&stale).with_context(|| stale.display().to_string())?;
        }
    }
    std::fs::remove_dir_all(from).with_context(|| from.display().to_string())?;
    Ok(())
}

/// The installed game started on `pak` with its own data folder and saves, then `game_args` (its command line,
/// docs/using-nebula/command-line-arguments.md; a --data or --saves there is used instead of the found one). It runs on after LumaLink ends.
/// A LumaLink started hidden (a test's) starts it hidden, as the harness does. The program started.
pub fn start(found: &Installed, pak: &Path, game_args: &[OsString]) -> Result<PathBuf> {
    start_game(found, pak, game_args).map(|(program, _)| program)
}

/// A game LumaLink started: whether it has ended. Dropping it leaves the game running.
pub struct Game {
    process: GameProcess,
    /// Where the game names the process it hands over to when it starts itself again (Windows: a new process, written
    /// as `<id> <creation time>` to `restarted` in its crash folder; elsewhere the same process goes on).
    #[cfg_attr(not(windows), allow(dead_code))]
    hand_over: Option<PathBuf>,
}

enum GameProcess {
    Child(std::process::Child),
    /// A process held by its handle: one started hidden, or the one a start-again handed over to.
    #[cfg(windows)]
    Hidden(hidden::Process),
}

impl Game {
    /// A started process as a game (the tests' stand-in for one).
    #[cfg(test)]
    pub(crate) fn of_child(child: std::process::Child) -> Game {
        Game { process: GameProcess::Child(child), hand_over: None }
    }

    /// It has ended (or cannot be asked any more). A game that started itself again goes on in the process it handed
    /// over to (MODQA-041: a cook of the mods restarts it), so that one is followed: the game ends when it ends.
    #[cfg_attr(not(windows), allow(clippy::never_loop))] // Only Windows hands a game over to another process.
    pub fn ended(&mut self) -> bool {
        loop {
            let gone = match &mut self.process {
                GameProcess::Child(child) => !matches!(child.try_wait(), Ok(None)),
                #[cfg(windows)]
                GameProcess::Hidden(process) => process.ended(),
            };
            if !gone {
                return false;
            }
            #[cfg(windows)]
            if let Some(next) = self.hand_over.as_deref().and_then(hidden::handed_over_to) {
                self.process = GameProcess::Hidden(next);
                continue;
            }
            return true;
        }
    }
}

/// The value of the last `option` in `args` (the game takes the last), as a path.
fn option_value(args: &[OsString], option: &str) -> Option<PathBuf> {
    args.windows(2).rfind(|pair| pair[0] == option).map(|pair| PathBuf::from(&pair[1]))
}

/// [`start`], with the game started, to watch it end.
pub fn start_game(found: &Installed, pak: &Path, game_args: &[OsString]) -> Result<(PathBuf, Game)> {
    let program = found.program().with_context(|| say!("LumaLink.Run.NoProgram", folder = found.version.as_ref().unwrap_or(&found.data).display()))?;
    let named = |option: &str| game_args.iter().any(|a| a == option);
    let mut args: Vec<OsString> = vec!["--pak".into(), pak.as_os_str().to_owned()];
    if !named("--saves") {
        args.extend(["--saves".into(), found.saves().into_os_string()]);
    }
    if !named("--data") {
        args.extend(["--data".into(), found.data.clone().into_os_string()]);
    }
    let hand_over = hand_over_record(found, game_args, &mut args);
    args.extend(game_args.iter().cloned());
    let mut game = spawn_like_this(&program, &args).with_context(|| say!("LumaLink.Run.CannotStart", program = program.display()))?;
    game.hand_over = Some(hand_over);
    Ok((program, game))
}

/// Where the game, on Windows, names the process it hands over to when it starts itself again: `restarted` in its crash
/// folder. The folder is named (the game's own, `crashes` in its data folder, when the arguments name none) and made:
/// the game writes the record only into a folder that is there, and makes its crash folder only for a crash report, so
/// a fresh Nebula has none (MODQA-041). One left by an earlier run names a process of that run, and is taken away.
fn hand_over_record(found: &Installed, game_args: &[OsString], args: &mut Vec<OsString>) -> PathBuf {
    let crashes = option_value(game_args, "--crash-dumps").unwrap_or_else(|| {
        let folder = option_value(game_args, "--data").unwrap_or_else(|| found.data.clone()).join("crashes");
        args.extend(["--crash-dumps".into(), folder.clone().into_os_string()]);
        folder
    });
    let _ = std::fs::create_dir_all(&crashes);
    let record = crashes.join("restarted");
    let _ = std::fs::remove_file(&record);
    record
}

/// The game's options that name its folders (docs/using-nebula/command-line-arguments.md), each with its value.
const FOLDER_OPTIONS: [&str; 3] = ["--data", "--settings", "--crash-dumps"];

/// The folder options of `game_args`, and `--data` the found data folder when they name none: given to the game's mod
/// tool, the mod goes into the mods of the game `start` starts with the same arguments.
fn folder_args(found: &Installed, game_args: &[OsString]) -> Vec<OsString> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < game_args.len() {
        if game_args[i].to_str().is_some_and(|a| FOLDER_OPTIONS.contains(&a)) {
            out.extend([game_args[i].clone(), game_args[i + 1].clone()]);
            i += 2;
        } else {
            i += 1;
        }
    }
    if !out.iter().step_by(2).any(|a| a == "--data") {
        out.extend(["--data".into(), found.data.clone().into_os_string()]);
    }
    out
}

/// `program` with `args`, detached; hidden when this process was started hidden (Windows: its STARTUPINFO's SW_HIDE,
/// as a test starts it), so a test of `run` shows no window and plays no sound.
fn spawn_like_this(program: &Path, args: &[OsString]) -> std::io::Result<Game> {
    #[cfg(windows)]
    if hidden::started_hidden() {
        return hidden::spawn(program, args).map(|p| Game { process: GameProcess::Hidden(p), hand_over: None });
    }
    std::process::Command::new(program).args(args).spawn().map(|c| Game { process: GameProcess::Child(c), hand_over: None })
}

#[cfg(windows)]
mod hidden {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, GetProcessTimes, GetStartupInfoW, OpenProcess, WaitForSingleObject, PROCESS_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, STARTF_USESHOWWINDOW, STARTUPINFOW,
    };

    /// A process's creation time, its FILETIME as one number (as the game writes it); none when it can't be read.
    fn created(process: HANDLE) -> Option<u64> {
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut made, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: a process handle with query rights; the four structures are written.
        let ok = unsafe { GetProcessTimes(process, &mut made, &mut ended, &mut kernel, &mut user) };
        (ok != 0).then(|| (u64::from(made.dwHighDateTime) << 32) | u64::from(made.dwLowDateTime))
    }

    /// The process the game handed over to when it started itself again: `file` (`<id> <creation time>`, the host's
    /// `restarted`) read and removed, and the process opened when it is still that one (an id the system gave again
    /// to another process has another creation time). None when there is no such file or process.
    pub fn handed_over_to(file: &Path) -> Option<Process> {
        let text = std::fs::read_to_string(file).ok()?;
        let _ = std::fs::remove_file(file);
        let mut words = text.split_whitespace();
        let (id, when) = (words.next()?.parse::<u32>().ok()?, words.next()?.parse::<u64>().ok()?);
        // SAFETY: OpenProcess returns a handle or null; the handle is owned by the Process made from it.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, id) };
        if handle.is_null() {
            return None;
        }
        let process = Process(handle);
        (created(handle) == Some(when)).then_some(process)
    }

    /// A game started hidden, held to see it end; the handle closes with it.
    pub struct Process(HANDLE);

    // SAFETY: a process handle may be waited on and closed from any thread.
    unsafe impl Send for Process {}

    impl Process {
        pub fn ended(&self) -> bool {
            // SAFETY: the handle CreateProcessW gave, open until drop.
            unsafe { WaitForSingleObject(self.0, 0) != WAIT_TIMEOUT }
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: as above; closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// SW_HIDE (winuser.h).
    const SW_HIDE: u16 = 0;

    pub fn started_hidden() -> bool {
        // SAFETY: GetStartupInfoW fills the structure it is given; it cannot fail.
        let mut info: STARTUPINFOW = unsafe { std::mem::zeroed() };
        unsafe { GetStartupInfoW(&mut info) };
        info.dwFlags & STARTF_USESHOWWINDOW != 0 && info.wShowWindow == SW_HIDE
    }

    /// One argument as the C runtime's command-line parser reads it back (quotes and the backslashes before them).
    fn quote(arg: &[u16], out: &mut Vec<u16>) {
        let (space, tab, quote_mark, backslash) = (b' ' as u16, b'\t' as u16, b'"' as u16, b'\\' as u16);
        if !arg.is_empty() && !arg.iter().any(|&c| c == space || c == tab || c == quote_mark) {
            out.extend_from_slice(arg);
            return;
        }
        out.push(quote_mark);
        let mut backslashes = 0usize;
        for &c in arg {
            if c == backslash {
                backslashes += 1;
                continue;
            }
            // Backslashes before a quote are doubled and the quote escaped; elsewhere they stand as they are.
            let times = if c == quote_mark { backslashes * 2 + 1 } else { backslashes };
            out.extend(std::iter::repeat_n(backslash, times));
            backslashes = 0;
            out.push(c);
        }
        out.extend(std::iter::repeat_n(backslash, backslashes * 2));
        out.push(quote_mark);
    }

    pub fn spawn(program: &Path, args: &[OsString]) -> std::io::Result<Process> {
        let mut line = Vec::new();
        quote(&program.as_os_str().encode_wide().collect::<Vec<u16>>(), &mut line);
        for arg in args {
            line.push(b' ' as u16);
            quote(&arg.encode_wide().collect::<Vec<u16>>(), &mut line);
        }
        line.push(0);
        let application: Vec<u16> = program.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        // SAFETY: both strings end in NUL and outlive the call; `line` is writable, as CreateProcessW wants.
        let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        startup.dwFlags = STARTF_USESHOWWINDOW;
        startup.wShowWindow = SW_HIDE;
        let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let made = unsafe {
            CreateProcessW(application.as_ptr(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, 0,
                           std::ptr::null(), std::ptr::null(), &startup, &mut process)
        };
        if made == 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the thread handle CreateProcessW gave; the game runs on without it. The process handle is kept.
        unsafe { CloseHandle(process.hThread) };
        Ok(Process(process.hProcess))
    }

    #[cfg(test)]
    mod tests {
        fn quoted(arg: &str) -> String {
            let mut out = Vec::new();
            super::quote(&arg.encode_utf16().collect::<Vec<u16>>(), &mut out);
            String::from_utf16(&out).unwrap()
        }

        #[test]
        fn the_process_a_game_handed_over_to_is_followed() {
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("restarted");
            // SAFETY: the pseudo handle of this process.
            let (id, when) = unsafe { (GetCurrentProcessId(), super::created(GetCurrentProcess()).unwrap()) };
            // A game that ended after it handed over to this (running) process: followed, so not ended.
            let child = std::process::Command::new("cmd").args(["/d", "/c", "exit"]).spawn().unwrap();
            let mut game = crate::jobs::Game { process: crate::jobs::GameProcess::Child(child), hand_over: Some(file.clone()) };
            std::fs::write(&file, format!("{id} {when}\n")).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            assert!(!game.ended(), "the game goes on in the process it handed over to");
            assert!(!file.exists(), "the record is taken once");
            // The same id with another creation time is another process: not followed.
            std::fs::write(&file, format!("{id} {}\n", when + 1)).unwrap();
            assert!(super::handed_over_to(&file).is_none());
            // No record: a game that ended has ended.
            let child = std::process::Command::new("cmd").args(["/d", "/c", "exit"]).spawn().unwrap();
            let mut game = crate::jobs::Game { process: crate::jobs::GameProcess::Child(child), hand_over: Some(file.clone()) };
            std::thread::sleep(std::time::Duration::from_millis(300));
            assert!(game.ended());
        }

        #[test]
        fn arguments_come_back_as_given() {
            assert_eq!(quoted("--seconds"), "--seconds");
            assert_eq!(quoted(""), "\"\"");
            assert_eq!(quoted(r"D:\Test Install\Nebula"), r#""D:\Test Install\Nebula""#);
            assert_eq!(quoted(r"D:\folder with space\"), r#""D:\folder with space\\""#);
            assert_eq!(quoted(r#"say "hi""#), r#""say \"hi\"""#);
            assert_eq!(quoted(r#"a\"b"#), r#""a\\\"b""#);
        }
    }
}

/// What `add character` made: the model's place in the mod, the report's file beside the folder, the report's lines,
/// and the mod's check after.
pub struct Character {
    pub file: PathBuf,
    pub report_file: PathBuf,
    pub lines: Vec<String>,
    pub report: Report,
}

/// Where `add character`'s report goes: beside the mod folder, `<folder's name>-<character>-character.txt`, never in
/// it (a .luma holds no loose files at its top). The folder is made absolute first, so `.` or `..` name the real folder
/// and its real parent.
fn character_report_file(folder: &Path, name: &str) -> PathBuf {
    let whole = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let whole: PathBuf = whole.components().fold(PathBuf::new(), |mut at, part| {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                at.pop();
            }
            other => at.push(other),
        }
        at
    });
    let folder_name = whole.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "mod".into());
    parent_of(&whole).join(format!("{folder_name}-{}-character.txt", name.to_ascii_lowercase()))
}

/// The rigged model rebound to the skeleton of the game's model `replaces` (mario, luigi, or a model's
/// name). Without `as_asset` it is that model's stand-in, written at its place in the mod's base layer, and the game's
/// own hands and face of that character are hidden. With `as_asset` it is a new model of the mod,
/// `layers/base/assets/<as_asset>.glb`, that the mod draws on that skeleton (a form's look, a costume); the game's
/// model and parts stay. The report is written beside the folder; then the mod is checked with `check` (resolved).
pub fn add_character(model: &Path, folder: &Path, replaces: &str, as_asset: Option<&str>, joints: &[(String, String)], pak: &Path, check: &Inputs) -> Result<Character> {
    if !folder.join("luma.json").is_file() {
        bail!(say!("LumaLink.Add.NoMod", folder = folder.display()));
    }
    // A path that is no mod path is refused before anything is read.
    let asset = match as_asset {
        Some(at) => match character::asset_in_mod(folder, at) {
            Some(out) => Some(out),
            None => bail!(say!("LumaLink.Character.AsPath", value = at)),
        },
        None => None,
    };
    // The game's own names for its two players; any other is a model's name as the game has it.
    let name = match replaces.to_ascii_lowercase().as_str() {
        "mario" => "Mario".to_string(),
        "luigi" => "Luigi".to_string(),
        _ => replaces.to_string(),
    };
    let (path, block) = character::find_model(pak, &name)?;
    let skeleton = character::GameSkeleton::read(&path, &block).with_context(|| say!("LumaLink.Character.NotModelBlock", path = path))?;
    let source = std::fs::read(model).with_context(|| say!("LumaLink.CannotRead", path = model.display()))?;
    let (glb, report) = character::rebind(&source, &skeleton, joints)?;
    let out = asset.unwrap_or_else(|| character::place_in_mod(folder, &path));
    if out.exists() {
        bail!(say!("LumaLink.AlreadyThere", path = out.display()));
    }
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).with_context(|| say!("LumaLink.CannotMake", path = parent.display()))?;
    }
    std::fs::write(&out, glb).with_context(|| say!("LumaLink.CannotWrite", path = out.display()))?;
    let mut lines = character::report_lines(&report);
    // A new asset leaves the game's model and its parts as they are.
    let parts: &[&str] = if as_asset.is_some() { &[] } else { character::part_models(&name) };
    for part in parts {
        let Ok((part_path, _)) = character::find_model(pak, part) else { continue };
        let entry = character::hide_in_mod(folder, &part_path);
        if entry.exists() {
            continue;
        }
        if let Some(parent) = entry.parent() {
            std::fs::create_dir_all(parent).with_context(|| say!("LumaLink.CannotMake", path = parent.display()))?;
        }
        std::fs::write(&entry, character::HIDE_ENTRY).with_context(|| say!("LumaLink.CannotWrite", path = entry.display()))?;
        lines.push(say!("LumaLink.Character.Hidden", path = part_path));
    }
    let report_file = character_report_file(folder, &name);
    std::fs::write(&report_file, lines.join("\n") + "\n").with_context(|| say!("LumaLink.CannotWrite", path = report_file.display()))?;
    let checked = validate(folder, check)?;
    Ok(Character { file: out, report_file, lines, report: checked })
}

/// What came of `convert`.
pub enum Convert {
    /// The folder written, then checked with the inputs given.
    Done { converted: crate::convert::Converted, report: Box<Report> },
    /// Files the game cannot use, each with why: nothing written until the maker accepts leaving them out.
    Losses(crate::convert::Losses),
    /// Files only the player's game can place, and none was given: nothing written until it is.
    NeedsGame(crate::convert::NeedsGame),
}

/// The mod at `from` as the mod folder `folder` in the one form, each file cooked as the game cooks it, then
/// checked with `check` (resolved; its game places the files and names the textures).
pub fn convert(from: &Path, folder: &Path, given: &crate::convert::Given, check: &Inputs) -> Result<Convert> {
    let store = check.game.as_deref().map(crate::game_store::GameStore::open).transpose()?;
    let converted = match crate::convert::convert(from, folder, store.as_ref(), given) {
        Ok(done) => done,
        Err(error) => {
            return match error.downcast::<crate::convert::Losses>() {
                Ok(losses) => Ok(Convert::Losses(losses)),
                Err(error) => Ok(Convert::NeedsGame(error.downcast::<crate::convert::NeedsGame>()?)),
            }
        }
    };
    let report = validate(folder, check)?;
    Ok(Convert::Done { converted, report: Box::new(report) })
}

/// The container rules' errors (L100 to L199): a .luma with any is not opened.
fn container_errors(report: &Report) -> Vec<Finding> {
    report.findings.iter().filter(|f| (100..200).contains(&f.code) && f.level == Level::Error).cloned().collect()
}

/// What is in a .luma: its entries, or the validator's words on why it does not read. Every entry's data is read and
/// checked (L100 to L107); `damaged` names those that are not whole.
pub enum LumaList {
    Entries { entries: Vec<luma_file::Listed>, damaged: Vec<Finding> },
    Unreadable(Box<Report>),
}

pub fn list_luma(luma: &Path) -> Result<LumaList> {
    let report = validate(luma, &Inputs::none())?;
    let Ok(entries) = luma_file::list(luma) else {
        return Ok(LumaList::Unreadable(Box::new(report)));
    };
    Ok(LumaList::Entries { entries, damaged: container_errors(&report) })
}

/// Entries of a .luma (all when `names` is empty) written into `output`: the names written, or the container errors
/// that keep it shut (L100 to L107 hold every name to what every system stores).
pub fn extract_luma(luma: &Path, names: &[String], output: &Path) -> Result<std::result::Result<Vec<String>, Vec<Finding>>> {
    let report = validate(luma, &Inputs::none())?;
    let container = container_errors(&report);
    if !container.is_empty() {
        return Ok(Err(container));
    }
    Ok(Ok(luma_file::extract(luma, names, output)?))
}

/// A luma.json `build` refuses ([`crate::build::BuildError::Manifest`]), in the words `check` says it with (L201).
fn manifest_error(path: &Path, line: u32, column: u32, what: &'static str, detail: String) -> anyhow::Error {
    use luma_validate::Arg;
    let folder = path.parent().unwrap_or(path).display().to_string();
    let code = 201;
    let args = vec![("found", Arg::Phrase(what)), ("detail", Arg::Text(detail))];
    let shown = Finding { code, level: luma_validate::level_of(code), mod_id: None, file: folder, line: Some(line), column: Some(column), pointer: None, args };
    anyhow::anyhow!(luma_validate::message(&shown, text::language()))
}

/// A luma.json id `build` refuses ([`crate::build::BuildError::BadId`]), in the words `check` says it with (L206).
fn id_error(path: &Path, id: String) -> anyhow::Error {
    use luma_validate::Arg;
    let folder = path.parent().unwrap_or(path).display().to_string();
    let code = 206;
    let shown = Finding { code, level: luma_validate::level_of(code), mod_id: None, file: folder, line: None, column: None, pointer: None, args: vec![("found", Arg::Text(id))] };
    anyhow::anyhow!(luma_validate::message(&shown, text::language()))
}

/// What a validator code means: its number, level and template with its parameter names in braces.
pub fn explain(code: &str) -> Result<(u16, Level, String)> {
    let Ok(number) = code.trim_start_matches(['L', 'l']).parse::<u16>() else {
        bail!(say!("LumaLink.NotACode", value = code));
    };
    if !luma_validate::CODES.contains(&number) {
        let version = format!("{}.{}", luma_validate::VERSION.0, luma_validate::VERSION.1);
        bail!(say!("LumaLink.UnknownCode", value = format!("L{number}"), version = version));
    }
    let level = luma_validate::level_of(number);
    let shown = Finding { code: number, level, mod_id: Some("{mod}".into()), file: "{file}".into(), line: None, column: None, pointer: None, args: vec![] };
    Ok((number, level, luma_validate::message(&shown, text::language())))
}

/// How a .luma and the folder it was packed from differ, entry by entry.
pub enum Difference {
    /// Only in the .luma.
    OnlyInLuma(String),
    /// Only in what the folder packs to.
    OnlyInFolder(String),
    /// In both, not the same bytes.
    Differs(String),
}

/// Whether a .luma is exactly what its folder packs to: Ok(bytes) when it is, else each difference. The folder is
/// packed into a comparison with the .luma, never written (N-4065: it was packed to a file beside the .luma and both
/// were read whole, so a .luma in a folder that takes no new file could not be checked, and a check held twice the
/// file's size in memory).
pub fn verify(luma: &Path, source: &Path) -> Result<std::result::Result<usize, Vec<Difference>>> {
    let files = luma_file::folder_files(source)?;
    if luma_file::packs_to(&files, luma)? {
        let size = std::fs::metadata(luma).with_context(|| say!("LumaLink.CannotRead", path = luma.display()))?.len();
        return Ok(Ok(size as usize));
    }
    // The .luma opened once and its entries found by name: linear in the entries, however many.
    let mut theirs = luma_file::Reader::open(luma)?;
    let ours: std::collections::HashMap<&str, &Path> = files.iter().map(|f| (f.name.as_str(), f.path.as_path())).collect();
    let mut out = Vec::new();
    for e in theirs.list() {
        let Some(&path) = ours.get(e.name.as_str()) else {
            out.push(Difference::OnlyInLuma(e.name));
            continue;
        };
        let size = std::fs::metadata(path).with_context(|| say!("LumaLink.CannotRead", path = path.display()))?.len();
        if size != e.unpacked || theirs.read(&e.name)? != std::fs::read(path).with_context(|| say!("LumaLink.CannotRead", path = path.display()))? {
            out.push(Difference::Differs(e.name));
        }
    }
    for f in &files {
        if !theirs.has(&f.name) {
            out.push(Difference::OnlyInFolder(f.name.clone()));
        }
    }
    Ok(Err(out))
}

/// The `.lum` files `paths` name, a folder's every one under it (but build output: `target`, `build`), in order, each
/// put in the one style (`lumascript::fmt`); with `check` none is written. Gives each file and whether its
/// text was not in the style. A path that is neither a folder nor a `.lum` is refused by name.
pub fn format(paths: &[PathBuf], check: bool) -> Result<Vec<(PathBuf, bool)>> {
    fn walk(folder: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        let here = entries_of(folder).with_context(|| say!("LumaLink.CannotRead", path = folder.display()))?;
        for (path, is_folder) in here {
            if is_folder {
                if !path.file_name().is_some_and(|n| n == "target" || n == "build") {
                    walk(&path, out)?;
                }
            } else if is_lum(&path) {
                out.push(path);
            }
        }
        Ok(())
    }
    fn is_lum(path: &Path) -> bool {
        path.extension().is_some_and(|x| x == "lum")
    }
    let mut files = Vec::new();
    for p in paths {
        if p.is_dir() {
            walk(p, &mut files)?;
        } else if p.is_file() && is_lum(p) {
            files.push(p.clone());
        } else {
            bail!(say!("LumaLink.Format.NotLum", path = p.display()));
        }
    }
    let mut out = Vec::with_capacity(files.len());
    for f in files {
        let src = std::fs::read_to_string(&f).with_context(|| say!("LumaLink.CannotRead", path = f.display()))?;
        let styled = lumascript::fmt::format(&src);
        let changed = styled != src;
        if changed && !check {
            std::fs::write(&f, styled).with_context(|| say!("LumaLink.CannotWrite", path = f.display()))?;
        }
        out.push((f, changed));
    }
    Ok(out)
}

/// The jobs not built yet, with the task that brings each: the refusal both front ends give.
pub fn not_built(command: &str) -> Option<String> {
    let what = match command {
        "build" => say!("LumaLink.NotBuilt.Build"),
        _ => return None,
    };
    Some(say!("LumaLink.NotBuilt", command = command, what = what))
}

/// Where `lumalink test` finds the proof harness (docs/modding/reference/test-files.md): its runner (`tools/lumacore/luma_test.py`), the
/// Python that runs it, the bin folder of a game build with the harness's parts (the host extension and the game
/// half), the work folder each run is left in, the run lock, and the renderer (the runner's default when none).
#[derive(Clone, Debug)]
pub struct TestSetup {
    pub bin: PathBuf,
    /// The game each run starts, for a bin folder without pak.path (an installed version folder).
    pub pak: Option<PathBuf>,
    pub runner: PathBuf,
    pub python: PathBuf,
    pub work: PathBuf,
    pub lock: PathBuf,
    pub renderer: Option<String>,
    /// The test extension and the game half the runner takes in place of the bin folder's (`--extension`, `--half`):
    /// the test kit's for an installed game, which ships no test parts.
    pub extension: Option<PathBuf>,
    pub half: Option<PathBuf>,
    /// Tests LumaLink wrote itself, run after the mod's own: the mod's `test game` blocks (test_blocks::write_game_test).
    pub extra: Vec<PathBuf>,
}

/// One test's run: the test folder, the renderers it was asked to run on, every result it left (one per renderer),
/// each result file that did not read (the reason, said whole), and what the runner said (its exit code and output).
#[derive(Clone, Debug)]
pub struct TestRun {
    pub test: PathBuf,
    pub asked: Vec<String>,
    pub results: Vec<TestResult>,
    pub unreadable: Vec<String>,
    pub code: i32,
    pub said: String,
}

/// A run's `result.json` (docs/modding/reference/test-files.md, Results): the verdict, its reason, and each check with what was found.
#[derive(Clone, Debug)]
pub struct TestResult {
    pub file: PathBuf,
    pub test: String,
    pub renderer: String,
    pub verdict: String,
    pub reason: String,
    pub checks: Vec<(String, String, serde_json::Value)>,
}

impl TestRun {
    /// A test passes when each renderer it was asked to run on left a result, every result read, and every verdict is
    /// `pass` (docs/modding/reference/test-files.md, Results: only pass is proof).
    pub fn passed(&self) -> bool {
        !self.asked.is_empty()
            && self.missing().is_empty()
            && self.unreadable.is_empty()
            && self.results.iter().all(|r| r.verdict == "pass")
    }

    /// The renderers asked for that left no result.
    pub fn missing(&self) -> Vec<&str> {
        self.asked.iter().filter(|a| !self.results.iter().any(|r| &r.renderer == *a)).map(String::as_str).collect()
    }
}

/// The renderer `lumalink test` names when the player named none: the one the game runs on this system when that is not
/// the runner's own default (Direct3D 12, Windows only): Vulkan on Linux, Metal on macOS (N-2003). None on Windows, so
/// each test's own `renderers` list stands there.
pub const HOST_RENDERER: Option<&str> = if cfg!(target_os = "linux") {
    Some("vulkan")
} else if cfg!(target_os = "macos") {
    Some("metal")
} else {
    None
};

/// The renderer the runner is given: the one named, else this system's own ([`HOST_RENDERER`]).
pub fn renderer_to_give(given: Option<&str>) -> Option<&str> {
    given.or(HOST_RENDERER)
}

/// The renderers a test runs on, by the runner's rule (tools/lumacore/luma_test.py): the one `--renderer` names, else
/// the test's own `renderers` list, else Direct3D 12. A list the runner would refuse is taken as written: the runner
/// then leaves no result, and the test does not pass. `given` is what the runner was given ([`renderer_to_give`]).
pub fn asked_renderers(test: &Path, given: Option<&str>) -> Vec<String> {
    if let Some(r) = given {
        return vec![r.to_string()];
    }
    let listed = std::fs::read_to_string(test.join("test.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("renderers").cloned());
    match listed {
        None => vec!["d3d12".to_string()],
        Some(serde_json::Value::Array(a)) if !a.is_empty() => {
            a.iter().map(|r| r.as_str().map_or_else(|| r.to_string(), str::to_string)).collect()
        }
        Some(other) => vec![other.to_string()],
    }
}

/// The runner beside a game build's bin folder: the first `tools/lumacore/luma_test.py` above it (a Nebula tree's
/// build folders are under the tree).
pub fn find_runner(bin: &Path) -> Option<PathBuf> {
    let bin = std::path::absolute(bin).ok()?;
    bin.ancestors().map(|a| a.join("tools/lumacore/luma_test.py")).find(|p| p.is_file())
}

/// The test kit installed with LumaLink (`test/` beside the program; LUMA_TEST_KIT names another): Nebula's runner, its
/// test extension for this system and the game half's source (Nebula's tools/test_driver/test_kit.py builds it). The
/// game ships none of them. None when there is no kit.json there.
pub fn test_kit() -> Option<PathBuf> {
    let kit = std::env::var_os("LUMA_TEST_KIT")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok().and_then(|exe| exe.parent().map(|p| p.join("test"))))?;
    kit.join("kit.json").is_file().then_some(kit)
}

/// The game half for a test run: the kit's `luma_test.c` built as the mod `luma-test` in `<work>/game-half`, against
/// the game's SDK, by `build` (`build_c_mod`: luma_test.c is a whole mod of C with its own entry). The built library's path.
pub fn build_game_half(kit: &Path, work: &Path, build: &dyn Fn(&Path) -> Result<()>) -> Result<PathBuf> {
    let host = crate::build::HOST.ok_or_else(|| anyhow::anyhow!(say!("LumaLink.Test.NoKit")))?;
    let folder = work.join("game-half");
    let source = folder.join("source");
    std::fs::create_dir_all(&source).with_context(|| say!("LumaLink.CannotMake", path = source.display()))?;
    let from = kit.join("luma_test.c");
    std::fs::copy(&from, source.join("luma_test.c")).with_context(|| say!("LumaLink.CannotRead", path = from.display()))?;
    let manifest = serde_json::json!({
        "format": "1.0", "id": "luma-test", "name": "luma-test", "summary": "The test runner's game half.",
        "authors": ["keepvaibin"], "version": "1.0.0", "game": {"id": "RMG"}, "code": {"platforms": [host]}
    });
    let path = folder.join("luma.json");
    std::fs::write(&path, serde_json::to_string_pretty(&manifest)? + "\n").with_context(|| say!("LumaLink.CannotWrite", path = path.display()))?;
    build(&folder)?;
    let ending = if host.starts_with("windows") { "dll" } else { "so" };
    let library = folder.join("code").join(host).join(format!("mod.{ending}"));
    if !library.is_file() {
        bail!(say!("LumaLink.CannotRead", path = library.display()));
    }
    Ok(library)
}

/// Whether the mod has code to build: LumaScript, C or C++ under `source/`.
pub fn has_code(folder: &Path) -> bool {
    fn any(dir: &Path) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else { return false };
        entries.flatten().any(|e| {
            let p = e.path();
            // A folder as the build walks it: a link is not followed (a link to a folder above would never end).
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                any(&p)
            } else {
                p.extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "lum" | "c" | "cpp" | "cc" | "cxx"))
            }
        })
    }
    any(&folder.join("source"))
}

/// The mods the tests bring with them: each folder under `tests/` holding a `luma.json` and sources, in path order. A
/// mod's folder is not searched further (its own `tests/` are its own).
pub fn test_mods(folder: &Path) -> Result<Vec<PathBuf>> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        let here = entries_of(dir).with_context(|| say!("LumaLink.CannotRead", path = dir.display()))?;
        for (p, _) in here.iter().filter(|(_, is_folder)| *is_folder) {
            if p.join("luma.json").is_file() {
                if has_code(p) {
                    out.push(p.clone());
                }
            } else {
                walk(p, out)?;
            }
        }
        Ok(())
    }
    let tests = folder.join("tests");
    let mut out = Vec::new();
    if tests.is_dir() {
        walk(&tests, &mut out)?;
    }
    Ok(out)
}

/// The mod's tests: each folder under `tests/` holding a `test.json`, in path order.
pub fn test_folders(folder: &Path) -> Result<Vec<PathBuf>> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        let here = entries_of(dir).with_context(|| say!("LumaLink.CannotRead", path = dir.display()))?;
        if here.iter().any(|(p, is_folder)| !is_folder && p.file_name().is_some_and(|n| n == "test.json") && p.is_file()) {
            out.push(dir.to_path_buf());
        }
        for (p, _) in here.iter().filter(|(_, is_folder)| *is_folder) {
            walk(p, out)?;
        }
        Ok(())
    }
    let tests = folder.join("tests");
    let mut out = Vec::new();
    if tests.is_dir() {
        walk(&tests, &mut out)?;
    }
    Ok(out)
}

/// Reads a run's `result.json`; one that does not read is refused naming it.
pub fn test_result(file: &Path) -> Result<TestResult> {
    let bytes = std::fs::read(file).with_context(|| say!("LumaLink.CannotRead", path = file.display()))?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| anyhow::anyhow!(say!("LumaLink.Test.BadResult", path = file.display(), why = e)))?;
    let text = |k: &str| v.get(k).and_then(serde_json::Value::as_str).unwrap_or("").to_string();
    let Some(verdict) = v.get("verdict").and_then(serde_json::Value::as_str) else {
        bail!(say!("LumaLink.Test.BadResult", path = file.display(), why = say!("LumaLink.Test.NoVerdict")));
    };
    let checks = v
        .get("checks")
        .and_then(serde_json::Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| {
                    let s = |k: &str| c.get(k).map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string)).unwrap_or_default();
                    (s("check"), s("result"), c.get("actual").cloned().unwrap_or(serde_json::Value::Null))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(TestResult { file: file.to_path_buf(), test: text("test"), renderer: text("renderer"), verdict: verdict.to_string(), reason: text("reason"), checks })
}

/// Every `result.json` under `dir`, in path order.
fn result_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(here) = entries_of(dir) else { return };
    for (p, is_folder) in here {
        if is_folder {
            result_files(&p, out);
        } else if p.file_name().is_some_and(|n| n == "result.json") {
            out.push(p);
        }
    }
}

/// A folder's entries in path order, each with whether a walk goes into it: a folder, never a link to one (N-4057: a
/// link to a folder above would never end, as [`has_code`] and the build already walk).
pub(crate) fn entries_of(dir: &Path) -> std::io::Result<Vec<(PathBuf, bool)>> {
    let mut here = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        here.push((e.path(), e.file_type().is_ok_and(|t| t.is_dir())));
    }
    here.sort();
    Ok(here)
}

/// The name of the folder the runner leaves a test's runs in (runs/<suite>/<name>/): the name its test.json gives,
/// when the runner takes it as one (letters, digits, `-`, `_` and `.`, not dots alone, which would name the folder
/// above), else the folder's own name, where the runner leaves a test it could not read (N-4059).
fn run_name(test: &Path) -> String {
    let plain = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) && n.bytes().any(|b| b != b'.');
    test_name(test).filter(|n| plain(n)).unwrap_or_else(|| test.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
}

/// Two run names that are one folder on some system: case and the dots at the end, which Windows drops, ignored.
fn same_run_folder(name: &str) -> String {
    name.trim_end_matches('.').to_ascii_lowercase()
}

/// The mod's tests through the proof harness. The mod is built first when it has code (`build`, the front
/// end's own build of every platform), then its `tests/**/test.json` are run by the harness's runner as one suite, in
/// path order (a `suite.json` in this command's own folder under `setup.work`), so a test may continue from one before
/// it (`continue_from`). The runner installs the game half and the test's mods into a private run folder for each and
/// starts the game hidden and silent. `each` hears each test, with the results found under its name, once the suite
/// ends. A mod with no tests is refused by name: a test command that tests nothing proves nothing.
pub fn test(folder: &Path, setup: &TestSetup, build: &dyn Fn(&Path) -> Result<()>, each: &mut dyn FnMut(&TestRun)) -> Result<Vec<TestRun>> {
    if !folder.join("luma.json").is_file() {
        bail!(say!("LumaLink.Add.NoMod", folder = folder.display()));
    }
    let mut tests = test_folders(folder)?;
    tests.extend(setup.extra.iter().cloned());
    if tests.is_empty() {
        bail!(say!("LumaLink.Test.NoTests", folder = folder.join("tests").display()));
    }
    // Each test's results are read from the folder named after it: two tests of one name would each read the other's,
    // and a failing test could show the other's pass (N-4059).
    let names: Vec<String> = tests.iter().map(|t| run_name(t)).collect();
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, name) in names.iter().enumerate() {
        if let Some(&first) = seen.get(&same_run_folder(name)) {
            bail!(say!("LumaLink.Test.SameName", name = name, first = tests[first].display(), second = tests[i].display()));
        }
        seen.insert(same_run_folder(name), i);
    }
    if !setup.runner.is_file() {
        bail!(say!("LumaLink.Test.NoRunner", path = setup.runner.display()));
    }
    if !setup.bin.is_dir() {
        bail!(say!("LumaLink.NotFolder", path = setup.bin.display()));
    }
    if has_code(folder) {
        build(folder)?;
    }
    // A test's own mods (a listener the mod talks to, a second player) live beside its test.json, with their sources:
    // they are built the same way, so a test folder is whole without built code in it.
    for m in test_mods(folder)? {
        build(&m)?;
    }
    // Each lumalink test leaves its runs in a folder of its own: earlier runs are never overwritten or read as these.
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let session = setup.work.join(format!("lumalink-test-{stamp}"));
    std::fs::create_dir_all(&session).with_context(|| say!("LumaLink.CannotMake", path = session.display()))?;
    // The suite: every test folder, whole paths, in path order.
    let mut listed = Vec::new();
    for t in &tests {
        let whole = std::path::absolute(t).with_context(|| say!("LumaLink.CannotRead", path = t.display()))?;
        listed.push(serde_json::Value::String(whole.to_string_lossy().into_owned()));
    }
    let suite = session.join("suite.json");
    let text = serde_json::to_string_pretty(&serde_json::json!({ "harness": 1, "tests": listed }))?;
    std::fs::write(&suite, text + "\n").with_context(|| say!("LumaLink.CannotWrite", path = suite.display()))?;
    let mut cmd = std::process::Command::new(&setup.python);
    cmd.args(["-X", "utf8", "-I"]).arg(&setup.runner).arg("run").arg(&suite);
    cmd.arg("--bin").arg(&setup.bin).arg("--work").arg(&session).arg("--who").arg("lumalink").arg("--lock").arg(&setup.lock);
    if let Some(pak) = &setup.pak {
        cmd.arg("--pak").arg(pak);
    }
    let renderer = renderer_to_give(setup.renderer.as_deref());
    if let Some(r) = renderer {
        cmd.arg("--renderer").arg(r);
    }
    if let Some(e) = &setup.extension {
        cmd.arg("--extension").arg(e);
    }
    if let Some(h) = &setup.half {
        cmd.arg("--half").arg(h);
    }
    let out = cmd.output().with_context(|| say!("LumaLink.Test.NoPython", path = setup.python.display()))?;
    let mut said = String::from_utf8_lossy(&out.stdout).into_owned();
    said.push_str(&String::from_utf8_lossy(&out.stderr));
    let code = out.status.code().unwrap_or(-1);
    // The runner leaves a test's runs under runs/<suite>/<the test's name>/<renderer>/, and one it could not read under
    // runs/<suite>/<its folder's name>/-/: only there, so another test of that name is never read as this one.
    let suite_runs = session.join("runs").join(session.file_name().unwrap_or_default());
    let mut runs = Vec::new();
    for (test, name) in tests.iter().zip(&names) {
        let folder_name = test.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut files = Vec::new();
        result_files(&suite_runs.join(name), &mut files);
        if *name != folder_name {
            result_files(&suite_runs.join(&folder_name).join("-"), &mut files);
        }
        // One result that does not read is that result's failure, not the run's: the others are still heard.
        let mut results = Vec::new();
        let mut unreadable = Vec::new();
        for f in &files {
            match test_result(f) {
                Ok(r) => results.push(r),
                Err(e) => unreadable.push(format!("{e:#}")),
            }
        }
        let asked = asked_renderers(test, renderer);
        let run = TestRun { test: test.clone(), asked, results, unreadable, code, said: said.clone() };
        each(&run);
        runs.push(run);
    }
    Ok(runs)
}

/// A test's name as its test.json gives it (the runner names its runs' folder after it); None when it gives none.
fn test_name(test: &Path) -> Option<String> {
    let text = std::fs::read_to_string(test.join("test.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("name")?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reload_puts_the_new_build_in_the_installed_mods_folder() {
        // MODQA-040: the game's mod tool imports nothing while the game runs, so LumaLink puts the build in place.
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("r40");
        assert!(matches!(new_mod(&folder, "test.r40", "R40", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let found = Installed { pak: dir.path().join("game.pak"), data: dir.path().join("data"), root: None, version: None };
        let live = dir.path().join("data").join("mods").join("test.r40");
        // Installed as it was at the start, with the game's own files beside it.
        let luma = dir.path().join("first.luma");
        assert!(matches!(pack(&folder, Some(luma.clone()), &Inputs::none()).unwrap().1, PackOutcome::Packed { .. }));
        crate::luma_file::extract(&luma, &[], &live).unwrap();
        std::fs::create_dir_all(live.join(".cooked")).unwrap();
        std::fs::write(live.join(".cooked").join("kept"), b"the game's").unwrap();
        // Changed and saved: the reload's install writes it there, the game's files stay.
        let manifest = std::fs::read_to_string(folder.join("luma.json")).unwrap().replace("\"R40\"", "\"R40 Twice\"");
        std::fs::write(folder.join("luma.json"), manifest).unwrap();
        let done = install_for_reload(&folder, &Inputs::none(), &found, &[]).unwrap();
        assert!(matches!(&done, Install::Imported { id: Some(id), .. } if id == "test.r40"), "{}", match &done { Install::NotImported { why, .. } => why.clone(), _ => String::new() });
        assert!(std::fs::read_to_string(live.join("luma.json")).unwrap().contains("R40 Twice"));
        assert!(live.join(".cooked").join("kept").is_file());
        // A --settings folder is where the game's mods are.
        assert_eq!(game_mods_folder(&found, &["--settings".into(), "S".into(), "--data".into(), "D".into()]), Path::new("S").join("mods"));
        assert_eq!(game_mods_folder(&found, &[]), dir.path().join("data").join("mods"));
    }

    #[test]
    fn a_need_the_game_does_not_have_is_imported_from_what_nebula_ships() {
        // Owner's playtest: on a fresh Nebula, `run` of a mod that needs LumaKit was refused with L800.
        let dir = tempfile::tempdir().unwrap();
        let program_folder = dir.path().join("bin");
        std::fs::create_dir_all(program_folder.join("luma").join("mods")).unwrap();
        std::fs::write(program_folder.join(crate::installed::PROGRAM), b"").unwrap();
        let found = Installed { pak: dir.path().join("game.pak"), data: dir.path().join("data"), root: None, version: Some(program_folder.clone()) };
        // The game's LumaKit, and the target's toolkit in a folder of the target.
        let kit = dir.path().join("kit");
        assert!(matches!(new_mod(&kit, "lumakit", "LumaKit", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let shipped = program_folder.join("luma").join("mods").join("lumakit.luma");
        assert!(matches!(pack(&kit, Some(shipped.clone()), &Inputs::none()).unwrap().1, PackOutcome::Packed { .. }));
        let tool = dir.path().join("tool");
        assert!(matches!(new_mod(&tool, "test.toolkit", "Toolkit", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let target = dir.path().join("target");
        std::fs::create_dir_all(target.join("luma")).unwrap();
        std::fs::create_dir_all(target.join("dev-toolkit")).unwrap();
        let toolkit = target.join("dev-toolkit").join("toolkit-1.0.0.luma");
        assert!(matches!(pack(&tool, Some(toolkit.clone()), &Inputs::none()).unwrap().1, PackOutcome::Packed { .. }));
        let inputs = Inputs { names: Some(target.join("luma")), ..Inputs::none() };
        // A mod that needs both, and one nobody ships.
        let folder = dir.path().join("m");
        assert!(matches!(new_mod(&folder, "test.m", "M", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let mut manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("luma.json")).unwrap()).unwrap();
        manifest["needs"] = serde_json::json!([{ "id": "lumakit", "version": "*" }, { "id": "test.toolkit", "version": "*" }, { "id": "test.nowhere", "version": "*" }]);
        let luma = dir.path().join("m.luma");
        std::fs::write(folder.join("luma.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        crate::luma_file::write(&crate::luma_file::folder_files(&folder).unwrap(), &luma).unwrap();
        let wanted = needs_to_import(&luma, &found, &inputs, &[], &[]);
        assert_eq!(wanted, [("lumakit".to_string(), shipped.clone()), ("test.toolkit".to_string(), toolkit.clone())]);
        // One the game's mods have already, or one being imported, is not imported again.
        std::fs::create_dir_all(dir.path().join("data").join("mods").join("lumakit")).unwrap();
        assert_eq!(needs_to_import(&luma, &found, &inputs, &[], &["test.toolkit".into()]), []);
        // The mods folder is the one the game's arguments name.
        let settings = dir.path().join("s");
        assert_eq!(needs_to_import(&luma, &found, &inputs, &["--settings".into(), settings.into_os_string()], &[]).len(), 2);
    }

    /// A modpack installs as the game's Mods page imports one: a .lumas the pack check passes goes to the game's mod
    /// tool as it is, a folder is packed first, one the check refuses never reaches the game; and the needs of its
    /// members that no member answers (LumaKit) are imported first.
    #[test]
    fn a_modpack_installs_through_the_pack_check() {
        let dir = tempfile::tempdir().unwrap();
        let program_folder = dir.path().join("bin");
        std::fs::create_dir_all(program_folder.join("luma").join("mods")).unwrap();
        std::fs::write(program_folder.join(crate::installed::PROGRAM), b"").unwrap();
        let found = Installed { pak: dir.path().join("game.pak"), data: dir.path().join("data"), root: None, version: Some(program_folder.clone()) };
        let kit = dir.path().join("kit");
        assert!(matches!(new_mod(&kit, "lumakit", "LumaKit", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let shipped = program_folder.join("luma").join("mods").join("lumakit.luma");
        assert!(matches!(pack(&kit, Some(shipped.clone()), &Inputs::none()).unwrap().1, PackOutcome::Packed { .. }));
        // Two members: the first needs LumaKit and the second; the second needs nothing.
        let pack_folder = dir.path().join("pack");
        std::fs::create_dir_all(pack_folder.join("mods")).unwrap();
        for (id, needs) in [("test.first", serde_json::json!([{ "id": "lumakit", "version": "*" }, { "id": "test.second", "version": "*" }])), ("test.second", serde_json::json!([]))] {
            let folder = dir.path().join(id);
            assert!(matches!(new_mod(&folder, id, id, "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
            let mut manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("luma.json")).unwrap()).unwrap();
            manifest["needs"] = needs;
            std::fs::write(folder.join("luma.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
            crate::luma_file::write(&crate::luma_file::folder_files(&folder).unwrap(), &pack_folder.join("mods").join(format!("{id}.luma"))).unwrap();
        }
        let pack_json = r#"{ "format": "1.0", "id": "test.pack", "version": "1.0.0", "name": "Pack", "summary": "Two mods.", "authors": ["Me"],
  "game": { "id": "RMG" }, "mods": [ { "file": "mods/test.first.luma" }, { "file": "mods/test.second.luma" } ] }"#;
        std::fs::write(pack_folder.join("pack.json"), pack_json).unwrap();
        // The check finds LumaKit where a session's inputs name it (the player's mod folder here).
        let mine = dir.path().join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::copy(&shipped, mine.join("lumakit.luma")).unwrap();
        let inputs = Inputs { mods: Some(mine), ..Inputs::none() };
        let staged = tempfile::tempdir().unwrap();
        // A folder: packed, the check passing it.
        let packed = match checked_luma(&pack_folder, &inputs, staged.path()).unwrap() {
            Ok(file) => file,
            Err(Install::PackRefused(r)) => panic!("{:?}", crate::modpack::report_lines(&r)),
            Err(_) => panic!("not a pack's answer"),
        };
        assert!(crate::modpack::is_modpack(&packed) && packed.is_file());
        // The .lumas: the same file.
        let lumas = dir.path().join("test.pack.lumas");
        std::fs::copy(&packed, &lumas).unwrap();
        assert!(matches!(checked_luma(&lumas, &inputs, staged.path()).unwrap(), Ok(file) if file == lumas));
        // Only LumaKit is imported first: test.second is the pack's own.
        assert_eq!(needs_to_import(&lumas, &found, &inputs, &[], &[]), [("lumakit".to_string(), shipped.clone())]);
        // A .lumas the check refuses (its members' files as stored, the second's checksum wrong) is never imported.
        let wrong = std::fs::read_to_string(pack_folder.join("pack.json")).unwrap().replace(r#"{ "file": "mods/test.second.luma" }"#, r#"{ "file": "mods/test.second.luma", "sha256": "0000000000000000000000000000000000000000000000000000000000000000" }"#);
        std::fs::write(pack_folder.join("pack.json"), wrong).unwrap();
        let refused = dir.path().join("refused.lumas");
        crate::luma_file::write(&crate::luma_file::folder_files(&pack_folder).unwrap(), &refused).unwrap();
        assert!(matches!(checked_luma(&refused, &inputs, staged.path()).unwrap(), Err(Install::PackRefused(_))));
        // A folder the check refuses (a stray file under mods/) is not packed.
        std::fs::write(pack_folder.join("mods").join("stray.luma"), b"x").unwrap();
        let again = tempfile::tempdir().unwrap();
        assert!(matches!(checked_luma(&pack_folder, &inputs, again.path()).unwrap(), Err(Install::PackRefused(_))));
        assert!(!again.path().join("pack.lumas").exists());
    }

    #[test]
    fn a_refused_import_says_the_games_findings_not_its_json() {
        // Owner's playtest: the game's refusal was printed as its JSON line.
        let said = r#"{"folder":"D:/x/mods","results":[{"ok":false,"id":"test.g8","message":"NOT IMPORTED: G8","checked":true,"refused":true,"findings":[{"code":800,"error":true,"file":"luma.json","text":"test.g8 needs lumakit *: it is not installed."}]}],"ok":false}"#;
        let words = refusal_words(said);
        assert_eq!(words, say!("LumaLink.FindingAt", level = say!("LumaLink.Level.Error"), code = 800, message = "test.g8 needs lumakit *: it is not installed.", place = "luma.json"));
        assert!(!words.contains('{') && words.contains("L800"), "{words}");
        // Two findings: one a line; a result with none says its message; an answer with only a message says it.
        let two = r#"{"results":[{"findings":[{"code":"L800","error":true,"text":"a"},{"code":507,"error":false,"text":"b"}]}],"ok":false}"#;
        assert_eq!(refusal_words(two).lines().filter(|l| l.starts_with("  ")).count(), 2);
        assert!(refusal_words(two).contains(&say!("LumaLink.Finding", level = say!("LumaLink.Level.Note"), code = 507, message = "b")));
        assert_eq!(refusal_words(r#"{"results":[{"ok":false,"message":"NOT IMPORTED: G8"}],"ok":false}"#), "NOT IMPORTED: G8");
        assert_eq!(refusal_words(r#"{"ok": false, "message": "no settings folder"}"#), "no settings folder");
        assert_eq!(refusal_words("host: cannot read the game"), "host: cannot read the game");
    }

    #[test]
    fn the_platforms_left_out_say_why_each_is() {
        // Owner's playtest: "Nebula does not run there yet" was wrong for both: it runs on iOS, and on Windows on ARM as x64.
        let lines = not_built_lines(&["windows-arm64", "ios-arm64"]);
        assert_eq!(lines, [say!("LumaLink.Build.NotBuiltForArm", list = "windows-arm64"), say!("LumaLink.Build.NotBuiltForIos", list = "ios-arm64")]);
        assert!(lines.iter().all(|l| !l.contains("does not run there")), "{lines:?}");
        assert!(lines[1].contains("iPhone") && lines[0].contains("windows-x64"));
        assert_eq!(not_built_lines(&["somewhere-new"]), [say!("LumaLink.Build.NotBuiltFor", list = "somewhere-new")]);
        assert!(not_built_lines(&[]).is_empty());
    }

    #[test]
    fn a_mod_tool_answer_that_is_not_its_json_imported_nothing() {
        // MODQA-040: with the game running, the tool says its log's line and exits 0.
        assert!(tool_answer("[    0.000] host: the game is already running").is_none());
        assert!(tool_answer("").is_none());
        assert!(tool_answer(r#"{"ok": false, "message": "no settings folder"}"#).is_none());
        let said = "[    0.010] mods: importing\n{\"folder\": \"D:/x/mods\", \"results\": [{\"id\": \"a.b\"}], \"ok\": true}";
        assert_eq!(tool_answer(said).unwrap().pointer("/results/0/id").and_then(|i| i.as_str()), Some("a.b"));
    }

    #[test]
    fn a_fresh_nebula_gets_the_folder_its_hand_over_record_goes_in() {
        // MODQA-041: the game writes `restarted` only into a folder that is there; a fresh Nebula has no crash folder.
        let dir = tempfile::tempdir().unwrap();
        let found = Installed { pak: dir.path().join("game.pak"), data: dir.path().join("data"), root: None, version: None };
        let mut args = Vec::new();
        let record = hand_over_record(&found, &[], &mut args);
        assert_eq!(record, dir.path().join("data").join("crashes").join("restarted"));
        assert!(record.parent().unwrap().is_dir());
        assert_eq!(args, [OsString::from("--crash-dumps"), dir.path().join("data").join("crashes").into_os_string()]);
        // A folder the arguments name is made, not named again; a record an earlier run left is taken away.
        let named = dir.path().join("dumps");
        std::fs::create_dir_all(&named).unwrap();
        std::fs::write(named.join("restarted"), "1 2").unwrap();
        let mut args = Vec::new();
        let record = hand_over_record(&found, &["--crash-dumps".into(), named.clone().into_os_string()], &mut args);
        assert!(args.is_empty() && record == named.join("restarted") && !record.exists());
        let deep = dir.path().join("a").join("b");
        hand_over_record(&found, &["--crash-dumps".into(), deep.clone().into_os_string()], &mut Vec::new());
        assert!(deep.is_dir());
    }

    #[test]
    fn a_waiting_update_is_put_in_the_mod_folder_in_place() {
        // MODQA-040: the game's import left the new build in .update-<id>; a reload needs it in the mod's folder.
        let dir = tempfile::tempdir().unwrap();
        let (waiting, live) = (dir.path().join(".update-qa.rel"), dir.path().join("qa.rel"));
        let put = |root: &Path, path: &str, bytes: &[u8]| {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), bytes).unwrap();
        };
        put(&waiting, "luma.json", b"{\"v\": 2}");
        put(&waiting, "code/windows-x64/mod.dll", b"new build");
        put(&waiting, "layers/base/textures/Coin/Env2.png", b"same");
        put(&live, "luma.json", b"{\"v\": 1}");
        put(&live, "code/windows-x64/mod.dll", b"old build");
        put(&live, "layers/base/textures/Coin/Env2.png", b"same");
        put(&live, "layers/base/files/Gone.arc", b"stale");
        put(&live, ".cooked/code/1-0", b"the game's own");
        super::put_in_place(&waiting, &live).unwrap();
        assert_eq!(std::fs::read(live.join("code/windows-x64/mod.dll")).unwrap(), b"new build");
        assert_eq!(std::fs::read(live.join("luma.json")).unwrap(), b"{\"v\": 2}");
        assert!(!live.join("layers/base/files/Gone.arc").exists(), "a file the update no longer has");
        assert!(live.join(".cooked/code/1-0").is_file(), "the game's own files stay");
        assert!(!waiting.exists(), "nothing waits for the next start");
    }


    /// An id `build` refuses is said as check says it (L206), naming the mod's folder and the id.
    #[test]
    fn check_by_default_takes_the_platforms_build_makes_by_default() {
        // MODQA-021: check named all nine, so a default build was noted for two platforms the game does not run on.
        let checked = Checked::read(&Inputs::none()).unwrap();
        let built: Vec<&str> = crate::build::targets(&[]).unwrap().iter().map(|t| t.platform).collect();
        assert_eq!(checked.platforms, built);
        assert_eq!(checked.platforms, luma_validate::target::MOD_PLATFORMS);
        let named = Checked::read(&Inputs { platforms: vec!["ios-arm64".into()], ..Inputs::none() }).unwrap();
        assert_eq!(named.platforms, ["ios-arm64"]);
    }

    #[test]
    fn converts_check_names_what_its_counts_are_of() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("f1");
        assert!(matches!(new_mod(&folder, "test.f1", "F1", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let report = validate(&folder, &Inputs::none()).unwrap();
        let lines = check_of_lines(&report, "f1");
        assert_eq!(lines, [say!("LumaLink.Convert.CheckOf", name = "f1", summary = summary_line(&report))]);
        assert!(lines[0].starts_with(&say!("LumaLink.Convert.CheckOf", name = "f1", summary = "")));
        assert_eq!(report_lines(&report).len(), lines.len());
    }

    /// MODQA-047: `check` says the script checker's notes (S0164 for a call that needs a permission luma.json lacks)
    /// and errors, counted on a line of their own. Needs a game's luma folder: LUMALINK_TEST_NAMES.
    #[test]
    #[ignore]
    fn check_says_the_script_checkers_notes_and_errors() {
        let names = PathBuf::from(std::env::var_os("LUMALINK_TEST_NAMES").expect("LUMALINK_TEST_NAMES: a game's luma folder"));
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("p24");
        assert!(matches!(new_mod(&folder, "test.p24", "P24", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        std::fs::create_dir_all(folder.join("source")).unwrap();
        std::fs::write(folder.join("source/main.lum"), "use svc.inspect\n\non start {\n    let ok = inspect.set_grand_stars(3)\n    log \"set {ok}\"\n}\n").unwrap();
        let needs = NeedsFrom { mods: None, no_installed: true };
        let lines = check_scripts(&folder, &names, Some(names.join("sdk")), &needs).unwrap();
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert!(texts.iter().any(|t| t.contains("0164") && t.contains("inspect.progress") && t.contains("source/main.lum:4:22")), "{texts:#?}");
        assert_eq!(texts.last().copied(), Some(say!("LumaLink.Check.Script", errors = 0, notes = 1).as_str()), "{texts:#?}");
        assert!(lines.iter().all(|l| !l.error), "{texts:#?}");
        // An error is one, and makes the line an error.
        std::fs::write(folder.join("source/main.lum"), "on start {\n    let x: int = \"a\"\n}\n").unwrap();
        let lines = check_scripts(&folder, &names, Some(names.join("sdk")), &needs).unwrap();
        let last = lines.last().unwrap();
        assert!(last.error && last.text == say!("LumaLink.Check.Script", errors = 1, notes = 0), "{:#?}", lines.iter().map(|l| &l.text).collect::<Vec<_>>());
        // A mod of no scripts: nothing.
        std::fs::remove_file(folder.join("source/main.lum")).unwrap();
        assert!(check_scripts(&folder, &names, Some(names.join("sdk")), &needs).unwrap().is_empty());
    }

    #[test]
    fn a_mods_own_name_is_read_from_its_folder_and_its_luma() {
        // MODQA-050: the window calls a mod by its name, not its folder's.
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("k8");
        assert!(matches!(new_mod(&folder, "test.k8", "K8 Moon", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        assert_eq!(mod_name(&folder).as_deref(), Some("K8 Moon"));
        let luma = dir.path().join("k8.luma");
        crate::luma_file::write(&crate::luma_file::folder_files(&folder).unwrap(), &luma).unwrap();
        assert_eq!(mod_name(&luma).as_deref(), Some("K8 Moon"));
        assert_eq!(mod_name(dir.path()), None);
    }

    #[test]
    fn a_refused_id_is_said_in_checks_words() {
        let folder = Path::new("mods").join("moon");
        let said = id_error(&folder.join("luma.json"), "../../x".into()).to_string();
        let shown = Finding {
            code: 206,
            level: luma_validate::level_of(206),
            mod_id: None,
            file: folder.display().to_string(),
            line: None,
            column: None,
            pointer: None,
            args: vec![("found", luma_validate::Arg::Text("../../x".into()))],
        };
        assert_eq!(said, luma_validate::message(&shown, text::language()));
        assert!(said.contains("\"../../x\"") && said.contains(&folder.display().to_string()), "{said}");
    }

    /// The character report goes beside the mod folder however the folder is named, `.` and `..` too: never into it.
    #[test]
    fn character_report_is_beside_the_folder() {
        let here = std::env::current_dir().unwrap();
        let parent = here.parent().unwrap().to_path_buf();
        let name = here.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(character_report_file(Path::new("."), "Mario"), parent.join(format!("{name}-mario-character.txt")));
        assert_eq!(character_report_file(&here, "Luigi"), parent.join(format!("{name}-luigi-character.txt")));
        let child = here.join("robo");
        assert_eq!(character_report_file(&child.join("..").join("robo"), "Mario"), here.join("robo-mario-character.txt"));
    }

    /// With no mod folder given, a mod's needs are found beside it, so a library's schemas reach the check.
    #[test]
    fn needs_beside_the_mod_are_found_without_a_mod_folder() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = |id: &str, more: &str| format!(r#"{{"format": "1.0", "id": "{id}", "version": "1.0.0", "name": "T", "summary": "A test.", "authors": ["G"], "game": {{"id": "RMG"}}{more}}}"#);
        let lib = dir.path().join("lib.mod");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("luma.json"), manifest("lib.mod", "")).unwrap();
        let user = dir.path().join("user");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(user.join("luma.json"), manifest("user.mod", r#", "needs": [{"id": "lib.mod", "version": ">=1.0.0"}, {"id": "nowhere.mod"}]"#)).unwrap();
        let found = needed_mods(&user, &Inputs { no_installed: true, ..Inputs::default() });
        assert_eq!(found.iter().map(|m| (m.id.as_str(), m.file.as_str())).collect::<Vec<_>>(), vec![("lib.mod", "lib.mod")]);
    }

    /// Code is out of date until a build is recorded, then again when anything it was built from changes: the source,
    /// luma.json, the self-description, the SDK, or a platform luma.json lists that the build did not make (M-023). A
    /// time changed with the bytes the same is no change; a mod with no source never is out of date.
    #[test]
    fn code_is_out_of_date_when_anything_it_was_built_from_changed() {
        let dir = tempfile::tempdir().unwrap();
        let (data, m, names, sdk) = (dir.path().join("data"), dir.path().join("m"), dir.path().join("names"), dir.path().join("sdk"));
        for d in [&m, &names.join("Game"), &sdk] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(names.join("luma_functions.json"), "{}").unwrap();
        std::fs::write(names.join("Game/A.json"), "{}").unwrap();
        std::fs::write(sdk.join("luma.h"), "").unwrap();
        let data = Some(data.as_path());
        let needs = NeedsFrom { mods: Some(dir.path().join("mods")), no_installed: true };
        std::fs::create_dir_all(dir.path().join("mods/lib/code")).unwrap();
        std::fs::write(dir.path().join("mods/lib/luma.json"), "{\"id\": \"lib\"}").unwrap();
        std::fs::write(dir.path().join("mods/lib/code/lib.lumi"), "one").unwrap();
        let from = BuiltFrom { names: &names, sdk: Some(&sdk), needs: &needs };
        let out = |m: &Path| code_out_of_date_in(data, m, &from);
        let record = |platforms: &[&str]| record_build_in(data, &m, &from, platforms);
        assert!(!out(&m), "no source");
        std::fs::create_dir_all(m.join("source")).unwrap();
        std::fs::write(m.join("luma.json"), "{\"id\": \"moo\", \"code\": {\"platforms\": [\"windows-x64\"]}}").unwrap();
        std::fs::write(m.join("source/main.lum"), "fn a() {}").unwrap();
        assert!(out(&m), "never built");
        assert!(code_out_of_date_in(None, &m, &from), "no data folder: no record");
        // N-4056: code only in a folder of source/, or only C++, is code to build (never rebuilt before).
        for (one, file) in [("in-folder", "source/kit/a.lum"), ("cxx", "source/a.cpp")] {
            let other = dir.path().join(one);
            std::fs::create_dir_all(other.join(file).parent().unwrap()).unwrap();
            std::fs::write(other.join("luma.json"), "{\"id\": \"own\", \"code\": {\"platforms\": [\"windows-x64\"]}}").unwrap();
            std::fs::write(other.join(file), "").unwrap();
            assert!(out(&other), "{file}");
        }
        record(&["windows-x64"]);
        assert!(!out(&m), "built from all of it");
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::OpenOptions::new().write(true).open(m.join("source/main.lum")).unwrap().set_modified(later).unwrap();
        assert!(!out(&m), "a newer time, the same bytes");
        std::fs::write(m.join("source/main.lum"), "fn b() {}").unwrap();
        assert!(out(&m), "the source changed");
        record(&["windows-x64"]);
        std::fs::OpenOptions::new().write(true).open(names.join("Game/A.json")).unwrap().set_modified(later).unwrap();
        assert!(out(&m), "the self-description changed");
        record(&["windows-x64"]);
        std::fs::write(sdk.join("luma.h"), "#pragma once\n").unwrap();
        assert!(out(&m), "the SDK changed");
        record(&["windows-x64"]);
        assert!(!out(&m));
        std::fs::write(m.join("luma.json"), "{\"id\": \"moo\", \"code\": {\"platforms\": [\"windows-x64\", \"linux-x64\"]}}").unwrap();
        record(&["windows-x64"]);
        assert!(out(&m), "luma.json lists a platform the build did not make");
        record(&["windows-x64", "linux-x64"]);
        assert!(!out(&m));
        // A needed mod's interface changes.
        std::fs::write(m.join("luma.json"), "{\"id\": \"moo\", \"needs\": [{\"id\": \"lib\", \"version\": \"*\"}], \"code\": {\"platforms\": [\"windows-x64\"]}}").unwrap();
        record(&["windows-x64"]);
        assert!(!out(&m));
        std::fs::write(dir.path().join("mods/lib/code/lib.lumi"), "two").unwrap();
        assert!(out(&m), "a needed mod's interface changed");
        record(&["windows-x64"]);
        assert!(!out(&m));
        // One record per folder, in data/builds.
        assert_eq!(std::fs::read_dir(dir.path().join("data").join(BUILDS_FOLDER)).unwrap().count(), 1);
    }

    /// A library in the mod folder gives its data schemas to the check of a mod that uses it, as in the game.
    #[test]
    fn a_library_in_the_mod_folder_gives_its_schemas_to_the_mods_that_use_it() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = |id: &str, more: &str| format!(r#"{{"format": "1.0", "id": "{id}", "version": "1.0.0", "name": "T", "summary": "A test.", "authors": ["G"], "game": {{"id": "RMG"}}{more}}}"#);
        let lib = dir.path().join("lib");
        std::fs::create_dir_all(lib.join("code/lib.mod.kit/shop")).unwrap();
        std::fs::write(lib.join("luma.json"), manifest("lib.mod", "")).unwrap();
        std::fs::write(lib.join("code/lib.mod.kit/shop/1.json"), r#"{"type": "object", "properties": {"price": {"type": "integer", "minimum": 0}}}"#).unwrap();
        let user = dir.path().join("user");
        std::fs::create_dir_all(user.join("kit/shop")).unwrap();
        std::fs::write(user.join("luma.json"), manifest("user.mod", r#", "needs": [{"id": "lib.mod", "version": ">=1.0.0"}], "kit": {"lib.mod.shop": 1}"#)).unwrap();
        std::fs::write(user.join("kit/shop/items.json"), r#"{"price": -1}"#).unwrap();
        let installed = mod_folder(dir.path(), &user).unwrap();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].touches.kit_schemas.len(), 1, "{:?}", installed[0].touches);
        let report = luma_validate::validate(&luma_validate::Input {
            source: luma_validate::Source::Folder(&user),
            game: None,
            installed: &installed,
            platforms: &[],
            options: None,
            position: None,
        });
        let codes: Vec<u16> = report.findings.iter().map(|f| f.code).collect();
        assert_eq!(codes, vec![701], "{:?}", report.findings);
        // Without the game the files are not cooked, and the report says so for each one.
        std::fs::create_dir_all(user.join("layers/base/assets")).unwrap();
        std::fs::write(user.join("layers/base/assets/Ball.glb"), b"").unwrap();
        let report = validate(&user, &Inputs { no_installed: true, ..Inputs::default() }).unwrap();
        assert!(report.not_checked.iter().any(|n| n.code == 804 && n.because == "Missing.Store" && n.places == 1), "{:?}", report.not_checked);
    }

    /// A test's own mod with sources is found to be built; one with no sources, and anything inside a found mod's
    /// folder, is not.
    #[test]
    fn a_tests_own_mods_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("m");
        for (f, text) in [
            ("tests/run/test.json", "{}"),
            ("tests/run/server/luma.json", "{}"),
            ("tests/run/server/source/main.lum", "on start { }"),
            ("tests/run/server/tests/x/inner/luma.json", "{}"),
            ("tests/run/server/tests/x/inner/source/main.lum", ""),
            ("tests/other/data/luma.json", "{}"),
        ] {
            let p = m.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let found = test_mods(&m).unwrap();
        let rel: Vec<String> = found.iter().map(|p| p.strip_prefix(&m).unwrap().to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(rel, ["tests/run/server"]);
        assert!(test_mods(&dir.path().join("none")).unwrap().is_empty());
    }

    #[test]
    fn tests_are_found_and_their_results_read() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("m");
        for t in ["tests/b", "tests/a/inner", "tests/a/inner/deeper", "tests/empty"] {
            std::fs::create_dir_all(m.join(t)).unwrap();
        }
        for t in ["tests/b", "tests/a/inner", "tests/a/inner/deeper"] {
            std::fs::write(m.join(t).join("test.json"), "{}").unwrap();
        }
        let found = test_folders(&m).unwrap();
        let rel: Vec<String> = found.iter().map(|p| p.strip_prefix(&m).unwrap().to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(rel, ["tests/a/inner", "tests/a/inner/deeper", "tests/b"]);
        assert!(!has_code(&m));
        std::fs::create_dir_all(m.join("source/x")).unwrap();
        std::fs::write(m.join("source/x/main.lum"), "").unwrap();
        assert!(has_code(&m));
        let file = dir.path().join("result.json");
        std::fs::write(&file, r#"{"harness": 1, "test": "t", "renderer": "d3d12", "verdict": "fail", "reason": "r", "checks": [{"check": "fact m.x is 1", "result": "fail", "actual": 2}]}"#).unwrap();
        let r = test_result(&file).unwrap();
        assert_eq!((r.test.as_str(), r.renderer.as_str(), r.verdict.as_str(), r.reason.as_str()), ("t", "d3d12", "fail", "r"));
        assert_eq!(r.checks, vec![("fact m.x is 1".to_string(), "fail".to_string(), serde_json::json!(2))]);
        std::fs::write(&file, r#"{"test": "t"}"#).unwrap();
        assert!(test_result(&file).is_err());
        let run = TestRun { test: m.clone(), asked: vec!["d3d12".into()], results: vec![], unreadable: vec![], code: 1, said: String::new() };
        assert!(!run.passed(), "no result is no pass");
        // A mod with no tests is refused by name.
        let none = dir.path().join("none");
        std::fs::create_dir_all(&none).unwrap();
        std::fs::write(none.join("luma.json"), "{}").unwrap();
        let setup = TestSetup { bin: dir.path().into(), pak: None, runner: file.clone(), python: "python".into(), work: dir.path().into(), lock: dir.path().join("run.lock"), renderer: None, extension: None, half: None, extra: Vec::new() };
        let e = test(&none, &setup, &|_| Ok(()), &mut |_| {}).err().unwrap();
        assert!(e.to_string().contains("tests"), "{e}");
    }

    /// The Python 3 on the path that runs the stand-in runners: `python3`, else `python` (macOS and Linux name it
    /// `python3` alone). None is a failure, never a test passed by checking nothing (N-4071: with no `python` the
    /// runner's tests said "skipped" and passed).
    fn python3() -> PathBuf {
        for name in ["python3", "python"] {
            let said = std::process::Command::new(name).arg("--version").output();
            if said.is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).starts_with("Python 3")) {
                return name.into();
            }
        }
        panic!("no Python 3 on the path (python3 or python) to run the stand-in runner");
    }

    /// A mod's tests run as one suite: one runner call with every test folder in path order in one work folder, so the
    /// second test, which continues from the first, finds it passed. The runner here stands in for the harness's: it
    /// passes a test unless its continue_from names one that did not pass before it in the same call.
    #[test]
    fn a_mods_tests_run_as_one_suite_so_one_can_continue_from_another() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("m");
        for (t, text) in [("tests/a-first", r#"{"name": "first"}"#), ("tests/b-second", r#"{"name": "second", "continue_from": "first"}"#)] {
            std::fs::create_dir_all(m.join(t)).unwrap();
            std::fs::write(m.join(t).join("test.json"), text).unwrap();
        }
        std::fs::write(m.join("luma.json"), "{}").unwrap();
        let runner = dir.path().join("runner.py");
        std::fs::write(
            &runner,
            r#"import json, pathlib, sys
a = sys.argv[1:]
suite = pathlib.Path(a[1])
work = pathlib.Path(a[a.index("--work") + 1])
lock = pathlib.Path(a[a.index("--lock") + 1])
assert not lock.exists()
lock.write_text("held")
tests = json.loads(suite.read_text())["tests"]
calls = work.parent.parent / "calls.txt"
calls.write_text(calls.read_text() + "x" if calls.exists() else "x")
passed = set()
for t in tests:
    test = json.loads((pathlib.Path(t) / "test.json").read_text())
    after = test.get("continue_from")
    verdict = "pass" if after is None or after in passed else "setup-failed"
    if verdict == "pass":
        passed.add(test["name"])
    # The runner's rule: the renderer --renderer names (lumalink gives Vulkan on Linux, Metal on macOS), else Direct3D 12.
    renderer = a[a.index("--renderer") + 1] if "--renderer" in a else "d3d12"
    out = work / "runs" / suite.parent.name / test["name"] / renderer
    out.mkdir(parents=True)
    (out / "result.json").write_text(json.dumps({"harness": 1, "test": test["name"], "renderer": renderer, "verdict": verdict, "reason": "", "checks": []}))
    print(test["name"], verdict)
lock.unlink()
"#,
        )
        .unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let setup = TestSetup { bin: dir.path().into(), pak: None, runner, python: python3(), work: work.clone(), lock: dir.path().join("run.lock"), renderer: None, extension: None, half: None, extra: Vec::new() };
        let mut heard = Vec::new();
        let runs = test(&m, &setup, &|_| Ok(()), &mut |r| heard.push(r.test.clone())).unwrap();
        assert_eq!(heard.len(), 2);
        let verdicts: Vec<(String, String)> = runs.iter().flat_map(|r| r.results.iter().map(|x| (x.test.clone(), x.verdict.clone()))).collect();
        assert_eq!(verdicts, [("first".to_string(), "pass".to_string()), ("second".to_string(), "pass".to_string())], "{}", runs[0].said);
        assert!(runs.iter().all(|r| r.passed()));
        assert_eq!(std::fs::read_to_string(dir.path().join("calls.txt")).unwrap(), "x", "one runner call for the suite");
        // The suite the runner was given: both folders, whole, in path order.
        let session = std::fs::read_dir(&work).unwrap().flatten().map(|e| e.path()).next().unwrap();
        let suite: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(session.join("suite.json")).unwrap()).unwrap();
        let listed: Vec<String> = suite["tests"].as_array().unwrap().iter().map(|t| t.as_str().unwrap().replace('\\', "/")).collect();
        assert_eq!(listed.len(), 2);
        assert!(listed[0].ends_with("m/tests/a-first") && listed[1].ends_with("m/tests/b-second"), "{listed:?}");
        assert!(std::path::Path::new(&listed[0]).is_absolute());
    }

    /// M-164: a test asked to run on two renderers that left a pass on one passes only when the other passes too, and a
    /// result file that does not read fails that test without losing the other tests' results. The stand-in runner
    /// writes, for test "both" (Direct3D 12 and Vulkan asked), a pass for Direct3D 12 only; for test "torn", a pass for
    /// Direct3D 12 and an unreadable Vulkan result; for test "fine", a pass.
    #[test]
    fn the_runner_is_given_this_systems_renderer_when_none_is_named() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("test.json"), "{}").unwrap();
        assert_eq!(renderer_to_give(Some("d3d11")), Some("d3d11"), "a named renderer is the one given");
        let given = renderer_to_give(None);
        let expected: &[&str] = if cfg!(target_os = "linux") {
            &["vulkan"]
        } else if cfg!(target_os = "macos") {
            &["metal"]
        } else {
            &["d3d12"]
        };
        assert_eq!(asked_renderers(dir.path(), given), expected);
        if cfg!(windows) {
            std::fs::write(dir.path().join("test.json"), r#"{"renderers": ["vulkan", "d3d11"]}"#).unwrap();
            assert_eq!(asked_renderers(dir.path(), given), ["vulkan", "d3d11"], "on Windows a test's own list stands");
        }
    }

    #[test]
    fn a_test_passes_only_when_every_renderer_asked_left_a_pass() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("m");
        for (t, text) in [
            ("tests/a-both", r#"{"name": "both", "renderers": ["d3d12", "vulkan"]}"#),
            ("tests/b-torn", r#"{"name": "torn", "renderers": ["d3d12", "vulkan"]}"#),
            ("tests/c-fine", r#"{"name": "fine"}"#),
        ] {
            std::fs::create_dir_all(m.join(t)).unwrap();
            std::fs::write(m.join(t).join("test.json"), text).unwrap();
        }
        std::fs::write(m.join("luma.json"), "{}").unwrap();
        let runner = dir.path().join("runner.py");
        std::fs::write(
            &runner,
            r#"import json, pathlib, sys
a = sys.argv[1:]
suite = pathlib.Path(a[1])
work = pathlib.Path(a[a.index("--work") + 1])
def put(test, renderer, text):
    out = work / "runs" / suite.parent.name / test / renderer
    out.mkdir(parents=True)
    (out / "result.json").write_text(text)
ok = lambda t, r: json.dumps({"harness": 1, "test": t, "renderer": r, "verdict": "pass", "reason": "", "checks": []})
# The runner's rule: the renderer --renderer names, else each test's own list. "both" leaves a pass on its first renderer
# only; "torn" a pass on its first and an unreadable result on the rest.
named = [a[a.index("--renderer") + 1]] if "--renderer" in a else None
first = (named or ["d3d12"])[0]
put("both", first, ok("both", first))
put("torn", first, ok("torn", first))
for r in (named or ["d3d12", "vulkan"])[1:]:
    put("torn", r, "{ not json")
put("fine", first, ok("fine", first))
"#,
        )
        .unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let setup = TestSetup { bin: dir.path().into(), pak: None, runner, python: python3(), work, lock: dir.path().join("run.lock"), renderer: None, extension: None, half: None, extra: Vec::new() };
        let runs = test(&m, &setup, &|_| Ok(()), &mut |_| {}).expect("one unreadable result does not lose every result");
        let verdict: Vec<(String, bool, usize)> =
            runs.iter().map(|r| (r.test.file_name().unwrap().to_string_lossy().into_owned(), r.passed(), r.results.len())).collect();
        // Where no renderer is given (Windows) each test runs on its own list, and a test with two passes only on both.
        // Where this system's renderer is given (Linux, macOS), each runs on that one alone.
        let two = asked_renderers(&m.join("tests").join("a-both"), renderer_to_give(None)).len() == 2;
        assert_eq!(
            verdict,
            [("a-both".to_string(), !two, 1), ("b-torn".to_string(), !two, 1), ("c-fine".to_string(), true, 1)],
            "{}",
            runs[0].said
        );
    }

    /// N-4059: two tests whose runs would share a folder (one name, or names one folder on Windows) are refused by name
    /// before anything runs; a test named `..` (the folder above its suite's) that left no result reads none, not every
    /// other test's: before, it read the whole runs folder and passed on another test's pass.
    #[test]
    fn a_tests_results_are_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let setup_in = |dir: &Path, runner: PathBuf| TestSetup {
            bin: dir.into(), pak: None, runner, python: python3(), work: dir.join("work"), lock: dir.join("run.lock"),
            renderer: None, extension: None, half: None, extra: Vec::new(),
        };
        for (a, b) in [("same", "same"), ("Same", "same."), ("x-folder", "")] {
            let m = dir.path().join(format!("m-{a}-{b}"));
            // A test.json with no name runs under its folder's name.
            let named = |n: &str| if n.is_empty() { "{}".to_string() } else { format!(r#"{{"name": "{n}"}}"#) };
            for (t, text) in [("tests/a", named(a)), ("tests/x-folder", named(b))] {
                std::fs::create_dir_all(m.join(t)).unwrap();
                std::fs::write(m.join(t).join("test.json"), text).unwrap();
            }
            std::fs::write(m.join("luma.json"), "{}").unwrap();
            let e = test(&m, &setup_in(dir.path(), dir.path().join("none.py")), &|_| Ok(()), &mut |_| {}).err().unwrap();
            let expected = say!("LumaLink.Test.SameName", name = run_name(&m.join("tests").join("x-folder")), first = m.join("tests").join("a").display(), second = m.join("tests").join("x-folder").display());
            assert_eq!(e.to_string(), expected, "{a} {b}");
        }
        let m = dir.path().join("m");
        for (t, text) in [("tests/a-up", r#"{"name": ".."}"#), ("tests/b-fine", r#"{"name": "fine"}"#)] {
            std::fs::create_dir_all(m.join(t)).unwrap();
            std::fs::write(m.join(t).join("test.json"), text).unwrap();
        }
        std::fs::write(m.join("luma.json"), "{}").unwrap();
        // The stand-in leaves a pass for "fine" and nothing for "..", as a runner that stopped on it would.
        let runner = dir.path().join("runner.py");
        std::fs::write(
            &runner,
            r#"import json, pathlib, sys
a = sys.argv[1:]
suite = pathlib.Path(a[1])
work = pathlib.Path(a[a.index("--work") + 1])
renderer = a[a.index("--renderer") + 1] if "--renderer" in a else "d3d12"
out = work / "runs" / suite.parent.name / "fine" / renderer
out.mkdir(parents=True)
(out / "result.json").write_text(json.dumps({"harness": 1, "test": "fine", "renderer": renderer, "verdict": "pass", "reason": "", "checks": []}))
"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("work")).unwrap();
        let runs = test(&m, &setup_in(dir.path(), runner), &|_| Ok(()), &mut |_| {}).unwrap();
        let verdict: Vec<(String, bool, usize)> =
            runs.iter().map(|r| (r.test.file_name().unwrap().to_string_lossy().into_owned(), r.passed(), r.results.len())).collect();
        assert_eq!(verdict, [("a-up".to_string(), false, 0), ("b-fine".to_string(), true, 1)], "{}", runs[0].said);
    }

    /// N-4057: the walks of format, test and its results go into folders, never through a link to one: a link to the
    /// mod's own folder inside it (a modder's shortcut) is passed over. Before, each walk went round it until the path
    /// was too long or the stack ran out.
    #[test]
    fn walks_pass_over_links_to_folders() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("m");
        for (f, text) in [("tests/t/test.json", "{}"), ("tests/t/helper/luma.json", "{}"), ("tests/t/helper/source/a.lum", ""), ("x/a.lum", "")] {
            let p = m.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        crate::files::link_folder(&m, &m.join("tests/t/up"));
        crate::files::link_folder(&m, &m.join("x/up"));
        let rel = |found: Vec<PathBuf>| -> Vec<String> { found.iter().map(|p| p.strip_prefix(&m).unwrap().to_string_lossy().replace('\\', "/")).collect() };
        assert_eq!(rel(test_folders(&m).unwrap()), ["tests/t"]);
        assert_eq!(rel(test_mods(&m).unwrap()), ["tests/t/helper"]);
        assert_eq!(rel(format(std::slice::from_ref(&m), true).unwrap().into_iter().map(|(p, _)| p).collect()), ["tests/t/helper/source/a.lum", "x/a.lum"]);
        let mut results = Vec::new();
        result_files(&m, &mut results);
        assert!(results.is_empty());
    }

    /// N-4058: a new mod is made where its folder's parent is not there yet (`lumalink new mods/first`): its check is made
    /// in the system's temporary folder, not beside it.
    #[test]
    fn a_new_mod_is_made_where_its_parent_is_not_there_yet() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("mods/more/first");
        assert!(matches!(new_mod(&folder, "test.first", "First", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        assert!(folder.join("luma.json").is_file() && folder.join("layers/base/files").is_dir());
        assert_eq!(std::fs::read_dir(dir.path().join("mods/more")).unwrap().count(), 1, "nothing left beside it");
    }

    /// A new mod is for this Nebula release and those after it, and the range is checked with no game files: one for a
    /// later release is refused (L803), never left unchecked.
    #[test]
    fn a_new_mod_names_its_nebula_release_and_the_range_is_checked_offline() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("m");
        assert!(matches!(new_mod(&folder, "test.range", "Range", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(folder.join("luma.json")).unwrap()).unwrap();
        assert_eq!(manifest["nebula"], format!(">={}", crate::targets::floor()));
        let report = validate(&folder, &Inputs::none()).unwrap();
        assert!(report.passed() && !report.not_checked.iter().any(|n| n.code == 803), "{:?} {:?}", report.findings, report.not_checked);

        let later = std::fs::read_to_string(folder.join("luma.json")).unwrap().replace(&format!(">={}", crate::targets::floor()), ">=3.0.0");
        std::fs::write(folder.join("luma.json"), later).unwrap();
        let (report, outcome) = pack(&folder, None, &Inputs::none()).unwrap();
        assert!(matches!(outcome, PackOutcome::Errors), "{:?}", report.findings);
        assert!(report.findings.iter().any(|f| f.code == 803), "{:?}", report.findings);
    }

    #[test]
    fn a_packed_mod_lists_extracts_and_verifies_against_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("m");
        assert!(matches!(new_mod(&folder, "test.round", "Round", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        // Nothing in it needs the game, so it packs with no inputs.
        let (report, outcome) = pack(&folder, None, &Inputs::none()).unwrap();
        let PackOutcome::Packed { file, .. } = outcome else { panic!("not packed: {:?} {:?}", report.findings, report.not_checked) };
        let LumaList::Entries { entries, damaged } = list_luma(&file).unwrap() else { panic!("unreadable") };
        assert!(damaged.is_empty() && entries.iter().any(|e| e.name == "luma.json"));
        let out = dir.path().join("out");
        let written = extract_luma(&file, &[], &out).unwrap().unwrap_or_else(|f| panic!("{f:?}"));
        assert!(written.iter().any(|n| n == "luma.json") && out.join("luma.json").is_file());
        assert_eq!(std::fs::read(out.join("luma.json")).unwrap(), std::fs::read(folder.join("luma.json")).unwrap());
        assert!(matches!(verify(&file, &folder).unwrap(), Ok(bytes) if bytes as u64 == std::fs::metadata(&file).unwrap().len()));
        // A change to the folder is named as a difference.
        std::fs::write(folder.join("luma.json"), b"{}").unwrap();
        let differences = verify(&file, &folder).unwrap().expect_err("differences");
        assert!(differences.iter().any(|d| matches!(d, Difference::Differs(name) if name == "luma.json")));
    }

    /// Makes `dir` take no new file or folder; false when this system will not (an account that may write anywhere).
    fn take_nothing_new(dir: &Path, on: bool) -> bool {
        #[cfg(windows)]
        {
            let everyone = "*S-1-1-0";
            let args: Vec<String> = if on { vec!["/deny".into(), format!("{everyone}:(WD,AD)")] } else { vec!["/remove:d".into(), everyone.into()] };
            let made = std::process::Command::new("icacls").arg(dir).args(&args).output().is_ok_and(|o| o.status.success());
            if !made || !on {
                return made;
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(if on { 0o555 } else { 0o755 })).unwrap();
            if !on {
                return true;
            }
        }
        let probe = dir.join("probe");
        let refused = std::fs::write(&probe, b"").is_err();
        let _ = std::fs::remove_file(&probe);
        refused
    }

    /// N-4065: a .luma is verified where it lies, in a folder that takes no new file (a shared or read-only folder),
    /// and nothing is written. Before, the folder was packed again to a file beside the .luma, so the check stopped
    /// there with "cannot write".
    #[test]
    fn a_luma_is_verified_in_a_folder_that_takes_no_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("m");
        assert!(matches!(new_mod(&folder, "test.round", "Round", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let (report, outcome) = pack(&folder, None, &Inputs::none()).unwrap();
        let PackOutcome::Packed { file, .. } = outcome else { panic!("not packed: {:?} {:?}", report.findings, report.not_checked) };
        let shelf = dir.path().join("shelf");
        std::fs::create_dir(&shelf).unwrap();
        let luma = shelf.join("round.luma");
        std::fs::rename(&file, &luma).unwrap();
        if !take_nothing_new(&shelf, true) {
            take_nothing_new(&shelf, false);
            eprintln!("skipped: this account may add to any folder");
            return;
        }
        let same = verify(&luma, &folder);
        std::fs::write(folder.join("extra.txt"), b"x").unwrap();
        let other = verify(&luma, &folder);
        let left: Vec<_> = std::fs::read_dir(&shelf).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(take_nothing_new(&shelf, false));
        assert!(matches!(same.unwrap(), Ok(bytes) if bytes as u64 == std::fs::metadata(&luma).unwrap().len()));
        let differences = other.unwrap().expect_err("differences");
        assert!(matches!(differences.as_slice(), [Difference::OnlyInFolder(name)] if name == "extra.txt"));
        assert_eq!(left, vec![std::ffi::OsString::from("round.luma")]);
    }

    #[test]
    fn a_new_mod_is_checked_before_it_is_written_and_packs_with_every_rule_said() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad");
        assert!(matches!(new_mod(&bad, "9no", "Name", "One line.", &[]).unwrap(), NewMod::Refused(_)));
        assert!(!bad.exists(), "a refused mod writes nothing");
        let good = dir.path().join("good");
        assert!(matches!(new_mod(&good, "test.mod", "Name", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        assert!(good.join("luma.json").is_file() && good.join("layers/base/files").is_dir());
        // A need with no mod folder to find it in is not checked, so pack refuses and says so.
        let need = crate::add::Part::Need { id: "test.kit".into(), version: ">=0.1.0".into() };
        assert!(matches!(crate::add::add(&good, &need, &Inputs::none()).unwrap(), crate::add::Added::Done { .. }));
        let (report, outcome) = pack(&good, None, &Inputs::none()).unwrap();
        assert!(report.passed());
        assert!(matches!(outcome, PackOutcome::Unchecked));
        assert!(report.not_checked.iter().any(|n| n.code == 800 && n.because == "Missing.ModFolder" && n.places == 1), "{:?}", report.not_checked);
        let lines = report_lines(&report);
        assert_eq!(lines.last().unwrap(), &summary_line(&report));
        // With LumaLink's mod folder the need is found there, or named missing when it is not.
        let mods = dir.path().join("mods");
        std::fs::create_dir(&mods).unwrap();
        let found = Inputs { mods: Some(mods.clone()), ..Inputs::none() };
        assert!(matches!(new_mod(&mods.join("kit"), "test.kit", "Kit", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let report = validate(&good, &found).unwrap();
        assert!(report.passed() && report.not_checked.iter().all(|n| n.code != 800), "{:?} {:?}", report.findings, report.not_checked);
        std::fs::remove_dir_all(mods.join("kit")).unwrap();
        let report = validate(&good, &found).unwrap();
        assert!(report.findings.iter().any(|f| f.code == 800), "{:?}", report.findings);
    }

    #[test]
    fn a_folder_packed_from_inside_the_mod_folder_is_not_another_installed_mod() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("mods");
        std::fs::create_dir(&mods).unwrap();
        let folder = mods.join("tweak");
        assert!(matches!(new_mod(&folder, "test.tweak", "Tweak", "One line.", &["Me".into()]).unwrap(), NewMod::Made(_)));
        let inputs = Inputs { mods: Some(mods.clone()), ..Inputs::none() };
        let output = dir.path().join("tweak.luma");
        let (report, outcome) = pack(&folder, Some(output.clone()), &inputs).unwrap();
        assert!(report.passed(), "{:?}", report.findings);
        match outcome {
            PackOutcome::Packed { file, .. } => assert_eq!(file, output),
            PackOutcome::WrittenFails(again) => panic!("{:?}", again.findings),
            _ => panic!("not packed: {:?}", report.not_checked),
        }
        // Another mod in the folder with the same id is still one.
        let twin = mods.join("twin");
        std::fs::create_dir(&twin).unwrap();
        std::fs::copy(folder.join("luma.json"), twin.join("luma.json")).unwrap();
        let (report, outcome) = pack(&folder, Some(dir.path().join("again.luma")), &inputs).unwrap();
        assert!(matches!(outcome, PackOutcome::Errors) && report.findings.iter().any(|f| f.code == 802), "{:?}", report.findings);
    }

    #[test]
    fn explain_gives_the_template_and_refuses_unknown_codes() {
        let (number, level, template) = explain("L302").unwrap();
        assert_eq!((number, level), (302, Level::Error));
        assert!(template.contains("{mod}") && template.contains("{file}"));
        assert!(explain("L9999").is_err() && explain("nope").is_err());
        assert!(not_built("build").is_some() && not_built("pack").is_none() && not_built("test").is_none());
    }

    #[test]
    fn the_installed_game_fills_only_the_inputs_not_named() {
        use crate::installed::GameLink;
        use crate::targets::{Session, Target};
        let found = Installed { pak: "a/game.pak".into(), data: "d".into(), root: None, version: None };
        let ready = Session { target: Target::own(), link: GameLink::Ready { installed: found, nebula_version: None } };
        let named = Inputs { game: Some("mine.pak".into()), ..Inputs::default() };
        assert_eq!(named.resolved(&ready).game, Some(PathBuf::from("mine.pak")));
        assert_eq!(Inputs::default().resolved(&ready).game, Some(PathBuf::from("a/game.pak")));
        assert_eq!(Inputs::none().resolved(&ready).game, None);
        // A Nebula of another version gives nothing: not its game files, not its self-description.
        let other = Session { link: GameLink::VersionMismatch { installed_version: Some("2.0.0-beta.1".into()), target_name: "Nebula 2.0".into(), required_nebula: "2.0.0".into(), found_store: Some(40), wanted_store: 61 }, ..ready };
        let resolved = Inputs::default().resolved(&other);
        assert_eq!((resolved.game.is_some(), resolved.names), (other.target.imported_game().is_some(), None));
    }

    /// `add character --as`: a path that is no mod path is refused by name before the game or the model is read, and
    /// nothing is written into the mod.
    #[test]
    fn add_character_as_refuses_a_path_outside_the_assets() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("m");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("luma.json"), "{}").unwrap();
        let no_pak = dir.path().join("no.pak");
        for bad in ["../Gold", "C:/Gold", "a\\b", "Gold.gltf", ""] {
            let e = add_character(Path::new("no.glb"), &folder, "mario", Some(bad), &[], &no_pak, &Inputs::none()).err().unwrap();
            assert_eq!(e.to_string(), say!("LumaLink.Character.AsPath", value = bad), "{bad}");
        }
        assert!(!folder.join("layers").exists());
    }

    /// A .luma whose entry names reach outside the folder it is written into (a parent step, a root, a drive, a
    /// backslash, a name Windows takes as a device) is refused by its container rules before a byte is written, and
    /// nothing is written anywhere; a whole one is written (M13: `lumalink extract` on a downloaded file).
    #[test]
    fn an_entry_named_outside_the_folder_is_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data.txt");
        std::fs::write(&data, b"x").unwrap();
        let json = dir.path().join("luma.json");
        std::fs::write(&json, br#"{"id": "x.y", "version": "1.0.0"}"#).unwrap();
        let file = |name: &str| luma_file::FolderFile { name: name.to_string(), path: data.clone() };
        let bad = [
            "../escape.txt",
            "layers/base/files/../../../escape.txt",
            "/escape.txt",
            "C:/escape.txt",
            "C:escape.txt",
            "layers\\..\\..\\escape.txt",
            "//server/share/escape.txt",
            "layers/base/files/CON",
            "layers/base/files/aux.txt",
            "layers/base/files/x.",
        ];
        let root = dir.path().join("deep").join("er");
        for (i, name) in bad.iter().enumerate() {
            let luma = dir.path().join(format!("bad{i}.luma"));
            luma_file::write(&[luma_file::FolderFile { name: "luma.json".into(), path: json.clone() }, file(name)], &luma).unwrap();
            let into = root.join(format!("out{i}"));
            std::fs::create_dir_all(&into).unwrap();
            for names in [Vec::new(), vec![name.to_string()]] {
                let got = extract_luma(&luma, &names, &into);
                assert!(matches!(&got, Ok(Err(found)) if !found.is_empty()), "{name}: {:?}", got.map(|r| r.map_err(|f| f.len())));
            }
            assert_eq!(std::fs::read_dir(&into).unwrap().count(), 0, "{name}: written into the folder");
        }
        // Nothing reached a parent: the only files are the inputs and the .luma files.
        let mut stray = Vec::new();
        let mut stack = vec![dir.path().to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.file_name().is_some_and(|n| n.to_string_lossy().contains("escape")) {
                    stray.push(p);
                }
            }
        }
        assert!(stray.is_empty(), "{stray:?}");
        assert!(!dir.path().parent().unwrap().join("escape.txt").exists());
        // The same container with a good name is written.
        let luma = dir.path().join("good.luma");
        luma_file::write(&[luma_file::FolderFile { name: "luma.json".into(), path: json.clone() }, file("layers/base/files/a.txt")], &luma).unwrap();
        let into = root.join("good");
        std::fs::create_dir_all(&into).unwrap();
        let got = extract_luma(&luma, &[], &into).unwrap();
        assert_eq!(got.map_err(|f| f.len()), Ok(vec!["luma.json".to_string(), "layers/base/files/a.txt".to_string()]));
        assert_eq!(std::fs::read(into.join("layers/base/files/a.txt")).unwrap(), b"x");
    }
}

/// One line a build says: on the error stream when `to_stderr` (clang's own output, already ending in a newline).
#[derive(Clone, Debug)]
pub struct BuildLine {
    pub text: String,
    pub error: bool,
    pub to_stderr: bool,
}

/// Why a build made no libraries, past what its lines say.
#[derive(Clone, Debug)]
pub enum BuildFailed {
    /// The mod's scripts have this many errors, each a line.
    Script(usize),
    /// Platforms clang failed for, said in one line.
    Platforms(String),
}

/// What a build said, and whether it failed.
#[derive(Clone, Debug, Default)]
pub struct BuildOutcome {
    pub lines: Vec<BuildLine>,
    pub failed: Option<BuildFailed>,
}

/// The SDK folder (the game's luma.h): `sdk` when given, else LUMA_INCLUDE, else the `sdk` folder of the game's
/// self-description `names`, where Nebula installs the headers of the version that runs.
pub fn sdk_folder(sdk: Option<PathBuf>, names: Option<&Path>) -> Option<PathBuf> {
    sdk.or_else(|| std::env::var_os("LUMA_INCLUDE").filter(|v| !v.is_empty()).map(PathBuf::from))
        .or_else(|| names.map(|n| n.join("sdk")).filter(|s| s.join("luma.h").is_file()))
}

/// Whether a mod folder's code needs building before it is packed or played against the game's self-description
/// `names` and the SDK `sdk`, with the mods it needs from `needs`: it has source, and its last build
/// ([`record_build`]) was made from something else: other source or luma.json, another LumaLink, another
/// self-description or SDK, another interface of a needed mod, or fewer platforms than luma.json lists. With no record
/// (never built here, or no data folder) it is out of date.
pub fn code_out_of_date(folder: &Path, names: &Path, sdk: Option<&Path>, needs: &NeedsFrom) -> bool {
    code_out_of_date_in(update::data_folder().as_deref(), folder, &BuiltFrom { names, sdk, needs })
}

/// Records that `folder`'s code was just built from what it holds now, against `names` and `sdk` with the mods it
/// needs from `needs`, for `platforms`.
pub fn record_build(folder: &Path, names: &Path, sdk: Option<&Path>, needs: &NeedsFrom, platforms: &[&str]) {
    record_build_in(update::data_folder().as_deref(), folder, &BuiltFrom { names, sdk, needs }, platforms);
}

/// What a build is made from beyond the mod's folder.
struct BuiltFrom<'a> {
    names: &'a Path,
    sdk: Option<&'a Path>,
    needs: &'a NeedsFrom,
}

/// The folder of build records in LumaLink's data folder (see [`update::own_data_files`]).
pub const BUILDS_FOLDER: &str = "builds";

fn code_out_of_date_in(data: Option<&Path>, folder: &Path, from: &BuiltFrom<'_>) -> bool {
    if !folder.is_dir() || !has_source(folder) {
        return false;
    }
    let Some(record) = data.map(|d| build_record_path(d, folder)) else { return true };
    let Ok(text) = std::fs::read_to_string(record) else { return true };
    let Some((built, platforms)) = text.split_once("\nplatforms ") else { return true };
    let built_for: Vec<&str> = platforms.split_whitespace().collect();
    let listed = crate::build::listed_platforms(folder);
    built != build_inputs(folder, from) || !listed.iter().all(|p| built_for.contains(&p.as_str())) || listed.is_empty()
}

fn record_build_in(data: Option<&Path>, folder: &Path, from: &BuiltFrom<'_>, platforms: &[&str]) {
    let Some(data) = data else { return };
    let record = build_record_path(data, folder);
    if let Some(parent) = record.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // A record not written only means the next pack or play builds again.
    let _ = crate::files::write_whole(&record, format!("{}\nplatforms {}", build_inputs(folder, from), platforms.join(" ")).as_bytes());
}

/// `<data>/builds/<folder's name hashed>.txt`: one record per mod folder on this machine.
fn build_record_path(data: &Path, folder: &Path) -> PathBuf {
    let full = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let name = full.to_string_lossy();
    let name = if cfg!(windows) { name.to_lowercase() } else { name.into_owned() };
    data.join(BUILDS_FOLDER).join(format!("{:016x}.txt", fnv1a(name.as_bytes())))
}

/// What a build of `folder` is made from, a line each: this LumaLink's program (size and time); the self-description
/// and the SDK, each as its count of files and a hash of every file's name, size and time (16 000 files: no reading);
/// each file of the mod's source and its luma.json, by name and a hash of its bytes (a copy or a checkout that only
/// touches times is no change); each needed mod's interface, where the build finds it, by a hash of its bytes.
fn build_inputs(folder: &Path, from: &BuiltFrom<'_>) -> String {
    let (names, sdk) = (from.names, from.sdk);
    use std::fmt::Write;
    let mut out = String::new();
    let stamp = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())));
    let program = std::env::current_exe().ok();
    let _ = writeln!(out, "lumalink {} {:?}", update::VERSION, program.as_deref().and_then(stamp));
    for (what, root) in [("names", Some(names)), ("sdk", sdk)] {
        let Some(root) = root else { continue };
        let files = files_under(root);
        let all: String = files.iter().map(|(name, path)| format!("{name} {:?}\n", stamp(path))).collect();
        let _ = writeln!(out, "{what} {} {:016x}", files.len(), fnv1a(all.as_bytes()));
    }
    let source = files_under(&folder.join("source")).into_iter().map(|(n, p)| (format!("source/{n}"), p));
    for (name, path) in std::iter::once(("luma.json".to_string(), folder.join("luma.json"))).chain(source) {
        let _ = writeln!(out, "mod {name} {:016x}", std::fs::read(&path).map_or(0, |b| fnv1a(&b)));
    }
    let shipped = Some(names.join("mods")).filter(|p| p.is_dir());
    let places = crate::build::Places { mods: from.needs.mods.as_deref(), no_installed: from.needs.no_installed, shipped: shipped.as_deref() };
    for (id, lumi) in crate::build::needed_interfaces(folder, places) {
        let _ = writeln!(out, "need {id} {:?}", lumi.and_then(|p| std::fs::read(p).ok()).map(|b| fnv1a(&b)));
    }
    out
}

/// Every file under `root` with its name from `root` (`/` separators), by name.
fn files_under(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(root) {
                out.push((rel.to_string_lossy().replace('\\', "/"), p));
            }
        }
    }
    out.sort();
    out
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Whether a mod folder has code to build: what the build compiles, anywhere under `source/` ([`has_code`]; N-4056:
/// the top of `source/` only, and no C++, so code kept in a folder was never found out of date and an old library
/// was packed).
pub fn has_source(folder: &Path) -> bool {
    has_code(folder)
}

/// What `check` adds for a mod of LumaScript (MODQA-047): the script checker's errors and notes (S-codes), as `build`
/// says them, and a count line of its own; nothing for a mod of no scripts. The C is written to a folder thrown away,
/// and no library is built.
pub fn check_scripts(folder: &Path, names: &Path, sdk: Option<PathBuf>, needs: &NeedsFrom) -> Result<Vec<BuildLine>> {
    use crate::build::{self, BuildError};
    let mut rows = Names::from_rows_folder(names, 1).map_err(|e| rows_error(names, e))?;
    rows.api = 1;
    if rows.types.is_none() {
        bail!(say!("LumaLink.Build.NoTypes", folder = names.display(), file = luma_validate::names::TYPES_FILE));
    }
    let Some(sdk) = sdk else {
        bail!(say!("LumaLink.Build.NoSdk", folder = names.join("sdk").display()));
    };
    let (mut game, unread) = build::game_of(&rows, names, Some(&sdk)).map_err(game_error)?;
    game.mods_folder = needs.mods.clone();
    game.no_installed = needs.no_installed;
    let mut out: Vec<BuildLine> = unread.iter().map(|e| BuildLine { text: say!("LumaLink.Build.ServiceUnread", why = e), error: true, to_stderr: true }).collect();
    let work = tempfile::tempdir().context(say!("LumaLink.Build.NoWork"))?;
    let (notes, errors) = match build::generate(folder, &game, work.path()) {
        Ok((_, _, notes)) => (notes, Vec::new()),
        Err(BuildError::Script(errors)) => {
            let (errors, notes): (Vec<_>, Vec<_>) = errors.into_iter().partition(|(_, d)| !lumascript::diag::is_note(d.code));
            (notes, errors)
        }
        Err(BuildError::NoScripts(_)) => return Ok(Vec::new()),
        Err(BuildError::Read(path, e)) => return Err(anyhow::Error::new(e).context(say!("LumaLink.CannotRead", path = path.display()))),
        Err(BuildError::Write(path, e)) => return Err(anyhow::Error::new(e).context(say!("LumaLink.Build.CannotWrite", path = path.display()))),
        Err(BuildError::NoId(path)) => bail!(say!("LumaLink.Build.NoId", path = path.display())),
        Err(BuildError::BadId { path, id }) => return Err(id_error(&path, id)),
        Err(BuildError::Manifest { path, line, column, what, detail }) => return Err(manifest_error(&path, line, column, what, detail)),
        // The rest are a library build's alone (platforms, clang, the SDK's linker script): none is the checker's.
        Err(_) => return Ok(out),
    };
    for (file, d) in errors.iter().chain(&notes) {
        out.push(BuildLine { text: crate::script::line(file, d), error: !lumascript::diag::is_note(d.code), to_stderr: false });
    }
    out.push(BuildLine { text: say!("LumaLink.Check.Script", errors = errors.len(), notes = notes.len()), error: !errors.is_empty(), to_stderr: false });
    Ok(out)
}

/// A mod's own name (its luma.json `name`), from its folder or its .luma; None when it has none to read.
pub fn mod_name(path: &Path) -> Option<String> {
    let manifest = if path.is_dir() {
        std::fs::read(path.join("luma.json")).ok()
    } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("luma")) {
        crate::luma_file::read_entry(path, "luma.json").ok()
    } else {
        None
    };
    let value: serde_json::Value = serde_json::from_slice(&manifest?).ok()?;
    value.get("name")?.as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string)
}

/// Where [`build_mod`] takes the mods a mod needs from ([`crate::build::needed_folder`]).
#[derive(Clone, Debug, Default)]
pub struct NeedsFrom {
    /// The modder's mod folder (`--mods`): there and in the mods the game comes with, nowhere else.
    pub mods: Option<PathBuf>,
    /// Leave out the installed game's mods (`--no-installed`).
    pub no_installed: bool,
}

impl From<&Inputs> for NeedsFrom {
    fn from(inputs: &Inputs) -> NeedsFrom {
        NeedsFrom { mods: inputs.mods.clone(), no_installed: inputs.no_installed }
    }
}

/// Builds a mod's code (`lumalink build`): the game's names from `names`, the SDK `sdk` (see [`sdk_folder`]), clang
/// (the one LumaLink ships when None), in `work` (a temporary folder when None), for `platforms` (all when empty),
/// with the mods it needs from `needs`.
pub fn build_mod(folder: &Path, names: &Path, sdk: Option<PathBuf>, clang: Option<PathBuf>, work: Option<PathBuf>, platforms: &[String], needs: &NeedsFrom) -> Result<BuildOutcome> {
    build_mod_as(folder, names, sdk, clang, work, platforms, needs, false)
}

/// As [`build_mod`]; with `tests` the test build `lumalink test` runs (build::build_as), never recorded as the mod's.
#[allow(clippy::too_many_arguments)]
pub fn build_mod_as(folder: &Path, names: &Path, sdk: Option<PathBuf>, clang: Option<PathBuf>, work: Option<PathBuf>, platforms: &[String], needs: &NeedsFrom, tests: bool) -> Result<BuildOutcome> {
    use crate::build::{self, BuildError};
    let mut rows = Names::from_rows_folder(names, 1).map_err(|e| rows_error(names, e))?;
    rows.api = 1;
    // Without the types file every game type is unknown and each call would be refused one by one: say why once.
    if rows.types.is_none() {
        bail!(say!("LumaLink.Build.NoTypes", folder = names.display(), file = luma_validate::names::TYPES_FILE));
    }
    let Some(sdk) = sdk else {
        bail!(say!("LumaLink.Build.NoSdk", folder = names.join("sdk").display()));
    };
    let mut out = BuildOutcome::default();
    let say_line = |out: &mut BuildOutcome, text: String, error: bool| out.lines.push(BuildLine { text, error, to_stderr: false });
    // The services the SDK's headers declare: their calls are kind 5 imports the loader checks. A service header the
    // compiler cannot read is said (its scripts then find no such module, S0027).
    let (mut game, unread) = build::game_of(&rows, names, Some(&sdk)).map_err(game_error)?;
    game.mods_folder = needs.mods.clone();
    game.no_installed = needs.no_installed;
    for e in &unread {
        out.lines.push(BuildLine { text: say!("LumaLink.Build.ServiceUnread", why = e), error: true, to_stderr: true });
    }
    let clang = clang.unwrap_or_else(build::default_clang);
    let temp;
    let work = match work {
        Some(w) => w,
        None => {
            temp = tempfile::tempdir().context(say!("LumaLink.Build.NoWork"))?;
            temp.path().to_path_buf()
        }
    };
    let platforms_asked = platforms;
    match build::build_as(folder, &game, &sdk, &clang, &work, platforms, tests) {
        Ok(built) => {
            for (file, d) in &built.notes {
                say_line(&mut out, crate::script::line(file, d), false);
            }
            for (file, line, function) in &built.kept {
                say_line(&mut out, say!("LumaLink.Build.Kept", file = format!("source/{file}"), line = line, function = function), false);
            }
            // A test build's copy records this system for the game to load it: not the mod's, so not said.
            for platform in built.recorded.iter().filter(|_| !tests) {
                say_line(&mut out, say!("LumaLink.Build.PlatformRecorded", platform = platform), false);
            }
            for (_, library, bytes) in &built.libraries {
                say_line(&mut out, say!("LumaLink.Build.Built", path = library.display(), bytes = bytes, c = built.c_bytes, imports = built.imports.len()), false);
            }
            let platforms: Vec<&str> = built.libraries.iter().map(|(p, _, _)| *p).collect();
            // A build that named no platform: the ones the game does not run on yet are said, not left out in silence.
            if platforms_asked.is_empty() && !tests && !platforms.is_empty() {
                let left: Vec<&str> = luma_validate::PLATFORMS.iter().copied().filter(|p| !platforms.contains(p)).collect();
                for line in not_built_lines(&left) {
                    say_line(&mut out, line, false);
                }
            }
            if !tests {
                record_build(folder, names, Some(&sdk), needs, &platforms);
            }
        }
        Err(BuildError::Script(errors)) => {
            for (file, d) in &errors {
                say_line(&mut out, crate::script::line(file, d), true);
            }
            say_line(&mut out, say!("LumaLink.Build.ScriptErrors", count = errors.len()), true);
            out.failed = Some(BuildFailed::Script(errors.len()));
        }
        Err(BuildError::Platforms { failed, built }) => {
            // Each platform that failed by name with what clang said; the ones built were recorded.
            for (platform, code, output) in &failed {
                out.lines.push(BuildLine { text: output.clone(), error: true, to_stderr: true });
                say_line(&mut out, say!("LumaLink.Build.PlatformFailed", platform = platform, code = code), true);
            }
            let names: Vec<&str> = failed.iter().map(|(p, _, _)| *p).collect();
            out.failed = Some(BuildFailed::Platforms(say!("LumaLink.Build.PlatformsFailed", count = failed.len(), list = names.join(", "), built = built.len())));
        }
        Err(BuildError::UnknownPlatform(p)) => bail!(say!("LumaLink.UnknownPlatform", value = p, list = luma_validate::PLATFORMS.join(", "))),
        Err(BuildError::NoLinkerScript(path)) => bail!(say!("LumaLink.Build.NoLinkerScript", path = path.display())),
        Err(BuildError::Read(path, e)) => return Err(anyhow::Error::new(e).context(say!("LumaLink.CannotRead", path = path.display()))),
        Err(BuildError::Write(path, e)) => return Err(anyhow::Error::new(e).context(say!("LumaLink.Build.CannotWrite", path = path.display()))),
        Err(BuildError::NoId(path)) => bail!(say!("LumaLink.Build.NoId", path = path.display())),
        Err(BuildError::BadId { path, id }) => return Err(id_error(&path, id)),
        Err(BuildError::Manifest { path, line, column, what, detail }) => return Err(manifest_error(&path, line, column, what, detail)),
        Err(BuildError::NoScripts(folder)) => bail!(say!("LumaLink.Build.NoScripts", folder = folder.display())),
        Err(BuildError::NoSdk(folder)) => bail!(say!("LumaLink.Build.NoSdk", folder = folder.display())),
        Err(BuildError::NoClang(path, e)) => return Err(anyhow::Error::new(e).context(say!("LumaLink.Build.NoClang", path = path.display()))),
        Err(BuildError::ClangVersion { path, found }) => bail!(say!("LumaLink.Build.ClangVersion", expected = build::LLVM, path = path.display(), found = found)),
    }
    Ok(out)
}

/// Builds a mod of C alone with its own entry (`build::build_c`) for `platforms`, against `sdk` with LumaLink's clang;
/// each platform that failed is said with what clang said.
pub fn build_c_mod(folder: &Path, sdk: Option<PathBuf>, platforms: &[String]) -> Result<()> {
    use crate::build::{self, BuildError};
    let Some(sdk) = sdk else {
        bail!(say!("LumaLink.Build.NoSdk", folder = folder.display()));
    };
    let work = folder.join("work");
    match build::build_c(folder, &sdk, &build::default_clang(), &work, platforms) {
        Ok(_) => Ok(()),
        Err(BuildError::Platforms { failed, .. }) => {
            let mut text = String::new();
            for (platform, code, output) in &failed {
                text.push_str(output);
                text.push_str(&say!("LumaLink.Build.PlatformFailed", platform = platform, code = code));
                text.push('\n');
            }
            bail!(text.trim_end().to_string())
        }
        Err(BuildError::UnknownPlatform(p)) => bail!(say!("LumaLink.UnknownPlatform", value = p, list = luma_validate::PLATFORMS.join(", "))),
        Err(BuildError::NoLinkerScript(path)) => bail!(say!("LumaLink.Build.NoLinkerScript", path = path.display())),
        Err(BuildError::Read(path, e)) => Err(anyhow::Error::new(e).context(say!("LumaLink.CannotRead", path = path.display()))),
        Err(BuildError::Write(path, e)) => Err(anyhow::Error::new(e).context(say!("LumaLink.Build.CannotWrite", path = path.display()))),
        Err(BuildError::NoSdk(folder)) => bail!(say!("LumaLink.Build.NoSdk", folder = folder.display())),
        Err(BuildError::NoClang(path, e)) => Err(anyhow::Error::new(e).context(say!("LumaLink.Build.NoClang", path = path.display()))),
        Err(BuildError::ClangVersion { path, found }) => bail!(say!("LumaLink.Build.ClangVersion", expected = build::LLVM, path = path.display(), found = found)),
        Err(other) => bail!("{other:?}"),
    }
}

/// Why the game's description does not read, in the chosen language.
pub fn game_error(e: crate::build::GameError) -> anyhow::Error {
    use crate::build::{FactoryError, GameError, TablesError};
    match e {
        GameError::Tables(TablesError::Read(path, e)) => anyhow::Error::new(e).context(say!("LumaLink.CannotRead", path = path.display())),
        GameError::Tables(TablesError::NotJson { path, line, column }) | GameError::Factory(FactoryError::NotJson { path, line, column }) => {
            anyhow::anyhow!(say!("LumaLink.SelfNotJson", path = path.display(), line = line, column = column))
        }
        GameError::Tables(TablesError::Shape(path)) => anyhow::anyhow!(say!("LumaLink.Build.TablesShape", path = path.display())),
        GameError::Factory(FactoryError::Shape(path)) => anyhow::anyhow!(say!("LumaLink.Build.FactoryShape", path = path.display())),
    }
}
