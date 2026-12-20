"""Build a release for the installer: the archive, its install steps, and the
manifest the release server (distribution/worker) serves.

    python tools/package_release.py <version> [--aircraft <installed aircraft>] [--notes "..."] [--patch-from <version>]

A base release is the installed aircraft exactly as it is. A patch release
(--patch-from) holds only the files that changed or appeared since that
version, plus the list of files that went away; its manifest carries the
whole chain from the base, so the installer can build any install from it.

Run after `tools/install.sh` has built and installed everything into the
aircraft folder. The archive holds the whole converted aircraft (the
plugin, FlyByWire's instruments, the converted model and panel) and
install.json, the steps the installer runs. The liveries are their own
release (distribution/publish_liveries.sh) for the installer's Liveries page.

Never in it: SASL's own files (proprietary; the installer downloads SASL
from 1-sim, and only our generated module goes in the release), Laminar's
.acf and airfoils (the installer builds the .acf from the user's own A330 and
the release carries only *.acfpatch), the FCU font (downloaded from
FlyByWire's repository), and FTSiM+'s A380RR_Sp sound pack's banks and .snd
(installed from FTSiM+'s own demo download; the release carries our .sndpatch).

Output: dist/<version>/ with the archive parts, converter.zip and
manifest.json, published to GitHub Releases by distribution/publish.sh.
"""

import argparse
import importlib.util
import subprocess
import hashlib
import json
import os
import re
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_AIRCRAFT = Path(r"D:\Steam Games\steamapps\common\X-Plane 12\Aircraft\A380 for X-Plane 12")
AIRCRAFT_IN_XPLANE = "Aircraft/A380 for X-Plane 12"
REPO = "Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380"

# What the installer runs, in order: an updater from before the chain hands
# the whole job to the installer in the archive (the installer itself skips
# that step); SASL from the user's own archive (proprietary, never in the
# release); then the whole aircraft over it (which brings the generated SASL
# module into plugins/sasl/data/modules).
INSTALLER_IN_ARCHIVE = "FlyByWire-A380X-XP-Installer.exe"
TAKEOVER = {"kind": "run", "program": INSTALLER_IN_ARCHIVE, "args": ["--takeover", "{xplane}"]}
DEFAULT_INSTALLER = Path(r"E:\A380\fbw-build\target\x86_64-pc-windows-msvc\release\a380x-xp-engine.exe")
LAMINAR_A330 = "Aircraft/Laminar Research/Airbus A330-300"
# The A330's own airfoils, which the wing no longer uses: left out of the package
# and no longer fetched from the user's X-Plane, since the SC(2) sections ship with us.
AIRFOILS = ["Airbus Root (high subsonic).afl", "Airbus Mid (high subsonic).afl", "Airbus Tip (high subsonic).afl"]
SHIPPED_ACFS = ["A380.acf"]
FCU_FONT = "html_ui/Fonts/fbw-a380x/A380X_FCU.ttf"
FCU_FONT_URL = (
    "https://raw.githubusercontent.com/flybywiresim/aircraft/607e0612d63e81ac7a4942cdb1b6f181c73cab60/"
    "fbw-a380x/src/base/flybywire-aircraft-a380-842/html_ui/Fonts/fbw-a380x/A380X_FCU.ttf"
)
FCU_FONT_SHA256 = "fab287f184145206289a04085758e1a6f19c8330b89649ba7fc59f072c049490"
FBW_SOUND_DIR = "plugins/fbw_a380_systems/sound"
FBW_SOUND_URL = (
    "https://raw.githubusercontent.com/flybywiresim/aircraft-large-files/01847d956061b90ec13fe99c6668a7d377708bf5/"
    "fbw-a380x/src/base/flybywire-aircraft-a380-842/SimObjects/AirPlanes/FlyByWire_A380X/common/sound/"
)
FBW_SOUNDS = {
    "FBW_A320_NEO_1.PC.PCK": "30d8ef9e80f89476d7541b186cde47e054493ee01090a04bb47e1f516e944060",
    "FBW_A320_NEO_2.PC.PCK": "ece812d8588cc1e02a681aff1f2c361d4eb991088b78abc50e073fbd80486c8f",
    "FBW_A320_NEO_3.PC.pck": "7b9b527ec390189deb5577f7b519b4e0d30173cba9ae84c32b9589d463286a6f",
}
# FlyByWire's own Wwise packages (aurals, callouts, clicks, APU, packs), fetched from their aircraft-large-files repo.
FBW_SOUND_STEPS = [{"kind": "download", "url": FBW_SOUND_URL + name, "sha256": h, "to": f"{FBW_SOUND_DIR}/{name}"} for name, h in FBW_SOUNDS.items()]
SASL_URL = "https://1-sim.com/files/SASL-v3.23.3.zip"
SASL_SHA256 = "f48d71adde3244e091c561ac6f9892b1dead3d98508d779ffb538224a50cceec"
SOUND_PACK_URL = "https://mega.nz/file/a4IUHByK#0a5HymbXbkhJYQfphs9SYyTBduyRgXJI36C3UiRtlJQ"
SND = "fmod/A380.snd"
SND_ALSO: list[str] = []
DEFAULT_SOUND_PACK = Path(os.environ.get("FBW_SOUND_PACK") or Path.home() / "Downloads" / "A380_Sp(RR)(P)(C).zip")
FROM_XPLANE = [
    *[{"kind": "build_acf", "template": f"{LAMINAR_A330}/A330.acf", "patch": acf + "patch", "to": acf} for acf in SHIPPED_ACFS],
    {"kind": "download", "url": FCU_FONT_URL, "sha256": FCU_FONT_SHA256, "to": FCU_FONT},
    *FBW_SOUND_STEPS,
]
INSTALL = {
    "aircraft": AIRCRAFT_IN_XPLANE,
    "steps": [
        TAKEOVER,
        {"kind": "sasl", "to": "plugins/sasl", "url": SASL_URL, "sha256": SASL_SHA256},
        {"kind": "copy", "from": "aircraft", "to": ""},
        *FROM_XPLANE,
    ],
}

