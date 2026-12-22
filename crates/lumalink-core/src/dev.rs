// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! Dev mode (docs/modding/lumalink/reload.md 4 and 5; CONTRACT-M1-M2 8): a mod folder played in Nebula. Each change of
//! the folder is built (its source) and put into the game's mods, then reloaded in the running game by kind: its code,
//! textures, shaders, tables, messages or luma.json. LumaLink is told how each went. A Nebula that serves Dev Mode
//! (`"dev_mode": true` in its capabilities.json) is started with a [`Session`]: saves of its own, and the dev toolkit
//! pinned on.

use crate::jobs::{BuildLine, Game};
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// What a reload request asks the game to load again (CONTRACT-M1-M2 8.3), in the order a change's requests go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// luma.json: checked again; its name, summary and options show at once, and the answer says when a restart is
    /// needed (permissions, needs, code or layers changed).
    Manifest,
    /// The mod's code, swapped in the running game.
    Code,
    Textures,
    /// The mod's shaders built again; on an error the ones before stay.
    Shaders,
    /// The mod's other files (stage tables, models, sounds): read again, a stage's at its next load.
    Tables,
    Messages,
}

impl Kind {
    pub const WORDS: [&'static str; 6] = ["manifest", "code", "textures", "shaders", "tables", "messages"];
    pub const ALL: [Kind; 6] = [Kind::Manifest, Kind::Code, Kind::Textures, Kind::Shaders, Kind::Tables, Kind::Messages];

    pub fn word(self) -> &'static str {
        Kind::WORDS[self as usize]
    }

    pub fn named(word: &str) -> Option<Kind> {
        Kind::WORDS.iter().position(|w| *w == word).map(|i| Kind::ALL[i])
    }

    /// The kind in the person's words.
    pub fn words(self) -> String {
        match self {
            Kind::Manifest => crate::say!("LumaLink.Dev.Kind.manifest"),
            Kind::Code => crate::say!("LumaLink.Dev.Kind.code"),
            Kind::Textures => crate::say!("LumaLink.Dev.Kind.textures"),
            Kind::Shaders => crate::say!("LumaLink.Dev.Kind.shaders"),
            Kind::Tables => crate::say!("LumaLink.Dev.Kind.tables"),
            Kind::Messages => crate::say!("LumaLink.Dev.Kind.messages"),
        }
    }
}

/// The kind a changed file of a mod folder asks to reload, by its package path (`/` between parts): luma.json, and
/// the files under `layers/<layer>/`. Any other file is not in the package the game reads, so it asks nothing.
pub fn kind_of(path: &str) -> Option<Kind> {
    let lower = path.to_ascii_lowercase();
    if lower == "luma.json" {
        return Some(Kind::Manifest);
    }
    let parts: Vec<&str> = lower.split('/').collect();
    if parts.len() < 3 || parts[0] != "layers" {
        return None;
    }
    let inner = &parts[2..];
    let ending = inner.last().and_then(|name| name.rsplit_once('.')).map(|(_, e)| e).unwrap_or("");
    Some(if inner.contains(&"shaders") || ending == "hlsl" {
        Kind::Shaders
    } else if inner.contains(&"messagedata") || ending == "bmg" {
        Kind::Messages
    } else if inner.contains(&"textures") || matches!(ending, "png" | "dds" | "tga" | "jpg" | "jpeg" | "bti" | "ktx2") {
        Kind::Textures
    } else {
        Kind::Tables
    })
}

/// The line that says a mod plays in Dev Mode and what the game reloads of it (`served`, code first).
pub fn playing(id: &str, served: &BTreeSet<Kind>) -> String {
    if served.iter().all(|k| *k == Kind::Code) {
        return crate::say!("LumaLink.Run.DevMode", id = id);
    }
    let order = [Kind::Code].into_iter().chain(Kind::ALL.into_iter().filter(|k| *k != Kind::Code));
    let kinds: Vec<String> = order.filter(|k| served.contains(k)).map(Kind::words).collect();
    crate::say!("LumaLink.Run.DevModeFiles", id = id, kinds = kinds.join(", "))
}

/// What a watch saw since the last look.
pub enum Event {
    /// Its source changed: it is being built.
    Building,
    /// The build's lines, and whether it built.
    Built { lines: Vec<BuildLine>, ok: bool },
    /// The mod did not go into the game's mods: why.
    NotInstalled(String),
    /// The game was asked to reload a kind of the mod (the request's number).
    Asked { n: u64, kind: Kind, paths: usize },
    /// The game's answer.
    Reloaded(Answer),
    /// Files of a kind the game does not reload changed ([`Watch::serving`]): they show at its next start.
    Later(Kind),
    /// The game ended: the watch is over.
    GameEnded,
}

