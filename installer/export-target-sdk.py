# SPDX-FileCopyrightText: 2026 keepvaibin
# SPDX-License-Identifier: GPL-3.0-only
"""Makes a Nebula release's mod SDK: the game target LumaLink checks, builds and packs mods against with no Nebula
installed (docs/modding/reference/lumalink-commands/target.md). It holds the game's self-description and LumaKit's
source, and none of the game: no program, game module, shader, renderer file or game files.

    python installer/export-target-sdk.py --names <self-description> [--nebula <tree>] [--lumakit <file>]
                                          [--toolkit <file>] [--folder <dir>] [--zip <file>]

--names  the game's self-description: an installed Nebula's versions/<version>/luma, or the build folder Nebula's
         installer/build-native-setup.ps1 takes as -Names (luma/ with the function rows, luma_types/ with the type
         description, the placement facts).
--nebula the Nebula tree of that release (default: nebula/ beside this repository's crates): its SDK headers
         (native/include/luma*), store version (runtime/include/galaxy/store_version.inc), LUMA_API (luma.h), release
         (CMakeLists.txt) and the LumaKit it ships (installer/lumakit/lumakit.luma).
--lumakit the built LumaKit to ship instead of the Nebula tree's. Its version must be the one of this repository's
         lumakit/ source, which the SDK carries beside it.
--toolkit the dev toolkit (a .luma) that Dev Mode starts with the mod being made (lumalink run, the window's Play),
         put in the SDK's dev-toolkit folder. It must be a library of LumaKit's, with no game files.
--folder writes the SDK as a folder (targets/<id> in LumaLink's Setup payload).
--zip    writes it as a .zip with one folder in it (default, with no --folder: Nebula-<release>-ModSDK.zip here), the
         file `lumalink target add` and the window's Add a target SDK take.

The SDK is laid out as an installed Nebula's version folder is, so LumaLink reads it the same way:

    <id>/target.json      schema 2 (CONTRACT-M1-M2 2.1): id, display_name, the Nebula releases it is for, the first of
                          them, the release it was made from, the store's form and additions, the LumaCore line,
                          LumaKit's version, and where the self-description and headers are
    <id>/luma/            the self-description, with sdk/ (luma*.h) and mods/ (lumakit.luma)
    <id>/lumakit/         LumaKit's source, from this repository
    <id>/dev-toolkit/     the dev toolkit, when --toolkit gives one
"""

import argparse
import json
import os
import re
import shutil
import sys
import tempfile
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
# What is the game and never in an SDK: the payload check's rule (installer/payload.py).
sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.dont_write_bytecode = True
from payload import game_files_in  # noqa: E402

SELF_FILES = ["luma_types.json", "luma_functions.json", "luma_numbers.json", "smg_game.luma-placement.json",
              "smg_game.luma-self.json"]


def fail(why):
    sys.exit(f"export-target-sdk: {why}")


def release_of(nebula: Path) -> str:
    text = (nebula / "CMakeLists.txt").read_text(encoding="utf-8")
    found = re.search(r"project\(Nebula VERSION (\d+\.\d+\.\d+)", text)
    if not found:
        fail(f"{nebula / 'CMakeLists.txt'} names no Nebula release")
    return found.group(1)


def store_version_of(nebula: Path) -> int:
    text = (nebula / "runtime/include/galaxy/store_version.inc").read_text(encoding="utf-8")
    numbers = re.findall(r"^\s*(\d+)u?\s*$", text, re.M)
    if len(numbers) != 1:
        fail("store_version.inc does not hold one number")
    return int(numbers[0])


def store_minor_of(nebula: Path) -> int:
    path = nebula / "runtime/include/galaxy/store_minor.inc"
    if not path.is_file():
        return 0
    numbers = re.findall(r"^\s*(\d+)u?\s*$", path.read_text(encoding="utf-8"), re.M)
    if len(numbers) != 1:
        fail("store_minor.inc does not hold one number")
    return int(numbers[0])