# The only files under plugins/sasl that are ours: the module and project
# configuration the converter generates (msfs2xp-aircraft sasl.rs). Everything
# else there is SASL's own (binaries, readmes, example configuration, widget
# fonts, its runtime state).
OURS_IN_SASL = {
    "plugins/sasl/data/modules/main.lua",
    "plugins/sasl/data/modules/configuration/configuration.ini",
}


# Never in the release: SASL's own files, and the two files the installer
# itself writes into every install.
INSTALLER_OWNED = {"fbw_xp_installed_version.txt", "FlyByWire A380X Updater.exe"}

# Components served as their own download, which most releases do not rebuild.
PACK_COMPONENTS = ("textures-1k", "textures-2k", "textures-4k", "textures-8k", "normals-4k", "cockpit-full", "cabin-full")


def carries_packs(files: list) -> bool:
    return any(f.get("component") in PACK_COMPONENTS for f in files)


def packs_from(prev: dict | None, version: str, files: list) -> str:
    """The release a build without pack files of its own should take them from.

    An experimental or dev build patches a stable release and keeps its chain,
    so without this it reaches only as far as its own base and serves whatever
    packs were current then - which is how builds on those channels kept
    handing out the interior packs from before the UV fix (#138).
    """
    if carries_packs(files):
        return version
    if prev is None:
        return ""
    return prev["version"] if carries_packs(prev.get("files", [])) else prev.get("packs_from", "")

# Never in the release either: the converter's own notes, dev pages and test
# fixtures, source maps, logs, backups, and the user's own X-Plane state.
DEV_FILES = {"README.txt", "cockpit_bindings.txt", "xp11_build.json"}
DEV_DIRS = ("Output/", "Documents/Exports/", "html_ui/Pages/VCockpit/Instruments/A380X/IFE/theme/", "html_ui/Pages/VCockpit/Instruments/A380X/EFB/", "plugins/fbw_a380_systems/XPHFBW/")  # the retired companion app, if an old install left it
BACKUP = re.compile(r"\.(before|with|bak|orig|old)\b|\.(map|log|tmp|pdb)$|~$|_prefs\.txt$", re.I)

PATCH_INSTALL = {"aircraft": AIRCRAFT_IN_XPLANE, "steps": [TAKEOVER, {"kind": "copy", "from": "aircraft", "to": ""}, *FROM_XPLANE]}

