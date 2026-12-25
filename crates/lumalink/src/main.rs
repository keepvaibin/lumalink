// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! The command line: `new`, `check`, `pack`, `list`, `extract`, `explain`, `verify`, `run`, `convert`,
//! `add`, `lsp`, `format`, `build`, `test`, `target` and `import`. Every command that reads the game reads the chosen
//! target's (`lumalink_core::targets`): the installed Nebula's game files and self-description when it is one the
//! target is for, else the target's own SDK and imported game files, unless `--game` (and `--names`) name another, or
//! `--no-installed` leaves it out. `run` and `test` need the installed Nebula to be ready for the target; when it is
//! not, they say why and exit 1.
//!
//! Exit status: 0 done (Notes may have been shown); 1 the mod has a problem or the command refused, each named;
//! 2 the command could not run (a file that cannot be read, a wrong argument).

use anyhow::{bail, Context, Result};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use luma_validate::{Finding, Level, Report};
use lumalink_core::inspect::{self, ColumnNames};
use lumalink_core::jobs::{self, Difference, Install, LumaList, NewMod, PackOutcome};
use lumalink_core::{say, text, update};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod cli_text;

/// The help of every command and argument is its `LumaLink.Help.*` row, in the chosen language (`cli_text`); the doc
/// comments here are for the code.
#[derive(Parser)]
#[command(name = "lumalink", version = concat!(env!("CARGO_PKG_VERSION"), "\nCopyright (C) 2026 keepvaibin, GPL-3.0-only"), disable_help_subcommand = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// The language LumaLink and the validator speak: one of the game's 14, by its name in the game.
    #[arg(long, global = true, value_name = "LANGUAGE", default_value = "UsEnglish")]
    language: String,
    /// The game target: its id (`nebula-2.0`), its short id (`2.0`) or its name. Default: LUMALINK_TARGET, then the one
    /// chosen with `lumalink target use`, then the newest.
    #[arg(long, global = true, value_name = "TARGET")]
    target: Option<String>,
}

/// What the validator is given beyond the mod itself. Each input left out keeps its rules from running, and each such
/// rule is named in the report (docs/modding/format/validator.md, section 2).
#[derive(clap::Args, Clone)]
struct Inputs {
    /// The game's function rows (a kernel build's `luma` folder), for the rules on a mod's code. Replaced by the
    /// game's self-description file when it exists.
    #[arg(long, value_name = "FOLDER")]
    names: Option<PathBuf>,
    /// A platform to check the code for (repeat for several). Default: all nine.
    #[arg(long = "platform", value_name = "PLATFORM")]
    platforms: Vec<String>,
    /// Your imported game (Nebula's game.pak), for the rules on layer files and patches: paths, tables, keys, columns.
    #[arg(long, value_name = "FILE")]
    game: Option<PathBuf>,
    /// Check without the installed game: what --game and --names do not name is left out, and its rules are named.
    #[arg(long)]
    no_installed: bool,
    /// Your mod folder: the mods (folders and .luma files) a mod's needs are found in. Without it, they are looked for beside the mod, in the installed game's mods and in the mods that come with the game.
    #[arg(long, value_name = "FOLDER")]
    mods: Option<PathBuf>,
}

impl Inputs {
    /// These inputs as the jobs take them, the installed game's game.pak and self-description folder in place of the
    /// ones not named, each one used said once on stderr (stdout may be a report as JSON).
    fn resolved(&self) -> jobs::Inputs {
        let given = jobs::Inputs { names: self.names.clone(), platforms: self.platforms.clone(), game: self.game.clone(), no_installed: self.no_installed, nebula: None, mods: self.mods.clone() };
        if self.no_installed || (self.game.is_some() && self.names.is_some()) {
            return given;
        }
        let resolved = given.resolved(session());
        if self.game.is_none() {
            said_game(resolved.game.as_deref());
        }
        resolved
    }
}

/// The test extension: a build folder's own, else the test kit's (the runner's HOST["extension"]).
const TEST_EXTENSION: &str = if cfg!(windows) { "nebula_test_extension.dll" } else { "libnebula_test_extension.so" };

/// The chosen target and the installed game against it, found once (`--target` given to [`choose_session`] first).
static SESSION: std::sync::OnceLock<lumalink_core::targets::Session> = std::sync::OnceLock::new();

/// Finds the session for the target asked for; a name that is no target is refused.
fn choose_session(asked: Option<&str>) -> Result<()> {
    let found = lumalink_core::targets::Session::find(asked)?;
    let _ = SESSION.set(found);
    Ok(())
}

/// The session: the chosen target and the installed game against it.
fn session() -> &'static lumalink_core::targets::Session {
    SESSION.get_or_init(|| lumalink_core::targets::Session::find(None).unwrap_or_else(|_| lumalink_core::targets::Session::of(lumalink_core::targets::Target::own(), None)))
}

/// The game files used, said once on stderr: the installed Nebula's, or the target's imported ones, or, when there are
/// none and a Nebula of another version is installed, why its files are not used.
fn said_game(game: Option<&Path>) {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        let s = session();
        match (game, s.installed()) {
            (Some(pak), Some(_)) => eprintln!("{}", say!("LumaLink.Installed", path = pak.display())),
            (Some(pak), None) => eprintln!("{}", say!("LumaLink.Target.GameUsed", path = pak.display(), name = s.target.name())),
            (None, _) => {
                if let (Some(why), lumalink_core::installed::GameLink::VersionMismatch { .. }) = (s.link.refusal(), &s.link) {
                    eprintln!("{why}");
                }
            }
        }
    });
}

/// The installed game, when it is ready for the target, said once on stderr the first time it is used.
fn installed() -> Option<lumalink_core::installed::Installed> {
    let found = session().installed().cloned();
    if let Some(f) = &found {
        said_game(Some(&f.pak));
    }
    found
}

/// Why `run` and `test` can't use the installed game, as the command line says it: with no Nebula installed, it
/// names --bin too, the way to a Nebula folder of the person's own (MODQA-043).
fn link_refusal() -> Option<String> {
    match &session().link {
        lumalink_core::installed::GameLink::NotInstalled { required_nebula, .. } => Some(say!("LumaLink.Link.NoneBin", needed = required_nebula)),
        link => link.refusal(),
    }
}

/// The installed game for `run` and `test`; when it is not ready for the target, why, said on stderr (exit 1).
fn installed_or_say() -> Option<lumalink_core::installed::Installed> {
    let found = installed();
    if found.is_none() {
        if let Some(why) = link_refusal() {
            eprintln!("{why}");
        }
    }
    found
}

/// The game's self-description folder: `names` when given, else the session's (the installed game's when ready, else
/// the target's SDK), else the refusal that names the option to give.
fn names_or_installed(names: Option<PathBuf>) -> Result<PathBuf> {
    match names {
        Some(n) => Ok(n),
        None => session().names().with_context(|| session().no_names()),
    }
}

/// The SDK folder (the game's luma.h): `sdk` when given, else LUMA_INCLUDE, else the `sdk` folder of the game's
/// self-description `names`, where Nebula installs the headers of the version that runs.
fn sdk_folder(sdk: Option<PathBuf>, names: Option<&Path>) -> Option<PathBuf> {
    jobs::sdk_folder(sdk, names)
}

/// The session's game files (the installed Nebula's when ready, else the target's imported ones), or the refusal that
/// names what to do.
fn installed_pak() -> Result<PathBuf> {
    let game = session().game();
    said_game(game.as_deref());
    game.with_context(|| session().no_game())
}

