#!/usr/bin/env python3
"""Mirror the installer's GitHub release files into B2: B2_SECRETS=<file with bucket=, publish_id=, publish_key=> mirror_b2.py --cache <dir>."""
import argparse
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from base64 import b64encode
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

REPO = "Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380"
MIRROR = "https://fbw-a380x-xp-releases.cdnv1.workers.dev"
MANIFESTS = ("manifest.json", "manifest-xp11.json")
LIVERIES_INDEX = "liveries.json"
TEXTURE_PACKS = ("textures-1k", "textures-2k", "textures-4k", "textures-8k", "normals-4k", "cockpit-full", "cabin-full")
B2_MAX_SIMPLE_UPLOAD = 5 * 1000**3
PART_SIZE = 16 * 1024**2
PART_RETRIES = 8


def http(url, data=None, headers=None, method=None):
    req = urllib.request.Request(url, data=data, headers=headers or {}, method=method)
    with urllib.request.urlopen(req, timeout=600) as r:
        return r.read()


def secrets(path):
    out = {}
    for line in Path(path).read_text(encoding="utf-8").splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            out[k.strip()] = v.strip()
    return out


def releases(repo):
    headers = {"Accept": "application/vnd.github+json", "User-Agent": "a380-b2-mirror"}
    token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")
    if token:
        headers["Authorization"] = f"Bearer {token}"
    return [r for r in json.loads(http(f"https://api.github.com/repos/{repo}/releases?per_page=100", headers=headers)) if not r["draft"]]


def asset_map(release):
    return {a["name"]: a for a in release["assets"]}


def manifest_of(release, name):
    a = asset_map(release).get(name)
    return json.loads(http(a["browser_download_url"], headers={"User-Agent": "a380-b2-mirror"})) if a else None


def pack_names(by_tag, version, pack):
    """What one release calls its files for a pack component."""
    r = by_tag.get(f"v{version}")
    pm = manifest_of(r, "manifest.json") if r else None
    return [f["name"] for f in (pm or {}).get("files", []) if f.get("component") == pack]


def wanted(rels):
    """(tag, name) pairs the current installer can ask for, the same walk install.rs makes."""
    by_tag = {r["tag_name"]: r for r in rels}
    need = set()
    for mname in MANIFESTS:
        latest = next((r for r in rels if mname in asset_map(r)), None)
        if not latest:
            continue
        tag = latest["tag_name"]
        m = manifest_of(latest, mname)
        need.add((tag, mname))
        need.update((tag, f["name"]) for f in m["files"])
        chain = [e["version"] for e in m.get("chain", [])]
        for e in m.get("chain", []):
            t = f"v{e['version']}"
            need.update((t, f["name"]) for f in e["files"])
            need.update((t, n) for n in MANIFESTS if t in by_tag and n in asset_map(by_tag[t]))
        if mname != "manifest.json":
            continue
        for pack in TEXTURE_PACKS:
            if any(f.get("component") == pack for f in m["files"]):
                continue
            # The same order install.rs takes: the release the manifest names, then the chain.
            source = m.get("packs_from")
            found = pack_names(by_tag, source, pack) if source and source != m["version"] else []
            if found:
                need.update((f"v{source}", n) for n in found)
                continue
            for v in reversed([c for c in chain if c != m["version"]]):
                found = pack_names(by_tag, v, pack)
                if found:
                    need.update((f"v{v}", n) for n in found)
                    break
    liveries = next((r for r in rels if LIVERIES_INDEX in asset_map(r)), None)
    if liveries:
        need.update((liveries["tag_name"], n) for n in asset_map(liveries))
    return need