# X-Plane 11: the .acf comes from the user's own XP11 747-400; XP11's own Boeing airfoils; no XP12 needed.
DEFAULT_AIRCRAFT_XP11 = Path(r"D:\Steam Games\steamapps\common\X-Plane 11\Aircraft\A380 for X-Plane 11")
AIRCRAFT_IN_XPLANE11 = "Aircraft/A380 for X-Plane 11"
LAMINAR_747 = "Aircraft/Laminar Research/Boeing B747-400/747-400.acf"
FROM_XPLANE11 = [
    *[{"kind": "build_acf", "template": LAMINAR_747, "patch": acf + "patch", "to": acf} for acf in SHIPPED_ACFS],
    {"kind": "download", "url": FCU_FONT_URL, "sha256": FCU_FONT_SHA256, "to": FCU_FONT},
    *FBW_SOUND_STEPS,
]
INSTALL11 = {
    "aircraft": AIRCRAFT_IN_XPLANE11,
    "steps": [
        {"kind": "sasl", "to": "plugins/sasl", "url": SASL_URL, "sha256": SASL_SHA256},
        {"kind": "copy", "from": "aircraft", "to": ""},
        *FROM_XPLANE11,
    ],
}
PATCH_INSTALL11 = {"aircraft": AIRCRAFT_IN_XPLANE11, "steps": [{"kind": "copy", "from": "aircraft", "to": ""}, *FROM_XPLANE11]}


def excluded(rel: str) -> bool:
    rel = rel.replace("\\", "/")
    if rel.startswith("plugins/sasl/") and rel not in OURS_IN_SASL:
        return True
    name = rel.rsplit("/", 1)[-1]
    return (
        rel in INSTALLER_OWNED
        or rel in DEV_FILES
        or rel.startswith(DEV_DIRS)
        or BACKUP.search(name) is not None
        or ".acf" in name.lower()
        or (rel.startswith("airfoils/") and name in AIRFOILS)
        or rel == FCU_FONT
        or (rel.startswith("fmod/") and (rel.endswith(".bank") or rel.endswith(".snd") or rel == "fmod/GUIDs.txt"))
        or (rel.startswith("plugins/fbw_a380_systems/sound/") and (rel.lower().endswith(".pck") or "/voices/" in rel))
        or rel.startswith("fmod_sets/")
        or rel.startswith("plugins/fbw_a380_systems/local/")
        or rel == "plugins/fbw_a380_systems/navigraph.ini"
        or rel.startswith("liveries/")
        or "crashfx" in rel.lower()
    )