/// The game's `<id>.result` (reload.md 4; CONTRACT-M1-M2 8.3).
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub n: Option<u64>,
    /// The kind it reloaded (code when the game does not say).
    pub kind: Kind,
    pub ok: bool,
    /// Why it did not load again, in the game's words ("" when ok); for tables, what to do to see a change.
    pub why: String,
    pub took_out: Vec<String>,
    pub started: Vec<String>,
    pub frames: u64,
    /// How long it took, in milliseconds.
    pub ms: u64,
    /// How many it reloaded (textures swapped, shaders built...).
    pub count: u64,
    /// The change shows only after the game is started again (luma.json's permissions, needs, code or layers).
    pub restart: bool,
}

impl Answer {
    pub fn parse(text: &str) -> Option<Answer> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let list = |key: &str| v.get(key).and_then(|l| l.as_array()).map(|l| l.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let whole = |key: &str| v.get(key).and_then(|f| f.as_u64()).unwrap_or(0);
        Some(Answer {
            n: v.get("n").and_then(|n| n.as_u64()),
            kind: v.get("kind").and_then(|k| k.as_str()).and_then(Kind::named).unwrap_or(Kind::Code),
            ok: v.get("ok")?.as_bool()?,
            why: v.get("why").and_then(|w| w.as_str()).unwrap_or_default().to_string(),
            took_out: list("took_out"),
            started: list("started"),
            frames: whole("frames"),
            ms: whole("ms"),
            count: whole("count"),
            restart: v.get("restart").and_then(|r| r.as_bool()).unwrap_or(false),
        })
    }

    /// An answer the game wrote that is not of the answer's form: its text is why.
    fn unreadable(n: u64, kind: Kind, text: &str) -> Answer {
        Answer { n: Some(n), kind, ok: false, why: text.trim().to_string(), took_out: vec![], started: vec![], frames: 0, ms: 0, count: 0, restart: false }
    }
}

/// Each file's path, time and size: the source's, then everything else's (the built code, `code/`, and names starting
/// with a dot left out).
type Row = (PathBuf, Option<SystemTime>, u64);
type Snapshot = (Vec<Row>, Vec<Row>);

fn snapshot(folder: &Path) -> Snapshot {
    let mut source = vec![];
    let mut other = vec![];
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') || (dir == folder && name == "code") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            let row = (path.clone(), meta.modified().ok(), meta.len());
            if path.starts_with(folder.join("source")) { source.push(row) } else { other.push(row) }
        }
    }
    source.sort();
    other.sort();
    (source, other)
}

/// The package paths (`/` between parts) of the files added, changed or removed between two looks.
fn changed(folder: &Path, before: &[Row], now: &[Row]) -> BTreeSet<String> {
    let old: BTreeMap<&PathBuf, &Row> = before.iter().map(|r| (&r.0, r)).collect();
    let new: BTreeMap<&PathBuf, &Row> = now.iter().map(|r| (&r.0, r)).collect();
    let package = |p: &Path| p.strip_prefix(folder).unwrap_or(p).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    let mut paths = BTreeSet::new();
    for (path, row) in &new {
        if old.get(path) != Some(row) {
            paths.insert(package(path));
        }
    }
    for path in old.keys().filter(|p| !new.contains_key(*p)) {
        paths.insert(package(path));
    }
    paths
}

/// Builds a mod folder: its lines, and whether it built.
pub type Build<'a> = dyn FnMut(&Path) -> Result<(Vec<BuildLine>, bool)> + 'a;
/// Puts a mod folder into the game's mods: None, or why not.
pub type Put<'a> = dyn FnMut(&Path) -> Result<Option<String>> + 'a;

/// A mod folder played in the game in dev mode.
pub struct Watch {
    folder: PathBuf,
    id: String,
    /// <the game's mods>/.reload: the requests and results.
    reload: PathBuf,
    game: Game,
    seen: Snapshot,
    n: u64,
    /// A request written, its answer not yet read.
    waiting: Option<(u64, Kind)>,
    /// The source changed while a request stood: built once the answer is read.
    held: bool,
    /// The kinds changed and not yet put into the game's mods, with their files.
    pending: BTreeMap<Kind, BTreeSet<String>>,
    /// Putting the mod into the game's mods failed: tried again at the next change.
    blocked: bool,
    /// Requests to write once the one before is answered, in turn.
    queue: VecDeque<(Kind, Vec<String>)>,
    /// The kinds the game reloads (`Installed::reload_kinds`); code always.
    served: BTreeSet<Kind>,
    ended: bool,
}

impl Watch {
    /// The folder as it is now is the one the game started with.
    pub fn new(folder: &Path, id: &str, mods: &Path, game: Game) -> Watch {
        let reload = mods.join(".reload");
        // An answer left from an earlier session is not this one's.
        let _ = std::fs::remove_file(reload.join(format!("{id}.result")));
        let _ = std::fs::remove_file(reload.join(format!("{id}.request")));
        Watch {
            folder: folder.to_path_buf(),
            id: id.to_string(),
            reload,
            game,
            seen: snapshot(folder),
            n: 0,
            waiting: None,
            held: false,
            pending: BTreeMap::new(),
            blocked: false,
            queue: VecDeque::new(),
            served: Kind::ALL.into_iter().collect(),
            ended: false,
        }
    }