class B2:
    def __init__(self, key_id, key, bucket):
        auth = b64encode(f"{key_id}:{key}".encode()).decode()
        info = json.loads(http("https://api.backblazeb2.com/b2api/v3/b2_authorize_account", headers={"Authorization": f"Basic {auth}"}))
        api = info["apiInfo"]["storageApi"]
        if api.get("bucketName") not in (None, bucket):
            sys.exit(f"the key is for bucket {api.get('bucketName')}, not {bucket}")
        self.api, self.token, self.bucket_id = api["apiUrl"], info["authorizationToken"], api.get("bucketId")
        if not self.bucket_id:
            listed = self.call("b2_list_buckets", {"accountId": info["accountId"], "bucketName": bucket})
            self.bucket_id = listed["buckets"][0]["bucketId"]

    def call(self, name, body):
        return json.loads(http(f"{self.api}/b2api/v3/{name}", data=json.dumps(body).encode(), headers={"Authorization": self.token}))

    def existing(self):
        files, start = {}, None
        while True:
            body = {"bucketId": self.bucket_id, "maxFileCount": 1000}
            if start:
                body["startFileName"] = start
            r = self.call("b2_list_file_names", body)
            files.update((f["fileName"], f["contentLength"]) for f in r["files"])
            start = r.get("nextFileName")
            if not start:
                return files

    def upload(self, key, path, content_type="b2/x-auto"):
        size = path.stat().st_size
        if size > PART_SIZE:
            return self.upload_large(key, path, size, content_type)
        if size > B2_MAX_SIMPLE_UPLOAD:
            sys.exit(f"{key} is over B2's 5 GB single upload")
        sha1 = hashlib.sha1()
        with open(path, "rb") as f:
            for chunk in iter(lambda: f.read(1 << 20), b""):
                sha1.update(chunk)
        for attempt in range(PART_RETRIES):
            try:
                target = self.call("b2_get_upload_url", {"bucketId": self.bucket_id})
                with open(path, "rb") as f:
                    http(target["uploadUrl"], data=f, method="POST", headers={
                        "Authorization": target["authorizationToken"],
                        "X-Bz-File-Name": urllib.parse.quote(key, safe="/"),
                        "Content-Type": content_type,
                        "Content-Length": str(size),
                        "X-Bz-Content-Sha1": sha1.hexdigest(),
                    })
                return
            except (urllib.error.URLError, OSError) as e:
                print(f"  upload {key} failed ({e}), retrying", flush=True)
                time.sleep(5 * (attempt + 1))
        sys.exit(f"could not upload {key}")

    def cancel_unfinished(self):
        for f in self.call("b2_list_unfinished_large_files", {"bucketId": self.bucket_id, "maxFileCount": 100})["files"]:
            self.call("b2_cancel_large_file", {"fileId": f["fileId"]})

    def upload_large(self, key, path, size, content_type):
        file_id = self.call("b2_start_large_file", {"bucketId": self.bucket_id, "fileName": key, "contentType": content_type})["fileId"]
        sha1s = []
        try:
            with open(path, "rb") as f:
                for number in range(1, (size + PART_SIZE - 1) // PART_SIZE + 1):
                    part = f.read(PART_SIZE)
                    sha1s.append(hashlib.sha1(part).hexdigest())
                    self.upload_part(file_id, number, part, sha1s[-1])
            self.call("b2_finish_large_file", {"fileId": file_id, "partSha1Array": sha1s})
        except BaseException:
            self.call("b2_cancel_large_file", {"fileId": file_id})
            raise

    def upload_part(self, file_id, number, part, sha1):
        for attempt in range(PART_RETRIES):
            try:
                target = self.call("b2_get_upload_part_url", {"fileId": file_id})
                http(target["uploadUrl"], data=part, method="POST", headers={
                    "Authorization": target["authorizationToken"],
                    "X-Bz-Part-Number": str(number),
                    "Content-Length": str(len(part)),
                    "X-Bz-Content-Sha1": sha1,
                })
                return
            except (urllib.error.URLError, OSError) as e:
                print(f"  part {number} of a large file failed ({e}), retrying", flush=True)
                time.sleep(min(60, 5 * (attempt + 1)))
        raise SystemExit(f"could not upload part {number} of a large file")


def fetch(url, to, size):
    if to.exists() and to.stat().st_size == size:
        return
    to.parent.mkdir(parents=True, exist_ok=True)
    part = to.with_name(to.name + ".part")
    req = urllib.request.Request(url, headers={"User-Agent": "a380-b2-mirror"})
    with urllib.request.urlopen(req, timeout=600) as r, open(part, "wb") as out:
        for chunk in iter(lambda: r.read(1 << 20), b""):
            out.write(chunk)
    if part.stat().st_size != size:
        sys.exit(f"{url}: got {part.stat().st_size} bytes, expected {size}")
    part.replace(to)


def release_list(rels, mirrored):
    out = []
    for r in rels:
        assets = [
            {"name": a["name"], "size": a["size"], "browser_download_url": f"{MIRROR}/download/{r['tag_name']}/{a['name']}"}
            for a in r["assets"] if (r["tag_name"], a["name"]) in mirrored
        ]
        if assets:
            keep = {k: r[k] for k in ("tag_name", "name", "prerelease", "published_at", "html_url", "body")}
            out.append({**keep, "draft": False, "assets": assets})
    return out


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--repo", default=REPO)
    p.add_argument("--cache", required=True, type=Path)
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--jobs", type=int, default=6)
    p.add_argument("--local", action="append", default=[], metavar="TAG=DIR", help="files of release TAG that only B2 gets (not uploaded to GitHub)")
    a = p.parse_args()
    s = secrets(os.environ["B2_SECRETS"])
    rels = releases(a.repo)
    # Files only B2 has (an earlier --local) stay listed: GitHub's release list does not know them.
    try:
        listed = json.loads(http(f"{MIRROR}/releases.json", headers={"User-Agent": "a380-b2-mirror"}))
    except Exception:
        listed = []
    for old in listed:
        r = next((r for r in rels if r["tag_name"] == old["tag_name"]), None)
        if r is not None:
            names = {x["name"] for x in r["assets"]}
            r["assets"] += [x for x in old["assets"] if x["name"] not in names]
    local_files = {}
    for spec in a.local:
        tag, folder = spec.split("=", 1)
        r = next((r for r in rels if r["tag_name"] == tag), None)
        if r is None:
            sys.exit(f"--local {tag}: no published GitHub release has that tag")
        names = {x["name"] for x in r["assets"]}
        for f in sorted(Path(folder).iterdir()):
            if f.is_file() and f.name not in names:
                r["assets"].append({"name": f.name, "size": f.stat().st_size, "browser_download_url": f.resolve().as_uri()})
                local_files[(tag, f.name)] = f
    need = wanted(rels)
    by_tag = {r["tag_name"]: asset_map(r) for r in rels}
    missing = sorted(n for n in need if n[1] not in by_tag.get(n[0], {}))
    if missing:
        sys.exit(f"manifests list files no release has: {missing}")
    total = sum(by_tag[t][n]["size"] for t, n in need)
    print(f"{len(need)} files, {total / 1024**3:.2f} GiB", flush=True)
    b2 = B2(s["publish_id"], s["publish_key"], s["bucket"])
    have = b2.existing()
    todo = sorted(n for n in need if have.get(f"{n[0]}/{n[1]}") != by_tag[n[0]][n[1]]["size"])
    print(f"{len(todo)} to upload, {sum(by_tag[t][n]['size'] for t, n in todo) / 1024**3:.2f} GiB", flush=True)
    if a.dry_run:
        for t, n in todo:
            print(f"  {t}/{n}")
        return
    b2.cancel_unfinished()

    def one(job):
        i, (t, n) = job
        asset = by_tag[t][n]
        local = local_files.get((t, n)) or a.cache / t / n
        if (t, n) not in local_files:
            fetch(asset["browser_download_url"], local, asset["size"])
        b2.upload(f"{t}/{n}", local)
        print(f"[{i}/{len(todo)}] {t}/{n} ({asset['size'] / 1024**2:.0f} MiB) uploaded", flush=True)

    with ThreadPoolExecutor(a.jobs) as pool:
        for f in [pool.submit(one, job) for job in enumerate(todo, 1)]:
            f.result()
    listing = a.cache / "releases.json"
    listing.write_text(json.dumps(release_list(rels, need), indent=1), encoding="utf-8")
    b2.upload("releases.json", listing, "application/json")
    print("releases.json updated", flush=True)


if __name__ == "__main__":
    main()
