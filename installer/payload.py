# SPDX-FileCopyrightText: 2026 keepvaibin
# SPDX-License-Identifier: GPL-3.0-only
"""The game target in LumaLink's Setup payload, and the check that the payload holds none of the game.

    python installer/payload.py stage-target <sdk .zip or folder> <payload folder>
    python installer/payload.py check <payload folder>

stage-target puts a target SDK (installer/export-target-sdk.py) in the payload as targets/<id>/, where LumaLink finds
the targets that come with it (crates/lumalink-core/src/targets.rs, bundled_folder). The SDK must be of the Nebula
tree LumaLink is built from (nebula/, at nebula.commit): its release, store version and LUMA_API. check refuses a payload with no
target, or with any part of the game in it: a program or game module of Nebula's, a shader, game files, a packaged
game. LumaLink ships the target SDK and never the game.
"""

import json
import re
import shutil
import sys
import tempfile
import zipfile
from pathlib import Path

# The game's programs and game module, by name (crates/lumalink-core/src/targets.rs, is_game_file).
GAME_STEMS = {"nebula", "nebulad11", "nebulavk", "smg_game", "smg_game_plain", "libsmg_game", "libsmg_game_plain",
              "nebula-import", "nebula_import", "libnebula_import"}
PROGRAM_ENDINGS = {"", "exe", "dll", "so", "dylib", "pdb"}
GAME_SUFFIXES = (".pak", ".cso", ".dxil", ".spv", ".metallib", ".apk", ".ipa", ".appimage")
FIELDS = {"id": str, "name": str, "nebula": str, "min_nebula": str, "store_version": int, "luma_api": int}
# Schema 2 (crates/lumalink-core/src/targets.rs, SCHEMA): what export-target-sdk.py writes now.
FIELDS_2 = {"schema": int, "id": str, "display_name": str, "nebula_range": str, "min_nebula": str, "bundled_nebula": str,
            "store_schema": dict, "lumacore_api": str, "lumakit_version": (str, type(None)), "sdk_dir": str,
            "names_dir": str, "capabilities_file": (str, type(None))}


def fail(why):
    sys.exit(f"payload.py: {why}")


def is_game_file(path: Path) -> bool:
    """The game's programs and game module by name, as a program or library (smg_game.luma-self.json is the
    self-description's), its shaders, game files and packaged game."""
    name = path.name.lower()
    stem, _, rest = name.partition(".")
    program = rest in PROGRAM_ENDINGS or rest.startswith("so.")
    return (stem in GAME_STEMS and program) or name.endswith(GAME_SUFFIXES)


def game_files_in(folder: Path) -> list:
    return sorted(p for p in folder.rglob("*") if p.is_file() and is_game_file(p))