def lumacore_api_of(services: Path, api: int) -> str:
    """`<api>.<the highest minor of a service of that major>` (luma-validate target::lumacore_api)."""
    rows = json.loads(services.read_text(encoding="utf-8")).get("services", [])
    minors = [int(r["minor"]) for r in rows if int(r.get("major", 0)) == api]
    return f"{api}.{max(minors, default=0)}"


def source_only(folder, names):
    """What copytree leaves out of LumaKit's source: under its code/, everything but the kit schemas (lumakit.kit), so
    no library an earlier build left ships."""
    if Path(folder).name == "code" and Path(folder).parent.name == "lumakit":
        return [n for n in names if n != "lumakit.kit"]
    return []


def lumakit_version_of(luma_file: Path):
    """The version in lumakit.luma's own luma.json, or None when it has none."""
    try:
        with zipfile.ZipFile(luma_file) as z:
            return json.loads(z.read("luma.json").decode("utf-8")).get("version")
    except (OSError, KeyError, ValueError, zipfile.BadZipFile):
        return None


def toolkit_needs(luma_file: Path):
    """The ids a .luma's luma.json needs, or None when it is no .luma with a luma.json that reads."""
    try:
        with zipfile.ZipFile(luma_file) as z:
            manifest = json.loads(z.read("luma.json").decode("utf-8"))
        return [n.get("id") for n in manifest.get("needs", []) if isinstance(n, dict)]
    except (OSError, KeyError, ValueError, zipfile.BadZipFile, AttributeError):
        return None


def target_text(manifest: dict) -> str:
    """target.json as Nebula writes it (luma-validate target_json): two spaces, store_schema on one line, LF."""
    lines = []
    for key, value in manifest.items():
        if key == "store_schema":
            text = '{ "major": %d, "minor": %d }' % (value["major"], value["minor"])
        else:
            text = json.dumps(value, ensure_ascii=False)
        lines.append(f'  "{key}": {text}')
    return "{\n" + ",\n".join(lines) + "\n}\n"


def luma_api_of(nebula: Path) -> int:
    text = (nebula / "native/include/luma.h").read_text(encoding="utf-8")
    found = re.search(r"#define LUMA_API (\d+)u", text)
    if not found:
        fail("luma.h defines no LUMA_API")
    return int(found.group(1))


def self_description_file(name: str) -> bool:
    """A file of the self-description an SDK keeps (targets.rs, is_target_file; payload.py checks it): the function
    rows and the JSON descriptions. The game's build inputs beside the rows (sources and their side files) stay out."""
    return name.lower().endswith((".rows", ".json"))


def rows_and_descriptions(folder, names):
    """copytree's ignore: every file that is not one of the self-description's."""
    return [n for n in names if not os.path.isdir(os.path.join(folder, n)) and not self_description_file(n)]


def copy_self_description(names: Path, luma: Path):
    """The self-description in the installed layout: as is from an install, else laid out as build-native-setup.ps1
    lays out a build's. Only its rows and JSON files: the headers and LumaKit are the SDK's own."""
    if (names / "luma_types.json").is_file():
        skip = shutil.ignore_patterns("sdk", "mods")
        shutil.copytree(names, luma, ignore=lambda d, n: sorted(set(skip(d, n)) | set(rows_and_descriptions(d, n))))
        return
    if not (names / "luma_types" / "luma_types.json").is_file():
        fail(f"{names} is no self-description: it has neither luma_types.json nor luma_types/luma_types.json")
    shutil.copytree(names / "luma", luma, ignore=rows_and_descriptions)
    for name in SELF_FILES:
        source = names / "luma_types" / name if name.startswith("luma_") else names / name
        shutil.copy2(source, luma / name)
    services = names / "luma_types" / "luma_services.json"
    if services.is_file():
        shutil.copy2(services, luma / "luma_services.json")