#[derive(Subcommand)]
enum Command {
    /// Start a mod: a folder with its luma.json and an empty base layer.
    New {
        /// The folder to make; it must not exist.
        folder: PathBuf,
        /// The mod's id: 3 to 64 of a-z, 0-9, '-' and '.', starting with a letter, with no '..' and not ending in '.'.
        #[arg(long)]
        id: String,
        /// The mod's name, as players see it.
        #[arg(long)]
        name: String,
        /// One line on what the mod does.
        #[arg(long, value_name = "TEXT")]
        summary: String,
        /// Who made it (repeat for several).
        #[arg(long = "author", value_name = "AUTHOR", required = true)]
        authors: Vec<String>,
        /// The starter: blank (the default), texture-pack, music-pack, gameplay-script, custom-actor, custom-galaxy,
        /// hud-overlay, library or modpack.
        #[arg(long, value_name = "TEMPLATE", default_value = "blank", value_parser = lumalink_core::templates::NAMES)]
        template: String,
    },
    /// Check a mod folder or a .luma with the game's own validator and list every problem.
    Check {
        /// A mod folder or a .luma file.
        path: PathBuf,
        #[command(flatten)]
        inputs: Inputs,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Write a mod folder as a .luma, after the validator passes it with every rule checked.
    Pack {
        /// The mod folder.
        folder: PathBuf,
        /// The .luma to write. Default: `<id>-<version>.luma` beside the folder.
        #[arg(long, short, value_name = "FILE")]
        output: Option<PathBuf>,
        #[command(flatten)]
        inputs: Inputs,
    },
    /// List what is in a .luma, or a kind of thing in your imported game.
    List {
        /// A .luma file, or what to list from your imported game: tables, models, messages, sounds or files.
        #[arg(value_name = "ITEM")]
        what: String,
        /// Only those whose path or column holds this (tables, models); the folder (files); the language (messages).
        filter: Option<String>,
        /// Your imported game (Nebula's game.pak).
        #[arg(long, value_name = "FILE")]
        game: Option<PathBuf>,
        /// The game's self-description, for the names of table columns.
        #[arg(long = "self", value_name = "FILE")]
        self_description: Option<PathBuf>,
    },
    /// Write files out of a .luma, or out of your imported game.
    Extract {
        /// A .luma file, or a path in your imported game.
        #[arg(value_name = "PATH")]
        from: String,
        /// Entries or folders of the .luma to write (all when none).
        #[arg(value_name = "ENTRY")]
        names: Vec<String>,
        /// The folder to write into.
        #[arg(long, short, value_name = "FOLDER")]
        output: PathBuf,
        /// Your imported game (Nebula's game.pak).
        #[arg(long, value_name = "FILE")]
        game: Option<PathBuf>,
        /// The game's self-description, for the names of table columns.
        #[arg(long = "self", value_name = "FILE")]
        self_description: Option<PathBuf>,
    },
    /// Write a modpack folder (pack.json, its mods' .luma files under mods/, media/) as a .lumas, after the game's
    /// pack check passes it as written.
    PackModpack {
        /// The modpack folder.
        folder: PathBuf,
        /// The .lumas to write. Default: `<id>-<version>.lumas` beside the folder.
        #[arg(long, short, value_name = "FILE")]
        output: Option<PathBuf>,
        #[command(flatten)]
        inputs: Inputs,
    },
    /// The player's mod profiles in Nebula: `list` them (the default), or `export` one as a .lumas.
    Profile {
        /// list or export.
        #[arg(value_name = "ACTION", value_parser = ["list", "export"])]
        action: Option<String>,
        /// export: the profile, by its name. Default: the active one.
        #[arg(value_name = "NAME")]
        profile: Option<String>,
        /// export: the .lumas to write. Default: `<id>-<version>.lumas` here.
        #[arg(long, short, value_name = "FILE")]
        output: Option<PathBuf>,
        /// export: the modpack's id.
        #[arg(long)]
        id: Option<String>,
        /// export: the modpack's name. Default: the profile's.
        #[arg(long)]
        name: Option<String>,
        /// export: one line on what the modpack holds.
        #[arg(long, value_name = "TEXT")]
        summary: Option<String>,
        /// export: who made it (repeat for several).
        #[arg(long = "author", value_name = "AUTHOR")]
        authors: Vec<String>,
        /// export: the modpack's version.
        #[arg(long = "pack-version", value_name = "VERSION", default_value = "1.0.0")]
        pack_version: String,
        #[command(flatten)]
        inputs: Inputs,
    },
    /// Say what a validator code (L203, or 203) means, in a language.
    Explain { code: String },
    /// Check that a .luma is exactly what its folder packs to.
    Verify {
        /// The .luma file.
        #[arg(value_name = "FILE")]
        luma: PathBuf,
        /// The mod folder it was packed from.
        #[arg(long, value_name = "FOLDER")]
        source: PathBuf,
    },
    /// Build a mod's code (LumaScript and C) for every platform.
    Build {
        /// The mod folder.
        folder: PathBuf,
        /// The game's self-description folder (function rows and types), for the rules on a mod's code. Default: the
        /// installed game's.
        #[arg(long, value_name = "FOLDER")]
        names: Option<PathBuf>,
        /// The folder with the game's luma.h. Default: LUMA_INCLUDE, then the self-description folder's sdk.
        #[arg(long, value_name = "FOLDER")]
        sdk: Option<PathBuf>,
        /// The clang to build with. Default: LUMALINK_CLANG, then the clang that comes with LumaLink, then LLVM's own
        /// folder, then the path.
        #[arg(long, value_name = "FILE")]
        clang: Option<PathBuf>,
        /// Keep the generated C in this folder. Default: a temporary folder, removed after.
        #[arg(long, value_name = "FOLDER")]
        work: Option<PathBuf>,
        /// A platform to build for (repeat for several). Default: every platform the game runs on, and every one the mod lists already.
        #[arg(long = "platform", value_name = "PLATFORM")]
        platforms: Vec<String>,
        /// The modder's mod folder: the mods a mod needs are taken from it and from the mods the game comes with.
        #[arg(long, value_name = "FOLDER")]
        mods: Option<PathBuf>,
        /// Leave out the installed game: --names names the self-description, and no needed mod comes from its mods.
        #[arg(long)]
        no_installed: bool,
    },
    /// Start the installed game with a mod: a folder is packed first (as `pack` packs it), then imported into the
    /// game's mods, then the game starts. A mod folder with code plays in dev mode (lumalink_core::dev): each change of
    /// its source is built and reloaded in the running game until the game is closed.
    Run {
        /// A mod folder or a .luma file.
        path: PathBuf,
        /// Dev Mode's saves: isolated (the default), main or preset:120stars.
        #[arg(long, value_name = "MODE", value_parser = ["isolated", "main", "preset:120stars"])]
        dev_save: Option<String>,
        /// Dev Mode without the dev toolkit.
        #[arg(long)]
        no_toolkit: bool,
        /// A Nebula folder to play in place of the installed one: a portable copy (its data stays in its own data
        /// folder) or an install. Default: LUMALINK_NEBULA, then the installed Nebula.
        #[arg(long, value_name = "FOLDER")]
        bin: Option<PathBuf>,
        #[command(flatten)]
        inputs: Inputs,
        /// Arguments for the game after --, as its command line takes them (--seconds, --settings, --data...).
        #[arg(last = true, value_name = "ARGUMENTS")]
        args: Vec<OsString>,
    },
    /// Import a mod into the installed game's mods without starting the game, as the game's Mods page imports one: a
    /// folder is packed first, a .luma checked, a modpack passed through the game's pack check; the needs the game's
    /// mods lack that Nebula ships (LumaKit) imported first.
    Install {
        /// A mod folder, a .luma file, a modpack folder or a .lumas file.
        path: PathBuf,
        /// A Nebula folder to import into in place of the installed one. Default: LUMALINK_NEBULA, then the installed
        /// Nebula.
        #[arg(long, value_name = "FOLDER")]
        bin: Option<PathBuf>,
        #[command(flatten)]
        inputs: Inputs,
        /// The game's arguments that choose its mods folder, after -- (--data...).
        #[arg(last = true, value_name = "ARGUMENTS")]
        args: Vec<OsString>,
    },
    /// Run a mod's tests through the proof harness: built first, each tests/**/test.json run, each check said.
    Test {
        folder: PathBuf,
        /// A game build's folder with the harness's parts (the host extension and the game half). Default: LUMA_TEST_BIN,
        /// then the installed game's version folder.
        #[arg(long, value_name = "FOLDER")]
        bin: Option<PathBuf>,
        /// The harness's runner (luma_test.py). Default: LUMA_TEST_RUNNER, then the test kit's tools/lumacore/luma_test.py.
        /// With a --bin build folder that has its own test parts: the one in its luma/test, then tools/lumacore/luma_test.py
        /// above it.
        #[arg(long, value_name = "FILE")]
        runner: Option<PathBuf>,
        /// The Python that runs it. Default: LUMALINK_PYTHON, then python.
        #[arg(long, value_name = "FILE")]
        python: Option<PathBuf>,
        /// Where the runs are left. Default: <folder>-tests beside the mod.
        #[arg(long, value_name = "FOLDER")]
        work: Option<PathBuf>,
        /// The run lock. Default: LUMA_TEST_LOCK, then run.lock in the work folder.
        #[arg(long, value_name = "FILE")]
        lock: Option<PathBuf>,
        /// d3d12, d3d11, vulkan or metal. Default: on Windows each test's own list; vulkan on Linux, metal on macOS.
        #[arg(long, value_name = "RENDERER")]
        renderer: Option<String>,
        /// Your imported game (Nebula's game.pak), the one each run plays. Default: the game.pak of the install the bin
        /// folder belongs to, then the installed game's.
        #[arg(long, value_name = "FILE")]
        game: Option<PathBuf>,
    },
    /// Put LumaScript files in the one style: four spaces for each open bracket, one blank line at most.
    Format {
        /// `.lum` files, or folders (every `.lum` under each).
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
        /// Write nothing: name each file not in the style, and exit 1 if there is one.
        #[arg(long)]
        check: bool,
    },
    /// Add a character, model or other part to a mod by command.
    Add(Box<AddArgs>),
    /// Convert a published mod (Riivolution pack, disc-layout folder, loose files, texture pack, Gecko list...) to a
    /// mod folder in the one form, each file cooked as the game cooks it first.
    Convert {
        /// The mod: a folder, an archive (.zip, .7z, .rar) or a file.
        #[arg(value_name = "PATH")]
        from: PathBuf,
        /// The mod folder to write; it must not exist.
        #[arg(value_name = "FOLDER")]
        folder: PathBuf,
        /// Your imported game (Nebula's game.pak): files are placed and textures named against it.
        #[arg(long, value_name = "FILE")]
        game: Option<PathBuf>,
        /// The mod's name, in place of the pack's or the file's.
        #[arg(long)]
        name: Option<String>,
        /// Who made it (repeat for several), in place of the pack's authors.
        #[arg(long = "author", value_name = "AUTHOR")]
        authors: Vec<String>,
        /// Write the mod without the files the game cannot use, naming each.
        #[arg(long)]
        accept_losses: bool,
        /// Your own disc (an image or an extracted folder): patches that write part of a file are applied to its
        /// bytes, and a changed program is compared with its program.
        #[arg(long, value_name = "DISC")]
        base: Option<PathBuf>,
    },
    /// The editor server: the Language Server Protocol over stdin and stdout for a mod's LumaScript.
    Lsp {
        #[arg(long, value_name = "FOLDER")]
        names: Option<PathBuf>,
        /// The folder with the game's luma.h, for the services' functions. Default: LUMA_INCLUDE, then the
        /// self-description folder's `sdk`.
        #[arg(long, value_name = "FOLDER")]
        sdk: Option<PathBuf>,
        #[arg(long)]
        no_installed: bool,
    },
    /// Every service function of an SDK and whether scripts can call it: one line each, `function`, its name, then
    /// `script`, `native` (C mods only, by design) or `c` (C mods only); fields scripts cannot read as `field` lines.
    Services {
        /// The folder with the game's luma.h. Default: LUMA_INCLUDE, then the installed game's sdk.
        #[arg(long, value_name = "FOLDER")]
        sdk: Option<PathBuf>,
        /// Only what scripts cannot reach.
        #[arg(long)]
        unreachable: bool,
        /// Each function's form as a script calls it instead: `form`, the service, the function, then the form, or
        /// `-` for one a script does not call by name; a `wait` line after it for a request a task may wait.
        #[arg(long, conflicts_with = "unreachable")]
        forms: bool,
    },
    /// The game targets: `list` them (the default), `use` one, `add` a target's SDK (a folder or a .zip), or `sync`
    /// the installed Nebula's own target.
    Target {
        /// list, use, add or sync.
        #[arg(value_name = "ACTION", value_parser = ["list", "use", "add", "sync"])]
        action: Option<String>,
        /// use: the target; add: the SDK's folder or .zip.
        #[arg(value_name = "VALUE")]
        value: Option<String>,
    },
    /// Prepare the game files for the chosen target from your own disc image (.iso, .rvz, .wbfs and the others Nebula
    /// reads, or an extracted folder), as Nebula's Setup does; or remove them.
    Import {
        /// The disc image or folder.
        #[arg(value_name = "DISC", required_unless_present = "remove")]
        disc: Option<PathBuf>,
        /// Remove the target's imported game files.
        #[arg(long, conflicts_with = "disc")]
        remove: bool,
    },
    /// Look for a newer LumaLink and install it (Windows); elsewhere, name its page.
    Update {
        /// Only say whether a newer version is out.
        #[arg(long)]
        check: bool,
        /// Whether LumaLink looks for updates by itself (the window when it opens, a command once a day): on or off.
        #[arg(long, value_name = "SETTING", value_parser = ["on", "off"])]
        check_at_start: Option<String>,
    },
    /// Print the help of LumaLink or of one command.
    Help { command: Option<String> },
}

// `add`'s arguments (Command::Add), boxed there: the other commands are a few words each.
#[derive(clap::Args)]
struct AddArgs {
    /// What to add: character, need, conflict, after, before, takes-over, author, text, permission, option,
    /// layer, file, asset, texture, icon, picture, save, script, patch.
    #[arg(value_name = "ITEM")]
    what: String,
    /// What ITEM takes: a model (.glb), a mod's id, a name, a language, a file.
    #[arg(value_name = "VALUE")]
    value: String,
    folder: PathBuf,
    /// character: the game character or model it stands in for: mario, luigi, or a model's name.
    #[arg(long, value_name = "NAME")]
    replaces: Option<String>,
    /// character: written as the mod's own model layers/base/assets/PATH.glb, drawn on that character's skeleton by
    /// the mod's code; the game's model and its parts stay.
    #[arg(long = "as", value_name = "PATH")]
    as_asset: Option<String>,
    /// character: GAME=SOURCE, the game's joint GAME follows the model's joint SOURCE whatever the automatic
    /// match finds; GAME= follows none (repeat for several).
    #[arg(long = "joint", value_name = "GAME=SOURCE")]
    joints: Vec<String>,
    /// need: the versions of the mod that do (a semver range). Default: any.
    #[arg(long, value_name = "RANGE")]
    version: Option<String>,
    /// conflict, permission, save: why, one line shown to the player.
    #[arg(long, value_name = "TEXT")]
    why: Option<String>,
    /// permission net.internet: a host it reaches (repeat for several).
    #[arg(long = "host", value_name = "HOST")]
    hosts: Vec<String>,
    /// permission fs.exchange: a root it reads or writes (repeat for several).
    #[arg(long = "root", value_name = "ROOT")]
    roots: Vec<String>,
    /// option: choice, number, toggle, text or key.
    #[arg(long, value_name = "KIND")]
    kind: Option<String>,
    /// option: its value until the player sets one. For a key, a JSON object as in luma.json gives each device its own, for example keyboard key:q and pad dpad_up.
    #[arg(long, value_name = "VALUE")]
    default: Option<String>,
    /// option: its name on the Mods screen; text: the mod's name in that language.
    #[arg(long, value_name = "TEXT")]
    name: Option<String>,
    /// text: the mod's summary in that language.
    #[arg(long, value_name = "TEXT")]
    summary: Option<String>,
    /// option number: the least value.
    #[arg(long, value_name = "NUMBER", allow_negative_numbers = true)]
    min: Option<f64>,
    /// option number: the most value.
    #[arg(long, value_name = "NUMBER", allow_negative_numbers = true)]
    max: Option<f64>,
    /// option number: the step between values.
    #[arg(long, value_name = "NUMBER")]
    step: Option<f64>,
    /// option choice: a value, or value=name shown (repeat for each, in order).
    #[arg(long = "value", value_name = "VALUE")]
    values: Vec<String>,
    /// option text: the most characters.
    #[arg(long, value_name = "COUNT")]
    max_length: Option<u64>,
    /// layer: it applies when the option has the value (repeat; a key twice: any of its values).
    #[arg(long = "when-option", value_name = "SETTING")]
    when_options: Vec<String>,
    /// layer: it applies in these regions (repeat for several).
    #[arg(long = "when-region", value_name = "REGION")]
    when_regions: Vec<String>,
    /// layer: it applies in these languages' folders (repeat for several).
    #[arg(long = "when-language", value_name = "LANGUAGE")]
    when_languages: Vec<String>,
    /// layer: it applies on these platforms (repeat for several).
    #[arg(long = "when-platform", value_name = "PLATFORM")]
    when_platforms: Vec<String>,
    /// layer: the mod's code chooses it before content loads.
    #[arg(long)]
    when_code: bool,
    /// file: the game path it is placed at; asset: its path in the mod (default its name); texture: the game
    /// texture's name (default the file's name).
    #[arg(long, value_name = "PATH")]
    at: Option<String>,
    /// file, asset, texture: the layer it goes into.
    #[arg(long, value_name = "LAYER", default_value = "base")]
    layer: String,
    /// save: the region the save file is for.
    #[arg(long, value_name = "REGION")]
    region: Option<String>,
    #[command(flatten)]
    inputs: Inputs,
}

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Err(why) = cli_text::choose_language(&args) {
        eprintln!("lumalink: {why}");
        return ExitCode::from(2);
    }
    // The plain tests' process `lumalink test` starts (test_blocks): no command line of its own, no words but facts.
    if args.get(1).is_some_and(|a| a == lumalink_core::test_blocks::CHILD_ARG) {
        return ExitCode::from(lumalink_core::test_blocks::child_main(&args[2..]).clamp(0, 255) as u8);
    }
    let cli = match parse(&args) {
        Ok(cli) => cli,
        Err(code) => return code,
    };
    // An installed LumaLink looks for a newer one once a day, behind the command, and tells of it after a later
    // command; never for the editor server (its output is the protocol), the update command, the help, or output that
    // is not a terminal (scripts, CI).
    use std::io::IsTerminal;
    let notices = !matches!(cli.command, Command::Lsp { .. } | Command::Update { .. } | Command::Help { .. })
        && std::io::stderr().is_terminal()
        && update::checks_by_itself();
    if notices {
        std::thread::spawn(|| update::refresh(update::NOTICE_INTERVAL));
    }
    let code = match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("lumalink: {e:#}");
            ExitCode::from(2)
        }
    };
    if notices {
        if let Some(release) = update::notice() {
            eprintln!("\n{}", say!("LumaLink.Update.Notice", version = release.version, current = update::VERSION));
        }
    }
    code
}