    /// Only the kinds the game reloads are put into it and asked for (code always: a Nebula without Dev Mode reloads
    /// code for every request, CONTRACT-M1-M2 8.3); a change of another kind is said ([`Event::Later`]) and shows at the
    /// game's next start.
    pub fn serving(mut self, kinds: &BTreeSet<Kind>) -> Watch {
        self.served = kinds.iter().copied().chain([Kind::Code]).collect();
        self
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    /// One look (every half second or so): `build` builds the folder (its lines and whether it built), `install` puts it
    /// into the game's mods (None, or why not).
    pub fn poll(&mut self, build: &mut Build, install: &mut Put) -> Result<Vec<Event>> {
        let mut events = vec![];
        if self.ended {
            return Ok(events);
        }
        if self.game.ended() {
            self.ended = true;
            events.push(Event::GameEnded);
            return Ok(events);
        }
        if let Some((n, kind)) = self.waiting {
            let result = self.reload.join(format!("{}.result", self.id));
            let Ok(text) = std::fs::read_to_string(&result) else {
                if snapshot(&self.folder).0 != self.seen.0 {
                    self.held = true;
                }
                return Ok(events);
            };
            let _ = std::fs::remove_file(&result);
            match Answer::parse(&text) {
                Some(answer) if answer.n.is_none_or(|got| got == n) => {
                    self.waiting = None;
                    events.push(Event::Reloaded(answer));
                }
                Some(_) => {} // an earlier request's answer
                None => {
                    self.waiting = None;
                    events.push(Event::Reloaded(Answer::unreadable(n, kind, &text)));
                }
            }
            if self.waiting.is_some() {
                return Ok(events);
            }
        }
        let now = snapshot(&self.folder);
        let source = now.0 != self.seen.0 || self.held;
        let mut moved = source;
        if now.1 != self.seen.1 {
            let mut later = BTreeSet::new();
            // A file outside the package (a readme, notes) asks nothing.
            for path in changed(&self.folder, &self.seen.1, &now.1) {
                match kind_of(&path) {
                    Some(kind) if self.served.contains(&kind) => {
                        self.pending.entry(kind).or_default().insert(path);
                        moved = true;
                    }
                    Some(kind) => {
                        later.insert(kind);
                    }
                    None => {}
                }
            }
            events.extend(later.into_iter().map(Event::Later));
            self.seen.1 = now.1;
        }
        if source {
            self.held = false;
            events.push(Event::Building);
            let (lines, ok) = build(&self.folder)?;
            // What the build wrote (its code, luma.json's platforms) is not a change.
            self.seen = snapshot(&self.folder);
            events.push(Event::Built { lines, ok });
            if !ok {
                return Ok(events);
            }
            self.pending.entry(Kind::Code).or_default();
        }
        if moved {
            self.blocked = false;
        }
        if !self.pending.is_empty() && !self.blocked {
            if let Some(why) = install(&self.folder)? {
                self.blocked = true;
                events.push(Event::NotInstalled(why));
                return Ok(events);
            }
            for (kind, paths) in std::mem::take(&mut self.pending) {
                // Code is reloaded whole: its request names no files.
                let paths = if kind == Kind::Code { vec![] } else { paths.into_iter().collect() };
                self.queue.retain(|(k, _)| *k != kind);
                self.queue.push_back((kind, paths));
            }
        }
        if self.waiting.is_none() {
            if let Some((kind, paths)) = self.queue.pop_front() {
                self.n += 1;
                self.ask(self.n, kind, &paths)?;
                self.waiting = Some((self.n, kind));
                events.push(Event::Asked { n: self.n, kind, paths: paths.len() });
            }
        }
        Ok(events)
    }

    /// <id>.request written whole, then renamed into place.
    fn ask(&self, n: u64, kind: Kind, paths: &[String]) -> Result<()> {
        std::fs::create_dir_all(&self.reload).with_context(|| self.reload.display().to_string())?;
        let part = self.reload.join(format!("{}.request.part", self.id));
        let request = self.reload.join(format!("{}.request", self.id));
        let text = serde_json::json!({ "n": n, "kind": kind.word(), "paths": paths }).to_string();
        std::fs::write(&part, format!("{text}\n")).with_context(|| part.display().to_string())?;
        std::fs::rename(&part, &request).with_context(|| request.display().to_string())?;
        Ok(())
    }
}

/// The folder session files are written in, under LumaLink's data folder (the game takes a session only from there or
/// the system's temporary folder).
pub const SESSIONS: &str = "dev-sessions";
/// A target's folder that holds the dev toolkit (`<target>/dev-toolkit/*.luma`), pinned on in every Dev Mode session.
pub const TOOLKIT: &str = "dev-toolkit";
/// The most entries each list of a session takes.
pub const MOST_LISTED: usize = 64;
/// How long the game has to take a session before LumaLink says Dev Mode is off.
pub const TAKE_WITHIN: Duration = Duration::from_secs(30);

/// The saves a Dev Mode session plays on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Saves {
    /// Saves of the session's own, under the game's saves (`dev/`); the player's are never written.
    #[default]
    Isolated,
    /// The player's own saves.
    Main,
    /// A file with every star, in a folder of its own.
    Preset120,
}