def read_manifest(folder: Path) -> dict:
    """The target's id, name, min_nebula, store_version, luma_api and names_dir, from either form of target.json, as
    targets.rs reads them."""
    try:
        manifest = json.loads((folder / "target.json").read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        fail(f"{folder / 'target.json'} does not read: {e}")
    if not isinstance(manifest, dict):
        fail(f"{folder / 'target.json'} is not a target's")
    fields = FIELDS_2 if "schema" in manifest else FIELDS
    if set(manifest) != set(fields) or any(not isinstance(manifest[k], t) or isinstance(manifest[k], bool) for k, t in fields.items()):
        fail(f"{folder / 'target.json'} is not a target's: it holds {sorted(manifest)}")
    if fields is FIELDS:
        return dict(manifest, names_dir="luma")
    if manifest["schema"] != 2:
        fail(f"{folder / 'target.json'} is schema {manifest['schema']}; this LumaLink reads 2")
    api = manifest["lumacore_api"].split(".")
    store = manifest["store_schema"]
    if len(api) != 2 or not all(x.isdigit() for x in api) or not isinstance(store.get("major"), int):
        fail(f"{folder / 'target.json'} is not a target's: lumacore_api {manifest['lumacore_api']!r}, store_schema {store}")
    names = Path(manifest["names_dir"])
    if names.is_absolute() or ".." in names.parts:
        fail(f"{folder / 'target.json'} names a folder outside it: {manifest['names_dir']}")
    return {"id": manifest["id"], "name": manifest["display_name"], "min_nebula": manifest["min_nebula"],
            "store_version": store["major"], "luma_api": int(api[0]), "names_dir": manifest["names_dir"]}


NEBULA = Path(__file__).resolve().parent.parent / "nebula"


def of_the_tree(manifest: dict, nebula: Path):
    """The SDK against the Nebula tree LumaLink is built from: the same release, store version and LUMA_API."""
    def found(file, pattern):
        hit = re.search(pattern, (nebula / file).read_text(encoding="utf-8"), re.M)
        if not hit:
            fail(f"{nebula / file} does not say it")
        return hit.group(1)
    tree = {
        "min_nebula": found("CMakeLists.txt", r"project\(Nebula VERSION (\d+\.\d+\.\d+)"),
        "store_version": int(found("runtime/include/galaxy/store_version.inc", r"^\s*(\d+)u?\s*$")),
        "luma_api": int(found("native/include/luma.h", r"#define LUMA_API (\d+)u")),
    }
    for key, value in tree.items():
        if manifest[key] != value:
            fail(f"the SDK's {key} is {manifest[key]}, and the Nebula tree's is {value}: export the SDK of that release")


def stage_target(sdk: Path, payload: Path):
    with tempfile.TemporaryDirectory() as work:
        if sdk.is_file():
            unpacked = Path(work) / "sdk"
            with zipfile.ZipFile(sdk) as z:
                for entry in z.infolist():
                    # Every entry stays inside the folder it unpacks into.
                    parts = Path(entry.filename).parts
                    if entry.filename.startswith(("/", "\\")) or ".." in parts or (parts and ":" in parts[0]):
                        fail(f"{sdk} names a place outside it: {entry.filename}")
                z.extractall(unpacked)
            inner = [p for p in unpacked.iterdir()]
            sdk = inner[0] if len(inner) == 1 and inner[0].is_dir() and not (unpacked / "target.json").is_file() else unpacked
        manifest = read_manifest(sdk)
        of_the_tree(manifest, NEBULA)
        names = sdk / manifest["names_dir"]
        if not (names / "sdk" / "luma.h").is_file() or not any(names.rglob("*.rows")):
            fail(f"{sdk} has no self-description: {manifest['names_dir']}/ with its function rows and "
                 f"{manifest['names_dir']}/sdk/luma.h")
        place = payload / "targets" / manifest["id"]
        if place.exists():
            shutil.rmtree(place)
        shutil.copytree(sdk, place, symlinks=True)
        print(f"{manifest['name']} ({manifest['id']}, store {manifest['store_version']}, LUMA_API {manifest['luma_api']}): {place}")


def target_file(relative: Path) -> bool:
    """A file a target's self-description folder may hold (targets.rs, is_target_file): rows, JSON descriptions,
    bundled mods, and the SDK headers under sdk/."""
    return relative.parts[:1] == ("sdk",) or relative.name.lower().endswith((".rows", ".json", ".luma"))


def check(payload: Path):
    targets = sorted(p for p in (payload / "targets").glob("*/target.json")) if (payload / "targets").is_dir() else []
    if not targets:
        fail(f"{payload} has no target: give the target SDK (installer/export-target-sdk.py)")
    for t in targets:
        manifest = read_manifest(t.parent)
        if manifest["id"] != t.parent.name:
            fail(f"{t} names {manifest['id']}, in a folder named {t.parent.name}")
        names = t.parent / manifest["names_dir"]
        stray = sorted(p.relative_to(names) for p in names.rglob("*") if p.is_file() and not target_file(p.relative_to(names)))
        if stray:
            fail(f"{names} holds {len(stray)} files that are no part of a target, such as {stray[0]}: "
                 "export the SDK again (installer/export-target-sdk.py keeps the rows and descriptions only)")
    game = game_files_in(payload)
    if game:
        fail("the payload holds the game: " + ", ".join(str(p.relative_to(payload)) for p in game))
    links = [p for p in payload.rglob("*") if p.is_symlink()]
    if links:
        fail(f"the payload holds a link: {links[0].relative_to(payload)}")
    files = sum(1 for p in payload.rglob("*") if p.is_file())
    print(f"payload: {files} files, targets {', '.join(t.parent.name for t in targets)}, none of the game")


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "stage-target":
        stage_target(Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve())
    elif len(sys.argv) == 3 and sys.argv[1] == "check":
        check(Path(sys.argv[2]).resolve())
    else:
        sys.exit(__doc__.split("\n\n")[1])


if __name__ == "__main__":
    main()