/// The command line read with the help and clap's refusals in the chosen language; Err: help, a version or a refusal
/// was printed, with the exit status (0 for help and a version, 2 for a wrong command line).
fn parse(args: &[std::ffi::OsString]) -> std::result::Result<Cli, ExitCode> {
    let print = |text: String, to_stderr: bool, code: u8| {
        if to_stderr {
            eprint!("{text}");
        } else {
            print!("{text}");
        }
        ExitCode::from(code)
    };
    let cmd = cli_text::localized(Cli::command());
    match cli_text::read(&cmd, args) {
        cli_text::Read::Matches(matches) => Cli::from_arg_matches(&matches).map_err(|e| {
            let (text, to_stderr, code) = cli_text::printed(&e, &cmd, args);
            print(text, to_stderr, code)
        }),
        cli_text::Read::Print { text, to_stderr, code } => Err(print(text, to_stderr, code)),
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    if !text::set_language(&cli.language) {
        bail!(say!("LumaLink.UnknownLanguage", value = cli.language, list = luma_validate::LANGUAGES.join(", ")));
    }
    // `run --bin`: the Nebula folder named is the installed game for this command, chosen before the session reads it.
    if let Command::Run { bin: Some(bin), inputs, .. } | Command::Install { bin: Some(bin), inputs, .. } = &cli.command {
        let bin = std::path::absolute(bin).unwrap_or_else(|_| bin.clone());
        if lumalink_core::installed::Installed::at(&bin, inputs.game.as_deref()).is_none() {
            eprintln!("{}", say!("LumaLink.Run.BinNoGame", folder = bin.display()));
            return Ok(ExitCode::from(1));
        }
        lumalink_core::installed::Installed::choose(&bin, inputs.game.as_deref());
    }
    if let Err(why) = choose_session(cli.target.as_deref()) {
        eprintln!("lumalink: {why:#}");
        return Ok(ExitCode::from(1));
    }
    match cli.command {
        Command::New { folder, id, name, summary, authors, template } => new_mod(&folder, &template, &id, &name, &summary, &authors),
        Command::Check { path, inputs, json } if lumalink_core::modpack::is_modpack(&path) => {
            let report = lumalink_core::modpack::check(&path, &inputs.resolved())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&lumalink_core::modpack::report_json(&report))?);
            } else {
                lumalink_core::modpack::report_lines(&report).iter().for_each(|l| println!("{l}"));
            }
            Ok(if report.passed() { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        Command::Check { path, inputs, json } => {
            let report = validate(&path, &inputs)?;
            // Code checked against one game and built against another fails in ways (L505) that do not say so.
            let resolved = inputs.resolved();
            let mut script = Vec::new();
            if let Some(names) = resolved.names.as_deref().filter(|_| path.is_dir() && jobs::has_source(&path)) {
                let needs = jobs::NeedsFrom::from(&resolved);
                if jobs::code_out_of_date(&path, names, sdk_folder(None, Some(names)).as_deref(), &needs) {
                    eprintln!("{}", say!("LumaLink.Check.CodeNotBuiltHere", folder = path.display(), names = names.display()));
                }
                // The script checker's notes and errors too, as build says them (MODQA-047). A game it cannot read
                // is said; the validator's report stands.
                match jobs::check_scripts(&path, names, sdk_folder(None, Some(names)), &needs) {
                    Ok(lines) => script = lines,
                    Err(e) => eprintln!("{e:#}"),
                }
            }
            let script_failed = script.iter().any(|l| l.error && !l.to_stderr);
            if json {
                let mut value = jobs::report_json(&report);
                let lines: Vec<serde_json::Value> = script.iter().map(|l| serde_json::json!({ "text": l.text, "error": l.error })).collect();
                value["script"] = serde_json::Value::Array(lines);
                println!("{}", serde_json::to_string_pretty(&value)?);
            } else {
                for line in &script {
                    if line.to_stderr {
                        eprintln!("{}", line.text);
                    } else {
                        println!("{}", line.text);
                    }
                }
                print_report(&report);
            }
            Ok(if report.passed() && !script_failed { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        Command::Pack { folder, output, inputs } => pack(&folder, output, &inputs),
        Command::List { what, filter, game, self_description } => list(&what, game.as_deref(), self_description.as_deref(), filter.as_deref()),
        Command::Extract { from, names, output, game, self_description } => extract(&from, &names, &output, game.as_deref(), self_description.as_deref()),
        Command::Explain { code } => explain(&code),
        Command::PackModpack { folder, output, inputs } => pack_modpack(&folder, output, &inputs),
        Command::Profile { action, profile, output, id, name, summary, authors, pack_version, inputs } => {
            let about = match (id, summary) {
                (Some(id), Some(summary)) if !authors.is_empty() => Some(lumalink_core::modpack::About { id, name, version: pack_version, summary, authors }),
                _ => None,
            };
            profile_command(action.as_deref().unwrap_or("list"), profile.as_deref(), output, about, &inputs)
        }
        Command::Verify { luma, source } if lumalink_core::modpack::is_modpack(&luma) => {
            if lumalink_core::modpack::verify(&luma, &source)? {
                let bytes = std::fs::metadata(&luma).map(|m| m.len()).unwrap_or(0);
                println!("{}", say!("LumaLink.Verify.Same", luma = luma.display(), folder = source.display(), bytes = bytes));
                Ok(ExitCode::SUCCESS)
            } else {
                println!("{}", say!("LumaLink.Verify.Not", luma = luma.display(), folder = source.display()));
                Ok(ExitCode::from(1))
            }
        }
        Command::Verify { luma, source } => verify(&luma, &source),
        Command::Build { folder, names, sdk, clang, work, platforms, mods, no_installed } => {
            let names = if no_installed { names.with_context(|| session().no_names())? } else { names_or_installed(names)? };
            build(&folder, &names, sdk, clang, work, &platforms, &jobs::NeedsFrom { mods, no_installed })
        }
        Command::Run { path, dev_save, no_toolkit, bin: _, inputs, args } => {
            let saves = dev_save.as_deref().and_then(lumalink_core::dev::Saves::named).unwrap_or_default();
            run_game(&path, saves, no_toolkit, &inputs, &args)
        }
        Command::Install { path, bin: _, inputs, args } => install(&path, &inputs, &args),
        Command::Test { folder, bin, runner, python, work, lock, renderer, game } => test(&folder, bin, runner, python, work, lock, renderer, game),
        Command::Format { paths, check } => format(&paths, check),
        Command::Add(args) => add(*args),
        Command::Convert { from, folder, game, name, authors, accept_losses, base } => {
            // The session's game files place the files and name the textures when no other is named.
            let game = game.or_else(|| {
                let found = session().game();
                said_game(found.as_deref());
                found
            });
            convert(&from, &folder, game, name, authors, accept_losses, base)
        }
        Command::Lsp { names, sdk, no_installed } => lsp(names, sdk, no_installed),
        Command::Services { sdk, unreachable, forms } => services(sdk, unreachable, forms),
        // A target not there, an SDK or disc that is not one: refused (exit 1), with nothing changed.
        Command::Target { action, value } => refused_as_1(target(action.as_deref().unwrap_or("list"), value.as_deref(), cli.target.is_some())),
        Command::Import { disc, remove } => refused_as_1(import(disc.as_deref(), remove)),
        Command::Update { check, check_at_start } => update_lumalink(check, check_at_start.as_deref()),
        // parse prints the help and returns before run.
        Command::Help { .. } => Ok(ExitCode::SUCCESS),
    }
}

/// `update`: the setting when given; then the release list read now, and a newer version installed by its Setup (a
/// LumaLink Setup installed) or its page named.
fn update_lumalink(check: bool, setting: Option<&str>) -> Result<ExitCode> {
    if let Some(setting) = setting {
        let mut settings = update::Settings::load();
        settings.check_for_updates = setting == "on";
        settings.save()?;
        println!("{}", if settings.check_for_updates { say!("LumaLink.Update.AtStartOn") } else { say!("LumaLink.Update.AtStartOff") });
        if !check {
            return Ok(ExitCode::SUCCESS);
        }
    }
    println!("{}", say!("LumaLink.Update.Checking"));
    // Asked for: a skipped version is named too.
    let Some(release) = update::check_now()?.filter(|r| update::offered(r, None)) else {
        println!("{}", say!("LumaLink.Update.Newest", version = update::VERSION));
        return Ok(ExitCode::SUCCESS);
    };
    println!("{}", say!("LumaLink.Update.Available", version = release.version, current = update::VERSION));
    // Only a LumaLink Setup installed installs its update; any other copy (a build, a package manager's) is pointed to
    // the release's page.
    let installs = update::installed_copy();
    if check || !installs {
        println!("{}", if installs { say!("LumaLink.Update.HowTo") } else { say!("LumaLink.Update.DownloadFrom", page = release.page) });
        return Ok(ExitCode::SUCCESS);
    }
    {
        use std::io::{IsTerminal, Write};
        let terminal = std::io::stderr().is_terminal();
        let mut shown = u64::MAX;
        let mut progress = |got: u64, whole: u64| {
            let percent = (got * 100).checked_div(whole).unwrap_or(0);
            if terminal && whole > 0 && percent != shown {
                shown = percent;
                eprint!("\r{}", say!("LumaLink.Update.Downloading", version = release.version, percent = percent));
                let _ = std::io::stderr().flush();
            }
        };
        let setup = update::download(&release, &mut progress, &std::sync::atomic::AtomicBool::new(false));
        if terminal {
            eprintln!();
        }
        let setup = setup.map_err(|e| anyhow::anyhow!(e.to_string()))?;
        update::start_setup(&setup, false)?;
        println!("{}", say!("LumaLink.Update.Started", version = release.version));
    }
    Ok(ExitCode::SUCCESS)
}

/// What an import said, printed: the needs imported first and the mod, or why it was not (the exit code).
fn print_install(done: Install) -> Result<std::result::Result<(Option<String>, PathBuf), ExitCode>> {
    match done {
        Install::Imported { luma, id, mods, first } => {
            for line in &first {
                println!("{line}");
            }
            println!("{}", say!("LumaLink.Run.Imported", file = luma.display()));
            Ok(Ok((id, mods)))
        }
        Install::NotImported { luma, why } => {
            println!("{}", say!("LumaLink.Run.NotImported", file = luma.display(), why = why));
            Ok(Err(ExitCode::from(1)))
        }
        Install::NotPacked(report, outcome) => print_pack(&report, outcome).map(Err),
        Install::Refused(report) => {
            print_report(&report);
            Ok(Err(ExitCode::from(1)))
        }
        Install::PackRefused(report) => {
            lumalink_core::modpack::report_lines(&report).iter().for_each(|l| println!("{l}"));
            Ok(Err(ExitCode::from(1)))
        }
    }
}

/// `install`: the mod at `path` imported into the installed game's mods (as `run` imports it), the game not started. A
/// mod folder with code is built first, as `run` builds it.
fn install(path: &Path, inputs: &Inputs, game_args: &[OsString]) -> Result<ExitCode> {
    let Some(found) = installed_or_say() else { return Ok(ExitCode::from(1)) };
    let inputs = inputs.resolved();
    if path.is_dir() && jobs::has_source(path) {
        let names = found.self_description().or_else(|| session().names());
        let names = names.as_deref().with_context(|| session().no_names())?;
        let built = jobs::build_mod(path, names, jobs::sdk_folder(None, Some(names)), None, None, &[], &jobs::NeedsFrom::from(&inputs))?;
        for line in &built.lines {
            if line.to_stderr { eprintln!("{}", line.text.trim_end()) } else { println!("{}", line.text.trim_end()) }
        }
        if let Some(failed) = &built.failed {
            if let jobs::BuildFailed::Platforms(why) = failed {
                eprintln!("{}", why.trim_end());
            }
            return Ok(ExitCode::from(1));
        }
    }
    Ok(match print_install(jobs::install(path, &inputs, &found, game_args)?)? {
        Ok(_) => ExitCode::SUCCESS,
        Err(code) => code,
    })
}

/// The installed game started with the mod at `path` (a folder, packed first as `pack` packs it, or a
/// .luma), imported into the game's mods by the game's own mod tool (`jobs::install`). A folder plays in dev mode: with
/// a Nebula that has Dev Mode, in a session (`dev::Session`) on `saves`, with the target's dev toolkit unless
/// `no_toolkit`, each change reloaded by kind; with an older one, a folder with code, each change of its code reloaded.
fn run_game(path: &Path, saves: lumalink_core::dev::Saves, no_toolkit: bool, inputs: &Inputs, game_args: &[OsString]) -> Result<ExitCode> {
    use lumalink_core::dev;
    // Playing needs a Nebula the target is for: one of another version (or none) is never started.
    let Some(found) = installed_or_say() else { return Ok(ExitCode::from(1)) };
    let inputs = inputs.resolved();
    // A mod folder with code is built first (reload.md 5).
    let coded = path.is_dir() && jobs::has_source(path);
    let dev_mode = path.is_dir() && found.dev_mode();
    let names = found.self_description().or_else(|| session().names());
    let build = |folder: &Path| -> Result<(Vec<jobs::BuildLine>, bool)> {
        let names = names.as_deref().with_context(|| session().no_names())?;
        let built = jobs::build_mod(folder, names, jobs::sdk_folder(None, Some(names)), None, None, &[], &jobs::NeedsFrom::from(&inputs))?;
        let mut lines = built.lines;
        if let Some(jobs::BuildFailed::Platforms(why)) = &built.failed {
            lines.push(jobs::BuildLine { text: why.clone(), error: true, to_stderr: true });
        }
        Ok((lines, built.failed.is_none()))
    };
    let print_lines = |lines: &[jobs::BuildLine]| {
        for line in lines {
            if line.to_stderr { eprintln!("{}", line.text.trim_end()) } else { println!("{}", line.text.trim_end()) }
        }
    };
    if coded {
        let (lines, ok) = build(path)?;
        print_lines(&lines);
        if !ok {
            return Ok(ExitCode::from(1));
        }
    }
    let (id, mods) = match print_install(jobs::install(path, &inputs, &found, game_args)?)? {
        Ok(imported) => imported,
        Err(code) => return Ok(code),
    };
    let pak = inputs.game.clone().unwrap_or_else(|| found.pak.clone());
    let dev = if coded || dev_mode { id.clone() } else { None };
    if (coded || dev_mode) && dev.is_none() {
        println!("{}", say!("LumaLink.Run.NoDevId"));
    }
    let mut args = game_args.to_vec();
    let mut dev_session = None;
    if let Some(id) = &dev {
        // Named on its own too: a session the game refuses leaves the reload of code as before.
        args.extend(["--mod-dev".into(), id.into()]);
        if dev_mode {
            let mut plan = dev::Plan { dev_mods: vec![id.clone()], watch: vec![path.to_path_buf()], saves, mandatory: vec![] };
            if !no_toolkit {
                match dev::toolkit_for(session().target.folder.as_deref(), id) {
                    dev::Toolkit::Bundled(kit) => {
                        println!("{}", say!("LumaLink.Run.Toolkit", file = kit.display()));
                        plan.mandatory.push(kit);
                    }
                    dev::Toolkit::Own(kit) => println!("{}", say!("LumaLink.Run.OwnToolkit", file = kit.display())),
                    dev::Toolkit::None => println!("{}", say!("LumaLink.Run.NoToolkit")),
                }
            }
            let written = dev::Session::write(&dev::sessions_folder(), &plan)?;
            args.extend(written.args());
            dev_session = Some(written);
        } else {
            println!("{}", say!("LumaLink.Run.NoDevMode"));
        }
    }
    let (program, mut game) = jobs::start_game(&found, &pak, &args)?;
    println!("{}", say!("LumaLink.Run.Started", program = program.display()));
    let Some(id) = dev else { return Ok(ExitCode::SUCCESS) };
    let mut served = found.reload_kinds();
    if let Some(written) = dev_session {
        match written.wait(&mut game, dev::TAKE_WITHIN) {
            dev::Took::Taken => println!("{}", lumalink_core::dev::session_words(saves)),
            _ => {
                eprintln!("{}", say!("LumaLink.Run.DevSessionOff"));
                served = [dev::Kind::Code].into();
            }
        }
        written.end();
    }
    println!("{}", dev::playing(&id, &served));
    let mut watch = dev::Watch::new(path, &id, &mods, game).serving(&served);
    let mut install = |folder: &Path| -> Result<Option<String>> {
        Ok(match jobs::install_for_reload(folder, &inputs, &found, game_args)? {
            Install::Imported { .. } => None,
            Install::NotImported { why, .. } => Some(why),
            Install::NotPacked(report, _) | Install::Refused(report) => {
                print_report(&report);
                Some(say!("LumaLink.Run.NotPacked"))
            }
            Install::PackRefused(report) => {
                lumalink_core::modpack::report_lines(&report).iter().for_each(|l| println!("{l}"));
                Some(say!("LumaLink.Run.NotPacked"))
            }
        })
    };
    let mut build = build;
    while !watch.ended() {
        std::thread::sleep(std::time::Duration::from_millis(500));
        for event in watch.poll(&mut build, &mut install)? {
            dev_event(&event, &print_lines);
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// One thing dev mode saw, said (`lumalink run`).
fn dev_event(event: &lumalink_core::dev::Event, print_lines: &dyn Fn(&[jobs::BuildLine])) {
    use lumalink_core::dev::{Event, Kind};
    match event {
        Event::Building => println!("{}", say!("LumaLink.Run.Building")),
        Event::Built { lines, .. } => print_lines(lines),
        Event::NotInstalled(why) => eprintln!("{}", say!("LumaLink.Run.NotReloaded", why = why)),
        Event::Asked { n, kind: Kind::Code, .. } => println!("{}", say!("LumaLink.Run.Asked", n = n)),
        Event::Asked { n, kind, paths } => println!("{}", say!("LumaLink.Run.AskedFiles", kind = kind.words(), count = paths, n = n)),
        Event::Reloaded(answer) if answer.ok && answer.kind == Kind::Code => println!("{}", say!("LumaLink.Run.Reloaded")),
        Event::Reloaded(answer) if answer.ok => {
            println!("{}", say!("LumaLink.Run.ReloadedKind", kind = answer.kind.words(), count = answer.count, ms = answer.ms));
            if !answer.why.is_empty() {
                println!("{}", answer.why);
            }
            if answer.restart {
                println!("{}", say!("LumaLink.Run.Restart"));
            }
        }
        Event::Reloaded(answer) => eprintln!("{}", say!("LumaLink.Run.NotReloaded", why = answer.why)),
        Event::Later(kind) => println!("{}", say!("LumaLink.Run.KindLater", kind = kind.words())),
        Event::GameEnded => println!("{}", say!("LumaLink.Run.GameEnded")),
    }
}

/// `add character <model.glb> <folder> --replaces <name>` (`jobs::add_character`): the report printed and
/// written beside the folder, then the mod's check.
/// A part of a mod by command (`lumalink_core::add`), or a character. An option the item does not
/// take, or one it needs and was not given, is refused by name before anything is read.
fn add(args: AddArgs) -> Result<ExitCode> {
    use lumalink_core::add::{self, Added, LayerPart, OptionPart, Part};
    let AddArgs {
        what, value, folder, replaces, as_asset, joints, version, why, hosts, roots, kind, default, name, summary, min, max, step, values,
        max_length, when_options, when_regions, when_languages, when_platforms, when_code, at, layer, region, inputs,
    } = args;
    if !add::Part::WORDS.contains(&what.as_str()) {
        bail!(say!("LumaLink.Add.What", value = what, list = add::Part::WORDS.join(", ")));
    }
    let given: [(&str, bool); 24] = [
        ("--replaces", replaces.is_some()),
        ("--as", as_asset.is_some()),
        ("--joint", !joints.is_empty()),
        ("--version", version.is_some()),
        ("--why", why.is_some()),
        ("--host", !hosts.is_empty()),
        ("--root", !roots.is_empty()),
        ("--kind", kind.is_some()),
        ("--default", default.is_some()),
        ("--name", name.is_some()),
        ("--summary", summary.is_some()),
        ("--min", min.is_some()),
        ("--max", max.is_some()),
        ("--step", step.is_some()),
        ("--value", !values.is_empty()),
        ("--max-length", max_length.is_some()),
        ("--when-option", !when_options.is_empty()),
        ("--when-region", !when_regions.is_empty()),
        ("--when-language", !when_languages.is_empty()),
        ("--when-platform", !when_platforms.is_empty()),
        ("--when-code", when_code),
        ("--at", at.is_some()),
        ("--layer", layer != "base"),
        ("--region", region.is_some()),
    ];
    // What each item takes, and of that what it needs.
    let (takes, needs): (&[&str], &[&str]) = match what.as_str() {
        "character" => (&["--replaces", "--as", "--joint"], &["--replaces"]),
        "need" => (&["--version"], &[]),
        "conflict" => (&["--why"], &["--why"]),
        "text" => (&["--name", "--summary"], &[]),
        "permission" => (&["--why", "--host", "--root"], &["--why"]),
        "option" => (&["--kind", "--default", "--name", "--min", "--max", "--step", "--value", "--max-length"], &["--kind", "--default", "--name"]),
        "layer" => (&["--when-option", "--when-region", "--when-language", "--when-platform", "--when-code"], &[]),
        "file" => (&["--at", "--layer"], &["--at"]),
        "asset" | "texture" => (&["--at", "--layer"], &[]),
        "save" => (&["--region", "--why"], &["--region", "--why"]),
        _ => (&[], &[]),
    };
    for (flag, is) in given {
        if is && !takes.contains(&flag) {
            bail!(say!("LumaLink.Add.NotFor", flag = flag, what = what));
        }
    }
    for flag in needs {
        if !given.iter().any(|(f, is)| f == flag && *is) {
            bail!(say!("LumaLink.Add.Missing", flag = flag, what = what));
        }
    }
    let check = inputs.resolved();
    if what == "character" {
        let pak = match check.game.clone() {
            Some(pak) => pak,
            None => installed_pak()?,
        };
        let mut choices = Vec::new();
        for j in &joints {
            let Some((g, s)) = j.split_once('=') else { bail!(say!("LumaLink.Character.JointForm", value = j)) };
            choices.push((g.trim().to_string(), s.trim().to_string()));
        }
        let made = jobs::add_character(Path::new(&value), &folder, replaces.as_deref().unwrap_or_default(), as_asset.as_deref(), &choices, &pak, &check)?;
        for line in &made.lines {
            println!("{line}");
        }
        println!("{}", say!("LumaLink.Character.Written", file = made.file.display(), report = made.report_file.display()));
        print_report(&made.report);
        return Ok(if made.report.passed() { ExitCode::SUCCESS } else { ExitCode::from(1) });
    }
    let text = |t: Option<String>| t.unwrap_or_default();
    let from = PathBuf::from(&value);
    let part = match what.as_str() {
        "need" => Part::Need { id: value, version: version.unwrap_or_else(|| "*".into()) },
        "conflict" => Part::Conflict { id: value, why: text(why) },
        "after" => Part::Load { id: value, before: false },
        "before" => Part::Load { id: value, before: true },
        "takes-over" => Part::TakesOver { id: value },
        "author" => Part::Author { name: value },
        "text" => Part::Text { language: value, name, summary },
        "permission" => Part::Permission { name: value, why: text(why), hosts, roots },
        "option" => Part::Option(OptionPart { key: value, kind: text(kind), default: text(default), name: text(name), min, max, step, values, max_length }),
        "layer" => Part::Layer(LayerPart { name: value, options: when_options, regions: when_regions, languages: when_languages, platforms: when_platforms, code: when_code }),
        "file" => Part::File { from, at: text(at), layer },
        "asset" => {
            let at = match at {
                Some(at) => at,
                None => from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            };
            Part::Asset { from, at, layer }
        }
        "texture" => Part::Texture { from, name: at, layer },
        "icon" => Part::Icon { from },
        "picture" => Part::Picture { from },
        "save" => Part::Save { from, region: text(region), why: text(why) },
        "script" => Part::Script { name: value },
        "patch" => Part::Patch { at: value, layer },
        _ => unreachable!("every word of Part::WORDS"),
    };
    match add::add(&folder, &part, &check)? {
        Added::Done { lines, report } => {
            for line in &lines {
                println!("{line}");
            }
            print_report(&report);
            Ok(if report.passed() { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        Added::Refused { errors } => {
            for f in &errors {
                print_finding(f);
            }
            println!("{}", say!("LumaLink.Add.Refused", folder = folder.display(), count = errors.len()));
            Ok(ExitCode::from(1))
        }
    }
}

/// The editor server, reading the game from --names, else the installed game's self-description. Without
/// either it serves the language alone (the game's names are then not known, which its diagnostics say).
fn lsp(names: Option<PathBuf>, sdk: Option<PathBuf>, no_installed: bool) -> Result<ExitCode> {
    let folder = names.or_else(|| if no_installed { None } else { session().names() });
    let sdk = sdk_folder(sdk, folder.as_deref());
    let game = match &folder {
        Some(folder) => {
            let game = lumalink_core::editor::GameView::read(folder, sdk.as_deref()).map_err(|why| anyhow::anyhow!(say!("LumaLink.Rows.BadTypes", path = folder.display(), why = why)))?;
            for e in &game.unread {
                eprintln!("{}", say!("LumaLink.Build.ServiceUnread", why = e));
            }
            game
        }
        None => {
            eprintln!("{}", say!("LumaLink.Lsp.NoGame"));
            lumalink_core::editor::GameView::default()
        }
    };
    let language = luma_validate::LANGUAGES.iter().position(|l| *l == text::language()).unwrap_or(0);
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut output = std::io::stdout().lock();
    let code = lumalink_core::lsp::Server::new(game, language).serve(&mut input, &mut output)?;
    Ok(ExitCode::from(code as u8))
}

/// The mod's tests: its `test` blocks (test_blocks) and its test folders through the harness (`jobs::test`), each
/// verdict and each check said; exit 0 only when every test passed, on every renderer.
#[allow(clippy::too_many_arguments)]
fn test(folder: &Path, bin: Option<PathBuf>, runner: Option<PathBuf>, python: Option<PathBuf>, work: Option<PathBuf>, lock: Option<PathBuf>, renderer: Option<String>, game: Option<PathBuf>) -> Result<ExitCode> {
    use lumalink_core::test_blocks;
    if !folder.join("luma.json").is_file() {
        bail!(say!("LumaLink.Add.NoMod", folder = folder.display()));
    }
    let blocks = test_blocks::blocks(folder);
    // The harness runs when the mod has test folders or `test game` blocks; plain blocks alone need no game run.
    let harness = !jobs::test_folders(folder)?.is_empty() || !blocks.game.is_empty();
    if !harness && blocks.plain.is_empty() {
        bail!(say!("LumaLink.Test.NoTests", folder = folder.join("tests").display()));
    }
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    // Without a bin folder: the installed game's version folder, with the installed game.pak for each run (the folder
    // has no pak.path). A bin folder that is an install's version folder (<install>/versions/<version>) plays that
    // install's content/game.pak; a build folder, its own pak.path.
    let (bin, pak) = match bin.or_else(|| env("LUMA_TEST_BIN")) {
        Some(bin) => {
            let install = bin.parent().filter(|v| v.file_name().is_some_and(|n| n == "versions")).and_then(Path::parent);
            let beside = install.map(|i| i.join("content").join("game.pak")).filter(|p| p.is_file());
            (bin, beside)
        }
        None => match installed().and_then(|i| i.version.clone().map(|v| (v, i.pak.clone()))) {
            Some((version, pak)) => (version, Some(pak)),
            // Without a build folder the tests run in the installed Nebula: one of another version (or none) is never
            // started, and the refusal says what still works and what to do.
            None => {
                eprintln!("{}", link_refusal().unwrap_or_else(|| say!("LumaLink.Test.NoBin")));
                return Ok(ExitCode::from(1));
            }
        },
    };
    let pak = game.or(pak);
    let work = work.unwrap_or_else(|| {
        let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "mod".into());
        folder.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).join(format!("{name}-tests"))
    });
    // A work folder inside the mod folder would be copied into the game with the mod, each run inside the last.
    let whole = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    if whole(&work).starts_with(whole(folder)) {
        bail!(say!("LumaLink.Test.WorkInside", work = work.display(), folder = folder.display()));
    }
    // The game's self-description folder is `luma` in its program folder, the mods it comes with in its `mods`.
    let names = env("LUMA_NAMES").unwrap_or_else(|| Some(bin.join("luma")).filter(|p| p.is_dir()).unwrap_or_else(|| bin.clone()));
    // The test blocks: the mod's test build for this system, in a copy of the mod under the work folder.
    let under = if blocks.is_empty() { None } else { Some(test_build(folder, &work, &names)?) };
    let mut blocks_passed = true;
    if let (Some(under), false) = (&under, blocks.plain.is_empty()) {
        let exe = std::env::current_exe().with_context(|| say!("LumaLink.Test.Block.NoProcess", path = "lumalink"))?;
        let outcome = test_blocks::run_plain(&exe, &under.library, &under.folder.join("luma.json"), &blocks.plain, test_blocks::PLAIN_LIMIT)?;
        eprint!("{}", outcome.said);
        for line in &outcome.log {
            println!("{line}");
        }
        for line in test_blocks::lines(&outcome, false) {
            println!("{line}");
        }
        blocks_passed = outcome.all_passed() && outcome.before.is_empty();
    }
    if !harness {
        return Ok(if blocks_passed { ExitCode::SUCCESS } else { ExitCode::from(1) });
    }
    // The test parts: a build folder's own (a Nebula tree's build), else the test kit installed with LumaLink (the
    // game ships none): its runner, its test extension, and the game half built from its source.
    let kit = if bin.join(TEST_EXTENSION).is_file() { None } else { Some(jobs::test_kit().filter(|k| k.join(TEST_EXTENSION).is_file()).with_context(|| say!("LumaLink.Test.NoKit"))?) };
    let runner = runner.or_else(|| env("LUMA_TEST_RUNNER")).or_else(|| match &kit {
        Some(k) => Some(k.join("tools/lumacore/luma_test.py")).filter(|p| p.is_file()),
        None => jobs::find_runner(&bin),
    });
    let Some(runner) = runner else {
        bail!(say!("LumaLink.Test.NoRunner", path = kit.as_deref().unwrap_or(bin.as_path()).join("tools/lumacore/luma_test.py").display()));
    };
    let python = python.or_else(|| env("LUMALINK_PYTHON")).unwrap_or_else(|| PathBuf::from("python"));
    let lock = lock.or_else(|| env("LUMA_TEST_LOCK")).unwrap_or_else(|| work.join("run.lock"));
    // The mod's code is built by `lumalink build` (every platform) before its tests run.
    let build = |f: &Path| build_for_test(f, &names);
    let (extension, half) = match &kit {
        Some(k) => {
            let host: Vec<String> = lumalink_core::build::HOST.iter().map(|h| h.to_string()).collect();
            let half = |f: &Path| jobs::build_c_mod(f, sdk_folder(None, Some(&names)), &host);
            (Some(k.join(TEST_EXTENSION)), Some(jobs::build_game_half(k, &work, &half)?))
        }
        None => (None, None),
    };
    // The `test game` blocks: one more harness test, written beside the test build, whose mod is the test build.
    let game_test = match &under {
        Some(under) if !blocks.game.is_empty() => {
            let at = work.join("game-tests").join(test_blocks::GAME_TEST);
            test_blocks::write_game_test(&at, &under.folder, &under.id, blocks.game.len(), GAME_TESTS_SECONDS)?;
            Some(at)
        }
        _ => None,
    };
    let extra: Vec<PathBuf> = game_test.iter().cloned().collect();
    let setup = jobs::TestSetup { bin, pak, runner, python, work, lock, renderer, extension, half, extra };
    let mut each = |run: &jobs::TestRun| {
        let name = run.test.display();
        if run.results.is_empty() {
            eprint!("{}", run.said);
            println!("{}", say!("LumaLink.Test.NoResult", test = name, code = run.code));
        }
        for r in &run.results {
            println!("{}", say!("LumaLink.Test.Verdict", test = r.test, renderer = r.renderer, verdict = r.verdict, reason = r.reason));
            for (check, result, actual) in &r.checks {
                println!("{}", say!("LumaLink.Test.Check", result = result, check = check, actual = actual));
            }
            // The game tests one by one, from what the run left (its facts).
            if let (Some(at), Some(under), Some(run_folder)) = (&game_test, &under, r.file.parent()) {
                if run.test == *at {
                    for line in test_blocks::lines(&test_blocks::game_outcome(run_folder, &under.id, &blocks.game), true) {
                        println!("{line}");
                    }
                }
            }
        }
        for why in &run.unreadable {
            println!("{why}");
        }
        if !run.results.is_empty() {
            for renderer in run.missing() {
                println!("{}", say!("LumaLink.Test.NoResultOn", test = name, renderer = renderer));
            }
        }
    };
    let runs = jobs::test(folder, &setup, &build, &mut each)?;
    let passed = runs.iter().filter(|r| r.passed()).count();
    println!("{}", say!("LumaLink.Test.Summary", passed = passed, count = runs.len(), work = setup.work.display()));
    Ok(if passed == runs.len() && blocks_passed { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// How long the `test game` blocks may take together, in seconds (the harness test's `limit_seconds`); a mod whose
/// game tests need longer writes them as a test folder with its own limit.
const GAME_TESTS_SECONDS: u32 = 600;

/// A mod's test build (test_blocks): the copy it was built in, the mod's id, and the library for this system.
struct TestBuild {
    folder: PathBuf,
    id: String,
    library: PathBuf,
}

/// The mod in `folder` copied under `work` and built there as a test build for this system: the `test` blocks written.
fn test_build(folder: &Path, work: &Path, names: &Path) -> Result<TestBuild> {
    let Some(host) = lumalink_core::build::HOST else {
        bail!(say!("LumaLink.Test.NotBuilt", folder = folder.display(), why = say!("LumaLink.Test.Block.NoHost")));
    };
    let manifest: serde_json::Value = std::fs::read(folder.join("luma.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .with_context(|| say!("LumaLink.CannotRead", path = folder.join("luma.json").display()))?;
    let id = manifest.get("id").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
    let copy = work.join("under-test").join(if id.is_empty() { "mod" } else { id.as_str() });
    lumalink_core::test_blocks::copy_for_tests(folder, &copy)?;
    let built = jobs::build_mod_as(&copy, names, sdk_folder(None, Some(names)), None, None, &[host.to_string()], &jobs::NeedsFrom { mods: None, no_installed: true }, true)?;
    for line in &built.lines {
        if line.to_stderr {
            eprint!("{}", line.text);
        } else {
            println!("{}", line.text);
        }
    }
    match built.failed {
        Some(jobs::BuildFailed::Script(count)) => bail!(say!("LumaLink.Test.NotBuilt", folder = folder.display(), why = say!("LumaLink.Build.ScriptErrors", count = count))),
        Some(jobs::BuildFailed::Platforms(why)) => bail!(say!("LumaLink.Test.NotBuilt", folder = folder.display(), why = why)),
        None => {}
    }
    let code = copy.join("code").join(host);
    let library = std::fs::read_dir(&code)
        .ok()
        .and_then(|e| e.flatten().map(|e| e.path()).find(|p| p.is_file() && p.file_stem().is_some_and(|s| s == "mod")))
        .with_context(|| say!("LumaLink.CannotRead", path = code.display()))?;
    Ok(TestBuild { folder: copy, id, library })
}

/// `lumalink build`: the mod's LumaScript checked, written as C and built into `code/<platform>/mod.<ending>` for each
/// platform given; by default every one the game runs on and every one the mod lists already (build::default_platforms).
fn build(folder: &Path, names: &Path, sdk: Option<PathBuf>, clang: Option<PathBuf>, work: Option<PathBuf>, platforms: &[String], needs: &jobs::NeedsFrom) -> Result<ExitCode> {
    Ok(match build_mod(folder, names, sdk, clang, work, platforms, needs)? {
        None => ExitCode::SUCCESS,
        Some(_) => ExitCode::from(1),
    })
}

/// [`build`]'s work: None built, or the count of script errors (each said).
fn build_mod(folder: &Path, names: &Path, sdk: Option<PathBuf>, clang: Option<PathBuf>, work: Option<PathBuf>, platforms: &[String], needs: &jobs::NeedsFrom) -> Result<Option<usize>> {
    let built = jobs::build_mod(folder, names, sdk_folder(sdk, Some(names)), clang, work, platforms, needs)?;
    for line in &built.lines {
        if line.to_stderr {
            eprint!("{}", line.text);
        } else {
            println!("{}", line.text);
        }
    }
    match built.failed {
        Some(jobs::BuildFailed::Script(count)) => Ok(Some(count)),
        Some(jobs::BuildFailed::Platforms(why)) => bail!(why),
        None => Ok(None),
    }
}

/// The build `test` runs first: `lumalink build`'s own, with the game's names (`names`: LUMA_NAMES, else the bin
/// folder's `luma`, else the bin folder) and the SDK from LUMA_INCLUDE, for every platform the mod's luma.json lists in `code.platforms` (the game
/// refuses a mod with a listed platform's library missing, L501), and for this machine's platform when it lists none.
fn build_for_test(folder: &Path, names: &Path) -> Result<()> {
    let listed: Vec<String> = std::fs::read(folder.join("luma.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("code")?.get("platforms")?.as_array().cloned())
        .map(|a| a.iter().filter_map(|p| p.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let platforms = if listed.is_empty() { lumalink_core::build::HOST.into_iter().map(str::to_string).collect() } else { listed };
    // The game under test is the bin folder's, not the installed one: no needed mod comes from the installed game.
    match build_mod(folder, names, None, None, None, &platforms, &jobs::NeedsFrom { mods: None, no_installed: true })? {
        None => Ok(()),
        Some(count) => bail!(say!("LumaLink.Test.NotBuilt", folder = folder.display(), why = say!("LumaLink.Build.ScriptErrors", count = count))),
    }
}

/// Runs the validator on a folder or a .luma with the inputs given, the installed game's in place of those not named.
fn validate(path: &Path, inputs: &Inputs) -> Result<Report> {
    jobs::validate(path, &inputs.resolved())
}

fn print_finding(f: &Finding) {
    println!("{}", jobs::finding_line(f));
}

fn print_report(report: &Report) {
    for line in jobs::report_lines(report) {
        println!("{line}");
    }
}

fn new_mod(folder: &Path, template: &str, id: &str, name: &str, summary: &str, authors: &[String]) -> Result<ExitCode> {
    use lumalink_core::templates;
    match jobs::new_from(folder, template, id, name, summary, authors)? {
        NewMod::Made(folder) => {
            if template == templates::DEFAULT {
                println!("{}", say!("LumaLink.Made", folder = folder.display()));
            } else {
                println!("{}", say!("LumaLink.New.FromTemplate", folder = folder.display(), template = template, about = templates::about(template)));
            }
            if templates::spec(template)?.pack {
                println!("{}", say!("LumaLink.New.ModpackNext", id = id));
            }
            Ok(ExitCode::SUCCESS)
        }
        NewMod::Refused(report) => {
            print_report(&report);
            Ok(ExitCode::from(1))
        }
    }
}

/// The mod at `from` as the mod folder `folder` in the one form, then checked as `check` checks it.
fn convert(from: &Path, folder: &Path, game: Option<PathBuf>, name: Option<String>, authors: Vec<String>, accept_losses: bool, base: Option<PathBuf>) -> Result<ExitCode> {
    use lumalink_core::convert::Given;
    let check = Inputs { names: None, platforms: vec![], game, no_installed: false, mods: None }.resolved();
    match jobs::convert(from, folder, &Given { name, authors, accept_losses, base }, &check)? {
        jobs::Convert::Losses(losses) => {
            for (path, why) in &losses.0 {
                println!("  {}", say!("LumaLink.Convert.LeftOut", path = path, why = why));
            }
            println!("{losses}");
            Ok(ExitCode::from(1))
        }
        jobs::Convert::NeedsGame(why) => bail!("{why}\n{}", say!("LumaLink.Convert.GiveGame")),
        jobs::Convert::Done { converted, report } => {
            for note in &converted.notes {
                // A loss here was accepted (--accept-losses): it is left out, not an error (MODQA-019).
                let level = match note.level {
                    lumalink_core::plan::Level::Info => say!("LumaLink.Level.Note"),
                    lumalink_core::plan::Level::Lost => say!("LumaLink.Level.LeftOut"),
                    lumalink_core::plan::Level::Blocked => say!("LumaLink.Level.Error"),
                };
                println!("  {level}: {}", note.text);
            }
            for (path, why) in &converted.left_out {
                println!("  {}", say!("LumaLink.Convert.LeftOut", path = path, why = why));
            }
            println!("{}", lumalink_core::convert::done_line(folder, &converted));
            let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| folder.display().to_string());
            for line in jobs::check_of_lines(&report, &name) {
                println!("{line}");
            }
            Ok(if report.passed() { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
    }
}

fn pack(folder: &Path, output: Option<PathBuf>, inputs: &Inputs) -> Result<ExitCode> {
    let inputs = inputs.resolved();
    // Code not built from what the folder holds now, with this LumaLink and against the self-description pack checks
    // with, is built first, as the window and `lumalink run` do: what is packed is the source.
    if jobs::has_source(folder) {
        let names = inputs.names.clone().with_context(|| session().no_names())?;
        // Built with the needed mods the check finds them in.
        let needs = jobs::NeedsFrom::from(&inputs);
        if jobs::code_out_of_date(folder, &names, sdk_folder(None, Some(&names)).as_deref(), &needs) && build_mod(folder, &names, None, None, None, &[], &needs)?.is_some() {
            println!("{}", say!("LumaLink.NotPacked.Errors"));
            return Ok(ExitCode::from(1));
        }
    }
    let (report, outcome) = jobs::pack(folder, output, &inputs)?;
    print_pack(&report, outcome)
}

/// `lumalink pack-modpack`: a modpack folder written as a .lumas once the pack check passes it.
fn pack_modpack(folder: &Path, output: Option<PathBuf>, inputs: &Inputs) -> Result<ExitCode> {
    let (report, packed) = lumalink_core::modpack::pack_modpack(folder, output, &inputs.resolved())?;
    lumalink_core::modpack::report_lines(&report).iter().for_each(|l| println!("{l}"));
    match packed {
        Some(p) => {
            println!("{}", say!("LumaLink.Modpack.Packed", file = p.file.display(), members = p.members, bytes = p.bytes));
            Ok(ExitCode::SUCCESS)
        }
        None => {
            println!("{}", say!("LumaLink.Modpack.NotPacked"));
            Ok(ExitCode::from(1))
        }
    }
}

/// `lumalink profile`: the player's mod profiles listed, or one exported as a .lumas.
fn profile_command(action: &str, profile: Option<&str>, output: Option<PathBuf>, about: Option<lumalink_core::modpack::About>, inputs: &Inputs) -> Result<ExitCode> {
    use lumalink_core::modpack;
    let data = lumalink_core::installed::data_folder().with_context(|| say!("LumaLink.Update.NoFolder"))?;
    match action {
        "export" => {
            let about = about.with_context(|| say!("LumaLink.Profile.NeedsAbout"))?;
            let output = output.unwrap_or_else(|| PathBuf::from(format!("{}-{}.{}", about.id, about.version, modpack::ENDING)));
            let exported = modpack::export_profile(&data, profile, &about, &output, &inputs.resolved())?;
            exported.left_out.iter().for_each(|id| println!("{}", say!("LumaLink.Profile.LeftOut", id = id)));
            modpack::report_lines(&exported.report).iter().for_each(|l| println!("{l}"));
            match exported.packed {
                Some(p) => {
                    println!("{}", say!("LumaLink.Modpack.Packed", file = p.file.display(), members = p.members, bytes = p.bytes));
                    Ok(ExitCode::SUCCESS)
                }
                None => {
                    println!("{}", say!("LumaLink.Modpack.NotPacked"));
                    Ok(ExitCode::from(1))
                }
            }
        }
        _ => {
            if profile.is_some() {
                bail!(say!("LumaLink.Target.NoValue"));
            }
            for row in modpack::profiles(&data)? {
                let mark = if row.active { "*" } else { " " };
                println!("{mark} {}", say!("LumaLink.Profile.Entry", name = row.name, on = row.on));
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// A pack's report and what came of it, with the exit status.
fn print_pack(report: &Report, outcome: PackOutcome) -> Result<ExitCode> {
    print_report(report);
    match outcome {
        PackOutcome::Packed { file, summary } => {
            println!("{}", say!("LumaLink.Packed", file = file.display(), files = summary.files, bytes = summary.bytes, unpacked = summary.unpacked));
            Ok(ExitCode::SUCCESS)
        }
        PackOutcome::Errors => {
            println!("{}", say!("LumaLink.NotPacked.Errors"));
            Ok(ExitCode::from(1))
        }
        PackOutcome::Unchecked => {
            // Pack refuses while any rule could not be checked.
            println!("{}", say!("LumaLink.NotPacked.Unchecked"));
            Ok(ExitCode::from(1))
        }
        PackOutcome::WrittenFails(again) => {
            print_report(&again);
            bail!(say!("LumaLink.WrittenFails"))
        }
    }
}

/// Table columns' names: from `self_description` when given, else the installed game's self-description, else none,
/// then the names of the files in `store` (columns no name covers are shown by their hash, said on stderr when the
/// game's names are missing).
fn column_names(self_description: Option<&Path>, store: &Path) -> Result<ColumnNames> {
    let installed_self = || session().names().map(|n| n.join("smg_game.luma-self.json")).filter(|p| p.is_file());
    let mut names = match self_description.map(Path::to_path_buf).or_else(installed_self) {
        Some(path) => ColumnNames::from_self_description(&std::fs::read(&path).with_context(|| say!("LumaLink.CannotRead", path = path.display()))?, &path)?,
        None => ColumnNames::none(),
    };
    if names.is_empty() {
        eprintln!("{}", say!("LumaLink.ColumnsByHash"));
    }
    names.add_store_names(store)?;
    Ok(names)
}

fn list(what: &str, game: Option<&Path>, self_description: Option<&Path>, filter: Option<&str>) -> Result<ExitCode> {
    // A kind of thing in the game, with no game named: the installed one's.
    let found;
    let game = match game {
        None if LIST_KINDS.contains(&what) && !Path::new(what).is_file() => {
            found = installed_pak()?;
            Some(found.as_path())
        }
        other => other,
    };
    let Some(game) = game else {
        if filter.is_some() {
            bail!(say!("LumaLink.FilterForGame"));
        }
        // A modpack: its entries, then its members as its pack.json and the pack check read them.
        if lumalink_core::modpack::is_modpack(Path::new(what)) && Path::new(what).is_file() {
            let report = lumalink_core::modpack::check(Path::new(what), &jobs::Inputs::none())?;
            let Ok(entries) = lumalink_core::luma_file::list(Path::new(what)) else {
                lumalink_core::modpack::report_lines(&report).iter().for_each(|l| println!("{l}"));
                return Ok(ExitCode::from(1));
            };
            let (stored, deflate) = (say!("LumaLink.Method.Stored"), say!("LumaLink.Method.Deflate"));
            let width = stored.chars().count().max(deflate.chars().count());
            for e in entries {
                println!("{:>12} {:>12} {:<width$} {}", e.unpacked, e.packed, if e.stored { &stored } else { &deflate }, e.name);
            }
            for m in &report.members {
                let place = m.file.clone().or_else(|| m.url.clone()).unwrap_or_default();
                println!("{}", say!("LumaLink.Modpack.Member", id = m.id, version = m.version, place = place));
            }
            return Ok(if report.passed() { ExitCode::SUCCESS } else { ExitCode::from(1) });
        }
        let (entries, damaged) = match jobs::list_luma(Path::new(what))? {
            LumaList::Entries { entries, damaged } => (entries, damaged),
            // Not readable as a .luma: the validator's own words say why.
            LumaList::Unreadable(report) => {
                print_report(&report);
                return Ok(ExitCode::from(1));
            }
        };
        let (stored, deflate) = (say!("LumaLink.Method.Stored"), say!("LumaLink.Method.Deflate"));
        let width = stored.chars().count().max(deflate.chars().count());
        for e in entries {
            println!("{:>12} {:>12} {:<width$} {}", e.unpacked, e.packed, if e.stored { &stored } else { &deflate }, e.name);
        }
        // Every entry's data was read and checked (L100 to L107); a damaged one is named and the list is refused.
        if !damaged.is_empty() {
            damaged.iter().for_each(print_finding);
            return Ok(ExitCode::from(1));
        }
        return Ok(ExitCode::SUCCESS);
    };
    match what {
        "tables" => {
            for t in inspect::list_tables(game, filter, &column_names(self_description, game)?)? {
                let columns: Vec<String> = t.columns.iter().map(|(n, k)| format!("{n}:{k}")).collect();
                println!("{}", say!("LumaLink.List.Table", path = t.path, rows = t.rows, columns = columns.join(", ")));
            }
        }
        "models" => {
            for m in inspect::list_models(game, filter)? {
                inspect::model_lines(&m, filter.is_some()).iter().for_each(|line| println!("{line}"));
            }
        }
        "sounds" => {
            for name in inspect::list_sounds(game, filter)? {
                println!("{name}");
            }
        }
        "messages" => {
            for (id, text, _) in inspect::list_messages(game, filter.unwrap_or("UsEnglish"))? {
                println!("{id}\t{text}");
            }
        }
        "files" => {
            for (path, size) in inspect::list_files(game, filter.unwrap_or(""))? {
                println!("{size:>12} {path}");
            }
        }
        other => bail!(say!("LumaLink.ListKinds", value = other)),
    }
    Ok(ExitCode::SUCCESS)
}

/// What `list` lists in the game.
const LIST_KINDS: [&str; 5] = ["tables", "models", "messages", "sounds", "files"];

fn extract(from: &str, names: &[String], output: &Path, game: Option<&Path>, self_description: Option<&Path>) -> Result<ExitCode> {
    // A path in the game, with no game named (not a .luma, nor a file here): the installed one's.
    let found;
    let game = match game {
        None if !from.to_ascii_lowercase().ends_with(".luma") && !Path::new(from).is_file() => {
            found = installed_pak()?;
            Some(found.as_path())
        }
        other => other,
    };
    if let Some(game) = game {
        if !names.is_empty() {
            bail!(say!("LumaLink.OneGamePath"));
        }
        let count = inspect::extract(game, from, output, &column_names(self_description, game)?)?;
        println!("{}", say!("LumaLink.Extracted", folder = output.display(), count = count));
        return Ok(ExitCode::SUCCESS);
    }
    match jobs::extract_luma(Path::new(from), names, output)? {
        Ok(written) => {
            println!("{}", say!("LumaLink.Extracted", folder = output.display(), count = written.len()));
            Ok(ExitCode::SUCCESS)
        }
        Err(container) => {
            container.iter().for_each(print_finding);
            println!("{}", say!("LumaLink.NotExtracted"));
            Ok(ExitCode::from(1))
        }
    }
}

fn format(paths: &[PathBuf], check: bool) -> Result<ExitCode> {
    let files = jobs::format(paths, check)?;
    let mut off = 0usize;
    for (file, changed) in &files {
        if *changed {
            off += 1;
            if check {
                println!("{}", say!("LumaLink.Format.Off", path = file.display()));
            } else {
                println!("{}", say!("LumaLink.Format.Done", path = file.display()));
            }
        }
    }
    println!("{}", say!("LumaLink.Format.Count", files = files.len(), changed = off));
    Ok(if check && off > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS })
}

/// `lumalink services`: what the SDK's services give scripts, a line a part, tab separated, for the services' pages
/// (they generate from the headers and read whether each function is a script's from here). A header whose face
/// cannot be read is said as `build` says it.
fn services(sdk: Option<PathBuf>, unreachable: bool, forms: bool) -> Result<ExitCode> {
    let names = session().names();
    let Some(sdk) = sdk_folder(sdk, names.as_deref()) else {
        // No game is installed and no target has an SDK: say so, and the ways to give one.
        match names {
            Some(n) => bail!(say!("LumaLink.Build.NoSdk", folder = n.join("sdk").display())),
            None => bail!(say!("LumaLink.Services.NoSdk")),
        }
    };
    if !sdk.join("luma.h").is_file() {
        bail!(say!("LumaLink.Build.NoSdk", folder = sdk.display()));
    }
    let (services, unread) = lumalink_core::build::services_of_sdk(&sdk);
    for e in &unread {
        eprintln!("{}", say!("LumaLink.Build.ServiceUnread", why = e));
    }
    if forms {
        for (service, function, form, wait) in lumascript::check::service_forms(&services) {
            println!("form	{service}	{function}	{}", form.as_deref().unwrap_or("-"));
            if let Some(wait) = wait {
                println!("wait	{service}	{function}	{wait}");
            }
        }
    } else {
        for (kind, name, reach) in services.reach() {
            if !(unreachable && reach == "script") {
                println!("{kind}	{name}	{reach}");
            }
        }
    }
    Ok(if unread.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// `lumalink target`: `list` each target with its SDK, its game files and the installed Nebula against it; `use` one;
/// `add` a target's SDK; `sync` the installed Nebula's own.
fn target(action: &str, value: Option<&str>, asked: bool) -> Result<ExitCode> {
    use lumalink_core::installed::GameLink;
    use lumalink_core::targets::{self, Origin, Session};
    match (action, value) {
        ("use", Some(name)) => {
            let t = targets::use_target(name)?;
            println!("{}", say!("LumaLink.Target.Chosen", name = t.name(), id = t.id()));
            Ok(ExitCode::SUCCESS)
        }
        ("add", Some(from)) => {
            let t = targets::add(Path::new(from))?;
            println!("{}", say!("LumaLink.Target.Added", name = t.name(), id = t.id(), folder = t.folder.as_deref().unwrap_or(Path::new("")).display()));
            let toolkit = match t.folder.as_deref().and_then(lumalink_core::dev::toolkit) {
                Some(file) => say!("LumaLink.Target.Toolkit", file = file.file_name().unwrap_or_default().to_string_lossy()),
                None => say!("LumaLink.Target.Toolkit.None"),
            };
            println!("{toolkit}");
            Ok(ExitCode::SUCCESS)
        }
        ("sync", None) => {
            let t = targets::sync()?;
            println!("{}", say!("LumaLink.Target.Synced", name = t.name(), id = t.id(), folder = t.folder.as_deref().unwrap_or(Path::new("")).display()));
            Ok(ExitCode::SUCCESS)
        }
        ("use" | "add", None) => bail!(say!("LumaLink.Target.NeedsValue", action = action)),
        (_, Some(_)) => bail!(say!("LumaLink.Target.NoValue")),
        _ => {
            let chosen = session().target.id().to_string();
            let found = lumalink_core::installed::Installed::find();
            for t in targets::all() {
                let mark = if t.id() == chosen { "*" } else { " " };
                println!("{mark} {}", say!("LumaLink.Target.Entry", name = t.name(), id = t.id(), nebula = t.manifest.nebula));
                let sdk = match (t.origin, &t.folder) {
                    (Origin::Own, _) | (_, None) => say!("LumaLink.Target.Sdk.None"),
                    (Origin::Bundled, Some(f)) => say!("LumaLink.Target.Sdk.Bundled", folder = f.display()),
                    (Origin::Added, Some(f)) => say!("LumaLink.Target.Sdk.Added", folder = f.display()),
                };
                println!("    {sdk}");
                if let Some(folder) = &t.folder {
                    let toolkit = match lumalink_core::dev::toolkit(folder) {
                        Some(file) => say!("LumaLink.Target.Toolkit", file = file.file_name().unwrap_or_default().to_string_lossy()),
                        None => say!("LumaLink.Target.Toolkit.None"),
                    };
                    println!("    {toolkit}");
                }
                let s = Session::of(t.clone(), found.clone());
                let game = match (&s.link, t.imported_game()) {
                    (GameLink::Ready { installed, .. }, _) => say!("LumaLink.Target.Game.Installed", path = installed.pak.display()),
                    (_, Some(pak)) => say!("LumaLink.Target.Game.Imported", path = pak.display()),
                    _ => say!("LumaLink.Target.Game.None"),
                };
                println!("    {game}");
                println!("    {}", say!("LumaLink.Target.Nebula", status = s.link.status()));
            }
            if asked {
                println!("{}", say!("LumaLink.Target.AskedOnce"));
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// `lumalink import`: the chosen target's game files prepared from the player's disc (`targets::import_disc`), with
/// its progress on stderr; or removed.
/// A command's failure said and given exit code 1: the refusals of `target` and `import`, which change nothing.
fn refused_as_1(done: Result<ExitCode>) -> Result<ExitCode> {
    done.or_else(|e| {
        eprintln!("lumalink: {e:#}");
        Ok(ExitCode::from(1))
    })
}

fn import(disc: Option<&Path>, remove: bool) -> Result<ExitCode> {
    let target = &session().target;
    if remove {
        let removed = lumalink_core::targets::remove_imported(target)?;
        println!("{}", if removed { say!("LumaLink.Import.Removed", name = target.name()) } else { say!("LumaLink.Import.NoneToRemove", name = target.name()) });
        return Ok(ExitCode::SUCCESS);
    }
    let Some(disc) = disc else { return Ok(ExitCode::from(2)) };
    use std::io::{IsTerminal, Write};
    let terminal = std::io::stderr().is_terminal();
    eprintln!("{}", say!("LumaLink.Import.Reading", disc = disc.display(), name = target.name()));
    let mut shown = u64::MAX;
    let mut progress = |done: u64, whole: u64| {
        let percent = (done * 100).checked_div(whole).unwrap_or(0);
        // A terminal sees one line that counts up; a log, a line every tenth.
        if percent != shown && (terminal || percent.is_multiple_of(10)) {
            shown = percent;
            let line = say!("LumaLink.Import.Progress", percent = percent);
            if terminal {
                eprint!("\r{line}");
                let _ = std::io::stderr().flush();
            } else {
                eprintln!("{line}");
            }
        }
        true
    };
    let imported = lumalink_core::targets::import_disc(target, disc, &mut progress);
    if terminal {
        eprintln!();
    }
    let imported = imported?;
    println!("{}", say!("LumaLink.Import.Done", name = target.name(), path = imported.pak.display(), game = imported.game_id));
    Ok(ExitCode::SUCCESS)
}

fn explain(code: &str) -> Result<ExitCode> {
    let (number, level, template) = jobs::explain(code)?;
    let kind = if level == Level::Error { say!("LumaLink.Explain.Error") } else { say!("LumaLink.Explain.Note") };
    println!("L{number} ({kind})\n{template}");
    Ok(ExitCode::SUCCESS)
}

fn verify(luma: &Path, source: &Path) -> Result<ExitCode> {
    match jobs::verify(luma, source)? {
        Ok(bytes) => {
            println!("{}", say!("LumaLink.Verify.Same", luma = luma.display(), folder = source.display(), bytes = bytes));
            Ok(ExitCode::SUCCESS)
        }
        Err(differences) => {
            for d in differences {
                match d {
                    Difference::OnlyInLuma(entry) => println!("{}", say!("LumaLink.Verify.OnlyIn", place = luma.display(), entry = entry)),
                    Difference::OnlyInFolder(entry) => println!("{}", say!("LumaLink.Verify.OnlyIn", place = source.display(), entry = entry)),
                    Difference::Differs(entry) => println!("{}", say!("LumaLink.Verify.Differs", entry = entry)),
                }
            }
            println!("{}", say!("LumaLink.Verify.Not", luma = luma.display(), folder = source.display()));
            Ok(ExitCode::from(1))
        }
    }
}