impl Saves {
    pub const WORDS: [&'static str; 3] = ["isolated", "main", "preset:120stars"];
    pub const ALL: [Saves; 3] = [Saves::Isolated, Saves::Main, Saves::Preset120];

    /// Its name in a list of choices (the LumaLink window's).
    pub fn label(self) -> String {
        match self {
            Saves::Isolated => crate::say!("LumaLink.Window.DevSaves.isolated"),
            Saves::Main => crate::say!("LumaLink.Window.DevSaves.main"),
            Saves::Preset120 => crate::say!("LumaLink.Window.DevSaves.preset"),
        }
    }

    pub fn word(self) -> &'static str {
        Saves::WORDS[self as usize]
    }

    pub fn named(word: &str) -> Option<Saves> {
        Saves::ALL.into_iter().find(|s| s.word() == word)
    }
}

/// What LumaLink says when the game took a session on `saves`.
pub fn session_words(saves: Saves) -> String {
    match saves {
        Saves::Isolated => crate::say!("LumaLink.Run.DevSession.isolated"),
        Saves::Main => crate::say!("LumaLink.Run.DevSession.main"),
        Saves::Preset120 => crate::say!("LumaLink.Run.DevSession.preset"),
    }
}

/// What a session asks of the game.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// The mods whose reload requests the game takes.
    pub dev_mods: Vec<String>,
    /// Their folders.
    pub watch: Vec<PathBuf>,
    pub saves: Saves,
    /// .luma files loaded pinned on, for this session only.
    pub mandatory: Vec<PathBuf>,
}

/// A Dev Mode session file (CONTRACT-M1-M2 8.2), written for one start of the game by this process.
pub struct Session {
    pub file: PathBuf,
    pub nonce: String,
}

/// Whether the game took a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    /// It wrote the session's nonce to `<file>.ack`: Dev Mode is on.
    Taken,
    /// Not yet; or the game ended or took too long: Dev Mode is off, and its log says why.
    Not,
    /// It wrote another nonce: another start took it.
    Other,
}

impl Session {
    /// The session written in `folder` (made when missing): whole, then renamed into place. Sessions left there more
    /// than an hour old are removed.
    pub fn write(folder: &Path, plan: &Plan) -> Result<Session> {
        for (name, count) in [("dev_mods", plan.dev_mods.len()), ("watch", plan.watch.len()), ("mandatory", plan.mandatory.len())] {
            if count > MOST_LISTED {
                bail!("{name}: {count} entries, at most {MOST_LISTED}");
            }
        }
        if let Some(id) = plan.dev_mods.iter().find(|id| !crate::build::id_ok(id)) {
            bail!("{id}: not a mod id");
        }
        let whole = |p: &Path| std::path::absolute(p).with_context(|| p.display().to_string());
        let watch = plan.watch.iter().map(|p| whole(p)).collect::<Result<Vec<_>>>()?;
        let mandatory = plan.mandatory.iter().map(|p| whole(p)).collect::<Result<Vec<_>>>()?;
        // The game takes only names ending in ".luma", in that case.
        if let Some(p) = mandatory.iter().find(|p| !p.to_string_lossy().ends_with(".luma")) {
            bail!("{}: not a .luma file", p.display());
        }
        let text = |p: &PathBuf| p.to_string_lossy().replace('\\', "/");
        let nonce = nonce()?;
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let body = serde_json::json!({
            "format": 1,
            "nonce": nonce,
            "parent_pid": std::process::id(),
            "dev_mods": plan.dev_mods,
            "watch": watch.iter().map(text).collect::<Vec<_>>(),
            "save": plan.saves.word(),
            "mandatory": mandatory.iter().map(text).collect::<Vec<_>>(),
            "created": utc_text(now),
        });
        std::fs::create_dir_all(folder).with_context(|| folder.display().to_string())?;
        sweep(folder);
        let file = folder.join(format!("session-{}.json", &nonce[..12]));
        let part = file.with_extension("json.part");
        std::fs::write(&part, format!("{}\n", serde_json::to_string_pretty(&body)?)).with_context(|| part.display().to_string())?;
        std::fs::rename(&part, &file).with_context(|| file.display().to_string())?;
        Ok(Session { file, nonce })
    }

    /// The game's arguments that start it with this session.
    pub fn args(&self) -> Vec<OsString> {
        vec!["--dev-mode".into(), "1".into(), "--dev-session".into(), self.file.clone().into_os_string()]
    }

    fn ack(&self) -> PathBuf {
        let mut name = self.file.clone().into_os_string();
        name.push(".ack");
        PathBuf::from(name)
    }