def tool(name: str):
    spec = importlib.util.spec_from_file_location(name, ROOT / "tools" / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def generated(aircraft: Path, sound_pack: Path, work: Path, xp12_root: Path | None = None) -> tuple[dict[str, bytes], dict]:
    if sha256(aircraft / FCU_FONT) != FCU_FONT_SHA256:
        raise SystemExit(f"{FCU_FONT} no longer matches FlyByWire's copy at {FCU_FONT_URL}; update the URL and hash")
    for name, h in FBW_SOUNDS.items():
        if (aircraft / FBW_SOUND_DIR / name).exists() and sha256(aircraft / FBW_SOUND_DIR / name) != h:
            raise SystemExit(f"{FBW_SOUND_DIR}/{name} no longer matches FlyByWire's copy at {FBW_SOUND_URL}; update the URL and hashes")
    acf_patch, spr, text_patch = tool("acf_patch"), tool("sound_pack_release"), tool("text_patch")
    if xp12_root:
        template, second = aircraft.parent.parent / LAMINAR_747, None
    else:
        template, second = aircraft.parent.parent / LAMINAR_A330 / "A330.acf", None
    out = {f"{acf}patch": acf_patch.make(aircraft / acf, template, second).encode("latin-1") for acf in SHIPPED_ACFS}
    pack = spr.read_pack(sound_pack)
    trimmed, _ = spr.trim_snd((aircraft / SND).read_bytes().decode("latin-1"), pack["GUIDs.txt"].decode("latin-1"))
    work.mkdir(parents=True, exist_ok=True)
    (work / "release.snd").write_bytes(trimmed.encode("latin-1"))
    (work / "A388.snd").write_bytes(pack["A388.snd"])
    out[f"{SND}patch"] = text_patch.make(work / "release.snd", work / "A388.snd").encode("latin-1")
    step = {
        "kind": "sound_pack",
        "url": SOUND_PACK_URL,
        "zip_sha256": sha256(sound_pack),
        "to": "fmod",
        "sha256": {name: hashlib.sha256(data).hexdigest() for name, data in pack.items()},
        "banks": spr.BANKS,
        "copy": ["GUIDs.txt"],
        "renames": spr.bank_renames(),
        "snd_template": "A388.snd",
        "snd_patch": f"{SND}patch",
        "snd_to": SND,
        "snd_also": SND_ALSO,
    }
    return out, step


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


# Each archive part stays under GitHub's 2 GiB limit per release file. Every
# part is a complete zip of its own files; the installer unpacks them all
# into one folder.
PART_LIMIT = 1900 * 1024 * 1024


def files_to_ship(src: Path):
    stored = src / "objects" / "cabin_on"
    stripped = src / "objects" / "cabin_off"
    cabin = {p.name for p in stripped.iterdir()} if stripped.is_dir() else set()
    for dirpath, _, files in os.walk(src):
        for name in sorted(files):
            path = Path(dirpath) / name
            rel = path.relative_to(src).as_posix()
            if excluded(rel):
                continue
            if name in cabin and rel == f"objects/cabin_on/{name}":
                continue
            if name in cabin and rel == f"objects/{name}" and (stored / name).exists():
                path = stored / name
            yield path, f"aircraft/{rel}"


def tree_of(src: Path, extra: dict[str, bytes]) -> dict:
    shipped = list(files_to_ship(src))
    with ThreadPoolExecutor(max_workers=os.cpu_count() or 4) as pool:
        hashes = list(pool.map(lambda pa: sha256(pa[0]), shipped))
    tree = {arc[len("aircraft/"):]: {"size": path.stat().st_size, "sha256": h} for (path, arc), h in zip(shipped, hashes)}
    tree.update({rel: {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()} for rel, data in extra.items()})
    return tree


def previous(version: str, suffix: str = "", fallback: str | None = None) -> tuple[dict, dict]:
    d = ROOT / "dist" / f"{version}{suffix}"
    tree, manifest = f"tree{suffix}.json", f"manifest{suffix}.json"
    if not (d / tree).exists() or not (d / manifest).exists():
        d.mkdir(parents=True, exist_ok=True)
        got = subprocess.run(["gh", "release", "download", f"v{version}", "--repo", REPO, "-p", tree, "-p", manifest, "-D", str(d), "--clobber"], check=fallback is None)
        if got.returncode != 0 or not (d / tree).exists() or not (d / manifest).exists():
            # A test build usually patches a stable release, which has no channel manifest of its own.
            return previous(version, fallback or "")
    return json.loads((d / tree).read_text()), json.loads((d / manifest).read_text())


def main() -> None:
    global lz
    import lzma_zip as lz
    ap = argparse.ArgumentParser()
    ap.add_argument("version")
    ap.add_argument("--aircraft", type=Path, default=DEFAULT_AIRCRAFT)
    ap.add_argument("--notes", default="")
    ap.add_argument("--converter", type=Path, default=Path.home() / "Downloads" / "msfs2xp-aircraft")
    ap.add_argument("--patch-from")
    ap.add_argument("--installer", type=Path, default=DEFAULT_INSTALLER)
    ap.add_argument("--texture-pack", action="append", default=[], metavar="SIZE=DIR")
    ap.add_argument("--pack", action="append", default=[], metavar="COMPONENT=DIR", help="a build pack: normals-4k, cockpit-full or cabin-full")
    ap.add_argument("--sound-pack", type=Path, default=DEFAULT_SOUND_PACK)
    ap.add_argument("--xp11", action="store_true", help="package the X-Plane 11 aircraft as its own chain in the same release")
    ap.add_argument("--dev", action="store_true", help="a dev build: its own manifest, which only the installer's dev channel reads")
    ap.add_argument("--experimental", action="store_true", help="an experimental build: its own manifest, which only the installer's experimental channel reads")
    ap.add_argument("--xp12-root", type=Path, default=DEFAULT_AIRCRAFT.parent.parent, help="X-Plane 12 whose A330 the XP11 .acf patch refers to")
    a = ap.parse_args()
    if a.xp11 and a.aircraft == DEFAULT_AIRCRAFT:
        a.aircraft = DEFAULT_AIRCRAFT_XP11
    if not a.xp11 and not a.installer.is_file():
        raise SystemExit(f"{a.installer} not found: build the installer first (distribution/publish.sh does)")
    suffix, stem = ("-xp11", "fbw-a380x-xp11") if a.xp11 else ("", "fbw-a380x-xp")
    stable_suffix = suffix
    if a.dev and a.experimental:
        raise SystemExit("--dev and --experimental are different channels: pass one")
    if a.dev:
        suffix += "-dev"
    if a.experimental:
        suffix += "-experimental"
    full_install, patch_install = (INSTALL11, PATCH_INSTALL11) if a.xp11 else (INSTALL, PATCH_INSTALL)
    takeover = 0 if a.xp11 else 1

    out_dir = ROOT / "dist" / f"{a.version}{suffix}"
    out_dir.mkdir(parents=True, exist_ok=True)
    for old in [*out_dir.glob("*.zip"), *out_dir.glob("livery-*.jpg")]:
        old.unlink()

    extra, sound_step = generated(a.aircraft, a.sound_pack, out_dir / "sound-pack", a.xp12_root if a.xp11 else None)
    tree = tree_of(a.aircraft, extra)
    prev_manifest = None
    if a.patch_from:
        prev_tree, prev_manifest = previous(a.patch_from, suffix, stable_suffix)
        ship = {rel for rel, f in tree.items() if prev_tree.get(rel, {}).get("sha256") != f["sha256"]}
        deleted = sorted(r for r in set(prev_tree) - set(tree) if not r.startswith("liveries/"))
        if not ship and not deleted:
            raise SystemExit(f"nothing changed since {a.patch_from}")
        kind, install = "patch", dict(patch_install)
        if f"{SND}patch" in ship:
            install["steps"] = install["steps"][:takeover + 1] + [sound_step] + install["steps"][takeover + 1:]
        chain = prev_manifest.get("chain") or [{"version": prev_manifest["version"], "kind": "full", "files": [f for f in prev_manifest["files"] if f.get("component") != "converter"], "deleted": []}]
    else:
        ship, deleted, kind, install, chain = set(tree), [], "full", dict(full_install), []
        install["steps"] = install["steps"][:takeover + 2] + [sound_step] + install["steps"][takeover + 2:]

    parts: list[Path] = []
    z = None
    size = 0
    n = 0

    def new_part():
        nonlocal z, size
        if z is not None:
            z.close()
        path = out_dir / f"{stem}-{a.version}-part{len(parts) + 1}.zip"
        parts.append(path)
        z = zipfile.ZipFile(path, "w")
        size = 0

    new_part()
    for lic in ("LICENSE", "COPYING"):
        if (ROOT / lic).exists():
            lz.write_bytes(z, lic, (ROOT / lic).read_bytes())
    built_from = (
        "The .acf is built from your own X-Plane 11's Boeing 747-400;\n"
        "the wing airfoils are X-Plane 11's own.\n"
    ) if a.xp11 else "The .acf and wing airfoils are built from your own\nX-Plane 12's Airbus A330-300.\n"
    lz.write_bytes(z, "NOTICE.txt", (
        f"A380 for X-Plane {11 if a.xp11 else 12} (Ported from FBW A380). Free software: GNU GPL v3 (see LICENSE).\n"
        "Built on FlyByWire Simulations' A380X (GPL-3.0 code; original 3D assets CC BY-NC 4.0).\n"
        "Not affiliated with or endorsed by Microsoft, Laminar Research or FlyByWire Simulations.\n"
        "Contains no Microsoft Flight Simulator content. Liveries remain their authors'.\n"
        "Not included, downloaded during installation from their own sites: SASL (1-sim), FTSiM+'s\n"
        "A380RR_Sp sound pack (Peter Hager demo) and FlyByWire's FCU font. "
        + built_from
        + "Every component's license and notice: THIRD_PARTY_NOTICES.txt in the aircraft folder.\n"
    ).encode("utf-8"))
    lz.write_bytes(z, "install.json", json.dumps(install, indent=1).encode("utf-8"))
    if not a.xp11:
        lz.write_bytes(z, INSTALLER_IN_ARCHIVE, a.installer.read_bytes())
    for rel, data in extra.items():
        if rel in ship:
            lz.write_bytes(z, f"aircraft/{rel}", data)
            n += 1
    todo = [(path, arc) for path, arc in files_to_ship(a.aircraft) if arc[len("aircraft/"):] in ship]
    for (path, arc), result in zip(todo, lz.compressed_in_order([p for p, _ in todo])):
        packed = len(result[3])
        if size > 0 and size + packed > PART_LIMIT:
            new_part()
        lz.write_entry(z, arc, result, path)
        size += packed
        n += 1
        if n % 500 == 0:
            print(f"  {n}/{len(todo)} files", flush=True)
    z.close()

    aircraft_files = [{"name": p.name, "size": p.stat().st_size, "sha256": sha256(p), "component": "aircraft"} for p in parts]
    files = list(aircraft_files)
    exe = a.converter / "msfs2xp-aircraft.exe"
    if a.xp11:
        if a.texture_pack or a.pack:
            raise SystemExit("the X-Plane 11 aircraft takes no texture or build packs")
    elif exe.is_file():
        conv = out_dir / "converter.zip"
        lz.write_zip(conv, [(f, f.name) for f in sorted(a.converter.iterdir()) if f.is_file()])
        files.append({"name": conv.name, "size": conv.stat().st_size, "sha256": sha256(conv), "component": "converter"})
        print(f"converter: {conv.stat().st_size / 1e6:.1f} MB from {a.converter}")
    else:
        print(f"converter: none ({exe} not found)")
    specs = [(f"textures-{s.split('=', 1)[0]}", s.split("=", 1)[1]) for s in a.texture_pack]
    specs += [(s.split("=", 1)[0], s.split("=", 1)[1]) for s in a.pack]
    for component, folder in specs:
        folder = Path(folder)
        pack_parts: list[Path] = []
        pz, psize = None, 0
        pack_files = sorted(p for p in folder.rglob("*") if p.is_file())
        for path, result in zip(pack_files, lz.compressed_in_order(pack_files)):
            packed = len(result[3])
            if pz is None or (psize > 0 and psize + packed > PART_LIMIT):
                if pz is not None:
                    pz.close()
                pack_parts.append(out_dir / f"fbw-a380x-xp-{a.version}-{component}-part{len(pack_parts) + 1}.zip")
                pz, psize = zipfile.ZipFile(pack_parts[-1], "w"), 0
            lz.write_entry(pz, path.relative_to(folder).as_posix(), result, path)
            psize += packed
        if pz is not None:
            pz.close()
        files += [{"name": p.name, "size": p.stat().st_size, "sha256": sha256(p), "component": component} for p in pack_parts]
        print(f"{component}: {len(pack_parts)} parts, {sum(p.stat().st_size for p in pack_parts) / 1e6:.1f} MB from {folder}")
    chain.append({"version": a.version, "kind": kind, "files": aircraft_files, "deleted": deleted})
    manifest = {"version": a.version, "kind": kind, "notes": a.notes, "files": files, "deleted": deleted, "chain": chain}
    if a.patch_from:
        manifest["from"] = a.patch_from
    source = packs_from(prev_manifest, a.version, files)
    if source:
        manifest["packs_from"] = source
        print(f"packs: from {source}" + ("" if carries_packs(files) else " (this release carries none of its own)"))
    (out_dir / f"tree{suffix}.json").write_text(json.dumps(tree, indent=0, sort_keys=True))
    (out_dir / f"manifest{suffix}.json").write_text(json.dumps(manifest, indent=1))
    total = sum(p.stat().st_size for p in parts)
    print(f"{kind} {a.version}: {len(parts)} parts, {total / 1e6:.1f} MB, {n} of {len(tree)} aircraft files, {len(deleted)} deleted, chain of {len(chain)}")


if __name__ == "__main__":
    main()
