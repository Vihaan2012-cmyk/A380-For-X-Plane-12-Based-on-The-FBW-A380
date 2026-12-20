"""Zip build packs onto an existing release and write its manifest with them listed: stage_packs.py <manifest.json> <version> <out dir> COMPONENT=DIR..."""
import hashlib
import json
import sys
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import lzma_zip as lz

PART_LIMIT = 1900 * 1024 * 1024


def sha256(p: Path) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    manifest_path, version, out = Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3])
    specs = [s.split("=", 1) for s in sys.argv[4:]]
    out.mkdir(parents=True, exist_ok=True)
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest["version"] != version:
        raise SystemExit(f"{manifest_path} is {manifest['version']}, not {version}")
    names = {component for component, _ in specs}
    manifest["files"] = [f for f in manifest["files"] if f.get("component") not in names]
    for component, folder in specs:
        folder = Path(folder)
        files = sorted(p for p in folder.rglob("*") if p.is_file())
        parts, z, size = [], None, 0
        for path, result in zip(files, lz.compressed_in_order(files)):
            if z is None or (size > 0 and size + len(result[3]) > PART_LIMIT):
                if z is not None:
                    z.close()
                parts.append(out / f"fbw-a380x-xp-{version}-{component}-part{len(parts) + 1}.zip")
                z, size = zipfile.ZipFile(parts[-1], "w"), 0
            lz.write_entry(z, path.relative_to(folder).as_posix(), result, path)
            size += len(result[3])
        if z is not None:
            z.close()
        manifest["files"] += [{"name": p.name, "size": p.stat().st_size, "sha256": sha256(p), "component": component} for p in parts]
        manifest["packs_from"] = version
        print(f"{component}: {len(files)} files in {len(parts)} part(s), {sum(p.stat().st_size for p in parts) / 1e6:.0f} MB", flush=True)
    (out / manifest_path.name).write_text(json.dumps(manifest, indent=1), encoding="utf-8")
    print(f"wrote {out / manifest_path.name}")


if __name__ == "__main__":
    main()