    /// Whether the game has taken it, now.
    pub fn took(&self) -> Took {
        match std::fs::read_to_string(self.ack()) {
            Ok(text) if text.trim() == self.nonce => Took::Taken,
            Ok(_) => Took::Other,
            Err(_) => Took::Not,
        }
    }

    /// Waits for the game to take it, while `game` runs and for at most `most`.
    pub fn wait(&self, game: &mut Game, most: Duration) -> Took {
        let start = std::time::Instant::now();
        loop {
            let took = self.took();
            if took != Took::Not {
                return took;
            }
            if game.ended() {
                // It may have taken it just before it ended.
                return self.took();
            }
            if start.elapsed() >= most {
                return Took::Not;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// The session's files removed (the game removes the session itself when it takes it).
    pub fn end(self) {
        let _ = std::fs::remove_file(self.ack());
        let _ = std::fs::remove_file(&self.file);
    }
}

/// Where sessions are written: LumaLink's data folder, else the system's temporary folder.
pub fn sessions_folder() -> PathBuf {
    crate::update::data_folder().unwrap_or_else(|| std::env::temp_dir().join("LumaLink")).join(SESSIONS)
}

/// The dev toolkit of a target's folder (the first `.luma` of its `dev-toolkit` folder, by name; the game takes no
/// other case of the ending), when it has one.
pub fn toolkit(target: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(target.join(TOOLKIT))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "luma"))
        .collect();
    found.sort();
    found.into_iter().next()
}

/// The dev toolkit a session of the mod `playing` loads.
#[derive(Debug, PartialEq)]
pub enum Toolkit {
    /// The target's, loaded with the mod.
    Bundled(PathBuf),
    /// The mod played is the dev toolkit itself (the target's has its id): it is played, and the target's copy is not
    /// loaded over it.
    Own(PathBuf),
    /// The target has none.
    None,
}

/// The dev toolkit of a session of the mod `playing` (its id), from the target's folder.
pub fn toolkit_for(target: Option<&Path>, playing: &str) -> Toolkit {
    let Some(kit) = target.and_then(toolkit) else { return Toolkit::None };
    let id = crate::luma_file::read_entry(&kit, "luma.json")
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|m| m.get("id")?.as_str().map(str::to_string));
    if id.as_deref() == Some(playing) {
        Toolkit::Own(kit)
    } else {
        Toolkit::Bundled(kit)
    }
}

