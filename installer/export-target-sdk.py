"""Makes a Nebula release's mod SDK: the game target LumaLink checks, builds and packs mods against with no Nebula
installed (docs/modding/reference/lumalink-commands/target.md). It holds the game's self-description and LumaKit's
source, and none of the game: no program, game module, shader, renderer file or game files.

    python installer/export-target-sdk.py --names <self-description> [--nebula <tree>] [--folder <dir>] [--zip <file>]

--names  the game's self-description: an installed Nebula's versions/<version>/luma, or the build folder Nebula's
         installer/build-native-setup.ps1 takes as -Names (luma/ with the function rows, luma_types/ with the type
         description, the placement facts).
--nebula the Nebula tree of that release (default: nebula/ beside this repository's crates): its SDK headers
         (native/include/luma*), store version (runtime/include/galaxy/store_version.inc), LUMA_API (luma.h), release
         (CMakeLists.txt) and the LumaKit it ships (installer/lumakit/lumakit.luma).
--folder writes the SDK as a folder (targets/<id> in LumaLink's Setup payload).
--zip    writes it as a .zip with one folder in it (default, with no --folder: Nebula-<release>-ModSDK.zip here), the
         file `lumalink target add` and the window's Add a target SDK take.

The SDK is laid out as an installed Nebula's version folder is, so LumaLink reads it the same way:

    <id>/target.json      id, name, the Nebula releases it is for, the first of them, store version, LUMA_API
    <id>/luma/            the self-description, with sdk/ (luma*.h) and mods/ (lumakit.luma)
    <id>/lumakit/         LumaKit's source, from this repository
"""

import argparse
import json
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


def luma_api_of(nebula: Path) -> int:
    text = (nebula / "native/include/luma.h").read_text(encoding="utf-8")
    found = re.search(r"#define LUMA_API (\d+)u", text)
    if not found:
        fail("luma.h defines no LUMA_API")
    return int(found.group(1))


def copy_self_description(names: Path, luma: Path):
    """The self-description in the installed layout: as is from an install, else laid out as build-native-setup.ps1
    lays out a build's."""
    if (names / "luma_types.json").is_file():
        shutil.copytree(names, luma, ignore=shutil.ignore_patterns("sdk", "mods"))
        return
    if not (names / "luma_types" / "luma_types.json").is_file():
        fail(f"{names} is no self-description: it has neither luma_types.json nor luma_types/luma_types.json")
    shutil.copytree(names / "luma", luma)
    for name in SELF_FILES:
        source = names / "luma_types" / name if name.startswith("luma_") else names / name
        shutil.copy2(source, luma / name)
    services = names / "luma_types" / "luma_services.json"
    if services.is_file():
        shutil.copy2(services, luma / "luma_services.json")


def export(names: Path, nebula: Path, out: Path) -> dict:
    release = release_of(nebula)
    major, minor, _ = (int(p) for p in release.split("."))
    manifest = {
        "id": f"nebula-{major}.{minor}",
        "name": f"Nebula {major}.{minor}",
        "nebula": f">={major}.{minor}.0 <{major + 1}.0.0",
        "min_nebula": release,
        "store_version": store_version_of(nebula),
        "luma_api": luma_api_of(nebula),
    }
    luma = out / "luma"
    copy_self_description(names, luma)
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
    shutil.copy2(nebula / "installer/lumakit/lumakit.luma", mods / "lumakit.luma")
    shutil.copytree(REPO / "lumakit", out / "lumakit")
    (out / "target.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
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
    parser.add_argument("--folder", type=Path)
    parser.add_argument("--zip", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        staged = Path(work) / "sdk"
        manifest = export(args.names.resolve(), args.nebula.resolve(), staged)
        zip_path = args.zip or (None if args.folder else Path(f"Nebula-{manifest['min_nebula']}-ModSDK.zip"))
        if args.folder:
            if args.folder.exists():
                shutil.rmtree(args.folder)
            shutil.copytree(staged, args.folder)
            print(f"{manifest['name']} ({manifest['id']}): {args.folder}")
        if zip_path:
            part = zip_path.with_name(zip_path.name + ".part")
            with zipfile.ZipFile(part, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
                for path in sorted(staged.rglob("*")):
                    if path.is_file():
                        z.write(path, f"{manifest['id']}/{path.relative_to(staged).as_posix()}")
            part.replace(zip_path)
            print(f"{manifest['name']} ({manifest['id']}): {zip_path} ({zip_path.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