def export(names: Path, nebula: Path, out: Path, kit: Path | None = None, toolkit: Path | None = None) -> dict:
    release = release_of(nebula)
    major, minor, _ = (int(p) for p in release.split("."))
    luma = out / "luma"
    copy_self_description(names, luma)
    # An install's own target.json is the install's; the SDK's is written below.
    (luma / "target.json").unlink(missing_ok=True)
    for name in SELF_FILES + ["luma_services.json"]:
        if not (luma / name).is_file():
            fail(f"the self-description has no {name}")
    if not any(luma.rglob("*.rows")):
        fail("the self-description has no function rows")
    sdk = luma / "sdk"
    sdk.mkdir()
    headers = sorted(p for p in (nebula / "native/include").iterdir() if p.is_file() and p.name.startswith("luma"))
    if not any(h.name == "luma.h" for h in headers):
        fail("native/include has no luma.h")
    for header in headers:
        shutil.copy2(header, sdk / header.name)
    mods = luma / "mods"
    mods.mkdir()
    shutil.copy2(kit or nebula / "installer/lumakit/lumakit.luma", mods / "lumakit.luma")
    shutil.copytree(REPO / "lumakit", out / "lumakit", ignore=source_only)
    built = lumakit_version_of(mods / "lumakit.luma")
    source = json.loads((out / "lumakit" / "luma.json").read_text(encoding="utf-8")).get("version")
    if built != source:
        fail(f"the LumaKit to ship is {built}, its source beside it {source}: give the built one with --lumakit")
    if toolkit:
        needs = toolkit_needs(toolkit)
        if needs is None:
            fail(f"{toolkit} is no mod: it has no luma.json that reads")
        if "lumakit" not in needs:
            fail(f"{toolkit} does not need lumakit: the dev toolkit is made with LumaKit")
        (out / "dev-toolkit").mkdir()
        shutil.copy2(toolkit, out / "dev-toolkit" / toolkit.name)
    api = luma_api_of(nebula)
    # Keys in the contract's order (CONTRACT-M1-M2 2.1); the self-description and headers in luma/, and what the game
    # serves beside them when the self-description came with it (an install's capabilities.json).
    manifest = {
        "schema": 2,
        "id": f"nebula-{major}.{minor}",
        "display_name": f"Nebula {major}.{minor}",
        "nebula_range": f">={major}.0.0 <{major + 1}.0.0",
        "min_nebula": f"{major}.0.0",
        "bundled_nebula": release,
        "store_schema": {"major": store_version_of(nebula), "minor": store_minor_of(nebula)},
        "lumacore_api": lumacore_api_of(luma / "luma_services.json", api),
        "lumakit_version": lumakit_version_of(mods / "lumakit.luma"),
        "sdk_dir": "luma/sdk",
        "names_dir": "luma",
        "capabilities_file": "luma/capabilities.json" if (luma / "capabilities.json").is_file() else None,
    }
    (out / "target.json").write_text(target_text(manifest), encoding="utf-8", newline="\n")
    game = game_files_in(out)
    if game:
        fail(f"a part of the game is in the SDK: {game[0]}")
    links = [p for p in out.rglob("*") if p.is_symlink()]
    if links:
        fail(f"a link is in the SDK: {links[0]}")
    return manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--names", type=Path, required=True)
    parser.add_argument("--nebula", type=Path, default=REPO / "nebula")
    parser.add_argument("--lumakit", type=Path)
    parser.add_argument("--toolkit", type=Path)
    parser.add_argument("--folder", type=Path)
    parser.add_argument("--zip", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        staged = Path(work) / "sdk"
        manifest = export(args.names.resolve(), args.nebula.resolve(), staged, args.lumakit and args.lumakit.resolve(),
                          args.toolkit and args.toolkit.resolve())
        zip_path = args.zip or (None if args.folder else Path(f"Nebula-{manifest['min_nebula']}-ModSDK.zip"))
        if args.folder:
            if args.folder.exists():
                shutil.rmtree(args.folder)
            shutil.copytree(staged, args.folder)
            print(f"{manifest['display_name']} ({manifest['id']}): {args.folder}")
        if zip_path:
            part = zip_path.with_name(zip_path.name + ".part")
            with zipfile.ZipFile(part, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
                for path in sorted(staged.rglob("*")):
                    if path.is_file():
                        z.write(path, f"{manifest['id']}/{path.relative_to(staged).as_posix()}")
            part.replace(zip_path)
            print(f"{manifest['display_name']} ({manifest['id']}): {zip_path} ({zip_path.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