/// Session files and their acks older than an hour: no game will take them any more.
fn sweep(folder: &Path) {
    let old = |p: &Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(3600));
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("session-")) && old(&path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// 32 lower-case hex digits from the system's random source.
fn nonce() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("random: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Unix seconds as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn utc_text(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Days since 1970-01-01 to a civil date (H. Hinnant's days_from_civil, inverted).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Playing the dev toolkit's own project (MODQA-062): the target's copy, with the same id, is not loaded over it;
    /// any other mod gets the target's toolkit; a target without one, none.
    #[test]
    fn the_toolkits_own_project_is_played_not_the_targets_copy() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        assert!(matches!(crate::jobs::new_mod(&project, "lumakit-dev-toolkit", "Toolkit", "One line.", &["Me".into()]).unwrap(), crate::jobs::NewMod::Made(_)));
        let target = dir.path().join("target");
        std::fs::create_dir_all(target.join(TOOLKIT)).unwrap();
        let kit = target.join(TOOLKIT).join("lumakit-dev-toolkit-1.0.2.luma");
        crate::luma_file::write(&crate::luma_file::folder_files(&project).unwrap(), &kit).unwrap();
        assert_eq!(toolkit_for(Some(&target), "lumakit-dev-toolkit"), Toolkit::Own(kit.clone()));
        assert_eq!(toolkit_for(Some(&target), "my-mod"), Toolkit::Bundled(kit));
        assert_eq!(toolkit_for(Some(&dir.path().join("none")), "my-mod"), Toolkit::None);
        assert_eq!(toolkit_for(None, "my-mod"), Toolkit::None);
    }

    #[test]
    fn the_games_answer_is_read() {
        let a = Answer::parse(r#"{"n": 3, "ok": false, "took_out": ["a", "b"], "started": ["a"], "frames": 12, "why": "b: L506", "code": 506, "names": [], "values": []}"#).unwrap();
        assert_eq!(
            a,
            Answer { n: Some(3), kind: Kind::Code, ok: false, why: "b: L506".into(), took_out: vec!["a".into(), "b".into()], started: vec!["a".into()], frames: 12, ms: 0, count: 0, restart: false }
        );
        assert_eq!(Answer::parse(r#"{"n": null, "ok": true}"#).unwrap().n, None);
        assert!(Answer::parse("not json").is_none());
        let t = Answer::parse(r#"{"n": 7, "kind": "textures", "ok": true, "ms": 41, "count": 3, "took_out": [], "started": [], "frames": 2, "why": "", "code": null, "names": [], "values": [], "restart": false}"#).unwrap();
        assert_eq!((t.kind, t.ms, t.count, t.restart), (Kind::Textures, 41, 3, false));
        assert!(Answer::parse(r#"{"n": 8, "kind": "manifest", "ok": true, "restart": true}"#).unwrap().restart);
    }

    #[test]
    fn the_source_and_the_rest_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path();
        std::fs::create_dir_all(f.join("source")).unwrap();
        std::fs::create_dir_all(f.join("code/windows-x64")).unwrap();
        std::fs::write(f.join("source/main.lum"), "a").unwrap();
        std::fs::write(f.join("luma.json"), "{}").unwrap();
        std::fs::write(f.join("code/windows-x64/mod.dll"), "x").unwrap();
        std::fs::write(f.join(".hidden"), "x").unwrap();
        let (source, other) = snapshot(f);
        assert_eq!(source.len(), 1);
        assert_eq!(other.iter().map(|r| r.0.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>(), vec!["luma.json"]);
    }

    #[test]
    fn each_changed_file_asks_its_kind() {
        let cases = [
            ("luma.json", Some(Kind::Manifest)),
            ("layers/base/textures/x.png", Some(Kind::Textures)),
            ("layers/base/files/LayoutData/Timer.arc/timg/Clock.png", Some(Kind::Textures)),
            ("layers/base/assets/shaders/Stripes.hlsl", Some(Kind::Shaders)),
            ("layers/base/assets/shaders/Stripes.shader.json", Some(Kind::Shaders)),
            ("layers/base/merge/MessageData/messages.json", Some(Kind::Messages)),
            ("layers/base/patches/StageData/EggStarGalaxy.arc/jmp/placement/common/objinfo.json", Some(Kind::Tables)),
            ("layers/base/assets/Ding.wav", Some(Kind::Tables)),
            ("README.md", None),
            ("layers/notes.txt", None),
            ("icon.png", None),
        ];
        for (path, kind) in cases {
            assert_eq!(kind_of(path), kind, "{path}");
        }
        for kind in Kind::ALL {
            assert_eq!(Kind::named(kind.word()), Some(kind));
        }
    }

    /// A game stand-in that runs until the test ends.
    fn running_game() -> Game {
        let program = if cfg!(windows) { "powershell" } else { "sleep" };
        let args: &[&str] = if cfg!(windows) { &["-NoProfile", "-Command", "Start-Sleep 30"] } else { &["30"] };
        crate::jobs::Game::of_child(std::process::Command::new(program).args(args).spawn().unwrap())
    }

    #[test]
    fn content_changes_are_installed_and_asked_by_kind_in_turn() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("my-mod");
        let mods = dir.path().join("mods");
        std::fs::create_dir_all(f.join("layers/base/textures")).unwrap();
        std::fs::create_dir_all(f.join("layers/base/merge/MessageData")).unwrap();
        std::fs::write(f.join("luma.json"), "{}").unwrap();
        std::fs::write(f.join("layers/base/textures/a.png"), "a").unwrap();
        let mut watch = Watch::new(&f, "my-mod", &mods, running_game());
        let installs = std::cell::Cell::new(0);
        let mut build = |_: &Path| -> Result<(Vec<BuildLine>, bool)> { panic!("no source: nothing is built") };
        let mut install = |_: &Path| -> Result<Option<String>> {
            installs.set(installs.get() + 1);
            Ok(None)
        };
        assert!(watch.poll(&mut build, &mut install).unwrap().is_empty());
        std::fs::write(f.join("layers/base/textures/a.png"), "changed").unwrap();
        std::fs::write(f.join("layers/base/textures/b.png"), "new").unwrap();
        std::fs::write(f.join("layers/base/merge/MessageData/messages.json"), "{}").unwrap();
        std::fs::write(f.join("README.md"), "x").unwrap();
        let events = watch.poll(&mut build, &mut install).unwrap();
        assert_eq!(installs.get(), 1, "one install for every change seen at once");
        assert!(matches!(&events[..], [Event::Asked { n: 1, kind: Kind::Textures, paths: 2 }]), "the readme asks nothing");
        let request: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(mods.join(".reload/my-mod.request")).unwrap()).unwrap();
        assert_eq!(request, serde_json::json!({"n": 1, "kind": "textures", "paths": ["layers/base/textures/a.png", "layers/base/textures/b.png"]}));
        // The next kind waits for the answer.
        assert!(watch.poll(&mut build, &mut install).unwrap().is_empty());
        std::fs::remove_file(mods.join(".reload/my-mod.request")).unwrap();
        std::fs::write(mods.join(".reload/my-mod.result"), r#"{"n": 1, "kind": "textures", "ok": true, "ms": 40, "count": 2}"#).unwrap();
        let events = watch.poll(&mut build, &mut install).unwrap();
        assert!(matches!(&events[0], Event::Reloaded(a) if a.ok && a.kind == Kind::Textures && a.count == 2));
        assert!(matches!(events[1], Event::Asked { n: 2, kind: Kind::Messages, paths: 1 }));
        assert_eq!(installs.get(), 1);
    }

    #[test]
    fn the_dev_mode_line_names_what_the_game_reloads() {
        crate::text::set_language("UsEnglish");
        let code: BTreeSet<Kind> = [Kind::Code].into();
        assert_eq!(playing("my-mod", &code), crate::say!("LumaLink.Run.DevMode", id = "my-mod"));
        let more: BTreeSet<Kind> = [Kind::Messages, Kind::Code, Kind::Manifest].into();
        let line = playing("my-mod", &more);
        assert!(line.contains("its code, luma.json, messages;"), "{line}");
    }

    #[test]
    fn a_game_is_asked_only_for_the_kinds_it_reloads() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("my-mod");
        let mods = dir.path().join("mods");
        std::fs::create_dir_all(f.join("layers/base/textures")).unwrap();
        std::fs::create_dir_all(f.join("source")).unwrap();
        std::fs::write(f.join("source/main.lum"), "a").unwrap();
        std::fs::create_dir_all(f.join("layers/base/MessageData")).unwrap();
        let mut watch = Watch::new(&f, "my-mod", &mods, running_game()).serving(&[Kind::Messages].into());
        let installs = std::cell::Cell::new(0);
        let mut build = |_: &Path| -> Result<(Vec<BuildLine>, bool)> { Ok((vec![], true)) };
        let mut install = |_: &Path| -> Result<Option<String>> {
            installs.set(installs.get() + 1);
            Ok(None)
        };
        std::fs::write(f.join("layers/base/textures/a.png"), "a").unwrap();
        std::fs::write(f.join("luma.json"), "{}").unwrap();
        std::fs::write(f.join("README.md"), "a").unwrap();
        let events = watch.poll(&mut build, &mut install).unwrap();
        assert!(matches!(&events[..], [Event::Later(Kind::Manifest), Event::Later(Kind::Textures)]), "{}", events.len());
        assert_eq!(installs.get(), 0);
        std::fs::write(f.join("layers/base/MessageData/a.bmg"), "a").unwrap();
        let events = watch.poll(&mut build, &mut install).unwrap();
        assert!(matches!(&events[..], [Event::Asked { n: 1, kind: Kind::Messages, paths: 1 }]));
        assert_eq!(installs.get(), 1);
        std::fs::write(mods.join(".reload/my-mod.result"), r#"{"n": 1, "kind": "messages", "ok": true}"#).unwrap();
        let events = watch.poll(&mut build, &mut install).unwrap();
        assert!(matches!(&events[..], [Event::Reloaded(a)] if a.ok));
        std::fs::write(f.join("source/main.lum"), "b").unwrap();
        let events = watch.poll(&mut build, &mut install).unwrap();
        assert!(matches!(events.last(), Some(Event::Asked { n: 2, kind: Kind::Code, paths: 0 })));
        let request = std::fs::read_to_string(mods.join(".reload/my-mod.request")).unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&request).unwrap()["kind"], "code");
    }

    #[test]
    fn a_refused_install_asks_nothing_and_waits_for_the_next_change() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("my-mod");
        let mods = dir.path().join("mods");
        std::fs::create_dir_all(f.join("layers/base/textures")).unwrap();
        std::fs::write(f.join("luma.json"), "{}").unwrap();
        let mut watch = Watch::new(&f, "my-mod", &mods, running_game());
        let installs = std::cell::Cell::new(0);
        let mut build = |_: &Path| -> Result<(Vec<BuildLine>, bool)> { Ok((vec![], true)) };
        let mut install = |_: &Path| -> Result<Option<String>> {
            installs.set(installs.get() + 1);
            Ok(if installs.get() == 1 { Some("L101".into()) } else { None })
        };
        std::fs::write(f.join("luma.json"), "{\"x\": 1}").unwrap();
        let events = watch.poll(&mut build, &mut install).unwrap();
        assert!(matches!(&events[..], [Event::NotInstalled(why)] if why == "L101"));
        assert!(watch.poll(&mut build, &mut install).unwrap().is_empty(), "not tried again without a change");
        assert!(!mods.join(".reload/my-mod.request").exists());
        std::fs::write(f.join("layers/base/textures/a.png"), "a").unwrap();
        let events = watch.poll(&mut build, &mut install).unwrap();
        assert!(matches!(events[0], Event::Asked { n: 1, kind: Kind::Manifest, paths: 1 }), "the change before is still asked");
        assert_eq!(installs.get(), 2);
    }

    #[test]
    fn a_session_is_of_the_games_form() {
        let dir = tempfile::tempdir().unwrap();
        let plan = Plan { dev_mods: vec!["my-mod".into()], watch: vec![dir.path().join("my-mod")], saves: Saves::Preset120, mandatory: vec![dir.path().join("kit.luma")] };
        let session = Session::write(dir.path(), &plan).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&session.file).unwrap()).unwrap();
        let keys: BTreeSet<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
        assert_eq!(keys, BTreeSet::from(["format", "nonce", "parent_pid", "dev_mods", "watch", "save", "mandatory", "created"]));
        assert_eq!(v["format"], 1);
        assert_eq!(v["parent_pid"], std::process::id());
        assert_eq!(v["save"], "preset:120stars");
        let nonce = v["nonce"].as_str().unwrap();
        assert!(nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{nonce}");
        assert_eq!(nonce, session.nonce);
        assert!(Path::new(v["watch"][0].as_str().unwrap()).is_absolute());
        assert!(v["mandatory"][0].as_str().unwrap().ends_with("kit.luma"));
        let created = v["created"].as_str().unwrap();
        assert_eq!(created.len(), 20);
        assert_eq!(session.args()[..3], [OsString::from("--dev-mode"), "1".into(), "--dev-session".into()]);
        // Taken only with its own nonce.
        assert_eq!(session.took(), Took::Not);
        std::fs::write(session.ack(), "0123456789abcdef0123456789abcdef\n").unwrap();
        assert_eq!(session.took(), Took::Other);
        std::fs::write(session.ack(), format!("{}\n", session.nonce)).unwrap();
        assert_eq!(session.took(), Took::Taken);
        let (file, ack) = (session.file.clone(), session.ack());
        session.end();
        assert!(!file.exists() && !ack.exists());
        // Two sessions never share a nonce.
        let a = Session::write(dir.path(), &Plan::default()).unwrap();
        let b = Session::write(dir.path(), &Plan::default()).unwrap();
        assert_ne!(a.nonce, b.nonce);
    }

    /// The handshake with the game's own session reader: LUMALINK_SESSION_TAKER names a program built from Nebula's
    /// runtime (galaxy::dev_session::take on its one argument, as the game's start does). Started directly, as LumaLink
    /// starts the game, it must take a session LumaLink wrote, and refuse it when the session is not this start's.
    #[test]
    #[ignore = "needs LUMALINK_SESSION_TAKER, a program built from Nebula's runtime"]
    fn the_games_own_reader_takes_the_session() {
        let taker = PathBuf::from(std::env::var_os("LUMALINK_SESSION_TAKER").expect("LUMALINK_SESSION_TAKER"));
        let dir = tempfile::tempdir().unwrap();
        let kit = dir.path().join("lumakit-dev-toolkit.luma");
        let plan = Plan { dev_mods: vec!["my-mod".into()], watch: vec![dir.path().join("my-mod")], saves: Saves::Preset120, mandatory: vec![kit] };
        let take = |session: &Session| {
            let child = std::process::Command::new(&taker).arg(&session.file).stdout(std::process::Stdio::piped()).spawn().unwrap();
            let mut game = Game::of_child(child);
            session.wait(&mut game, Duration::from_secs(20))
        };
        let session = Session::write(dir.path(), &plan).unwrap();
        assert_eq!(take(&session), Took::Taken);
        assert!(!session.file.exists(), "the game removes a session it takes");
        session.end();
        // Another process's session (the game's parent is not the one named) is refused.
        let session = Session::write(dir.path(), &plan).unwrap();
        let text = std::fs::read_to_string(&session.file).unwrap();
        let pid = format!("\"parent_pid\": {}", std::process::id());
        assert!(text.contains(&pid), "{text}");
        std::fs::write(&session.file, text.replace(&pid, "\"parent_pid\": 4")).unwrap();
        assert_eq!(take(&session), Took::Not);
        session.end();
    }

    #[test]
    fn a_session_the_game_would_refuse_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let refused = [
            Plan { dev_mods: vec!["Not An Id".into()], ..Plan::default() },
            Plan { mandatory: vec![dir.path().join("kit.zip")], ..Plan::default() },
            Plan { mandatory: vec![dir.path().join("kit.LUMA")], ..Plan::default() },
            Plan { dev_mods: (0..65).map(|i| format!("mod-{i}")).collect(), ..Plan::default() },
        ];
        for plan in refused {
            assert!(Session::write(dir.path(), &plan).is_err(), "{plan:?}");
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn times_are_written_as_the_game_reads_them() {
        assert_eq!(utc_text(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_text(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc_text(1_796_763_600), "2026-12-08T21:00:00Z");
        assert_eq!(utc_text(4_107_542_399), "2100-02-28T23:59:59Z");
    }

    #[test]
    fn the_toolkit_is_the_first_luma_of_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(toolkit(dir.path()), None);
        std::fs::create_dir_all(dir.path().join(TOOLKIT)).unwrap();
        std::fs::write(dir.path().join(TOOLKIT).join("readme.txt"), "x").unwrap();
        std::fs::write(dir.path().join(TOOLKIT).join("lumakit-dev-toolkit.luma"), "x").unwrap();
        // A file that is no .luma has no id: the target's toolkit, loaded.
        assert_eq!(toolkit_for(Some(dir.path()), "lumakit-dev-toolkit"), Toolkit::Bundled(dir.path().join(TOOLKIT).join("lumakit-dev-toolkit.luma")));
        assert_eq!(toolkit(dir.path()), Some(dir.path().join(TOOLKIT).join("lumakit-dev-toolkit.luma")));
    }
}
