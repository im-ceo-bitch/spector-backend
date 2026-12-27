#!/usr/bin/env python3
"""Read-only guard for applying only CORE-07.1 over exact CORE-07 / merged Core07.
Run from a trusted copy before ZIP upload; GitHub's existing extractor does not
automatically run this guard. It does not certify semantic branch integration.
"""
import argparse
import hashlib
import json
import pathlib
import sys
import zipfile
import stat
import re

MANIFEST = "docs/core-foundation/core071-delta.json"
CORE07 = "docs/core-foundation/core07-overlay.json"
HEX = re.compile(r"[0-9a-f]{64}")
MIGRATION = re.compile(r"(\d+)_[A-Za-z0-9_]+\.sql")


def digest(b):
    return hashlib.sha256(b).hexdigest()


def valid_hash(s):
    return isinstance(s, str) and HEX.fullmatch(s) is not None


def safe(name):
    p = pathlib.PurePosixPath(name)
    if (str(p) != name or not p.parts or p.is_absolute() or "\\" in name or ":" in name
            or any(x in (".", "..") for x in p.parts)
            or p.parts[0] not in {"crates", "docs", "scripts"}
            or name.startswith("crates/spector-storage/migrations/")
            or p.name in {"Cargo.toml", "Cargo.lock", "rust-toolchain.toml"}
            or p.name.startswith(".env") or name.endswith(".zip")):
        raise ValueError("unsafe delta path " + name)
    return p


def local_hash(root, name):
    f = root
    for part in safe(name).parts:
        f = f / part
        if f.is_symlink():
            raise ValueError("symlink in " + name)
        if not f.exists():
            return None
    if not f.is_file() or f.stat().st_size > 4 * 1024 * 1024:
        raise ValueError("invalid target " + name)
    return digest(f.read_bytes())


def unique_object(pairs):
    result={}
    for key,value in pairs:
        if key in result:
            raise ValueError("duplicate JSON key")
        result[key]=value
    return result


def verify(root, archive, applied=False):
    root = root.resolve(strict=True)
    if not (root/"Cargo.toml").is_file():
        raise ValueError("not a Spector checkout")
    with zipfile.ZipFile(archive) as z:
        files = {}
        folded = set()
        for item in z.infolist():
            safe(item.filename)
            if (item.is_dir() or stat.S_ISLNK(item.external_attr >> 16)
                    or item.filename.casefold() in folded or item.file_size > 4*1024*1024):
                raise ValueError("invalid archive entry")
            folded.add(item.filename.casefold())
            files[item.filename] = z.read(item)
        if sum(map(len,files.values())) > 16*1024*1024:
            raise ValueError("archive too large")
    data = files.pop(MANIFEST)
    m = json.loads(data, object_pairs_hook=unique_object)
    if m.get("stage") != "CORE-07.1-delta" or m.get("schema_version") != 1:
        raise ValueError("wrong manifest")
    if not valid_hash(m["required_core07_manifest_sha256"]) or local_hash(root, CORE07) != m["required_core07_manifest_sha256"]:
        raise ValueError("CORE-07 not applied or its manifest changed; use cumulative overlay on the correct baseline")
    migrations = m["required_migrations"]
    if len(migrations) != 18:
        raise ValueError("invalid migration ledger")
    directory=root/"crates/spector-storage/migrations"
    if any((root / p).is_symlink() for p in ("crates","crates/spector-storage","crates/spector-storage/migrations")):
        raise ValueError("symlink in migration registry")
    versions=set()
    for path in directory.glob("*.sql"):
        match=MIGRATION.fullmatch(path.name)
        if not match or int(match[1]) in versions or path.is_symlink():
            raise ValueError("invalid/duplicate migration")
        versions.add(int(match[1]))
    for name, expected in migrations.items():
        if not MIGRATION.fullmatch(name) or not valid_hash(expected) or digest((directory/name).read_bytes()) != expected:
            raise ValueError("migration changed: "+name)
    if not set(range(1,19)).issubset(versions):
        raise ValueError("CORE-07 migrations missing")
    if set(files) != set(m["files"]):
        raise ValueError("delta file set mismatch")
    if applied and local_hash(root,MANIFEST) != digest(data):
        raise ValueError("applied manifest changed")
    for name, body in files.items():
        row=m["files"][name]
        if set(row) != {"core07_sha256","result_sha256"} or (row["core07_sha256"] is not None and not valid_hash(row["core07_sha256"])) or not valid_hash(row["result_sha256"]) or digest(body) != row["result_sha256"]:
            raise ValueError("delta digest mismatch: "+name)
        permitted={row["result_sha256"]} if applied else {row["core07_sha256"],row["result_sha256"]}
        if local_hash(root,name) not in permitted:
            raise ValueError("STOP: reconcile changed file before applying: "+name)
    print(f"CORE-07.1 delta {'post-apply' if applied else 'preflight'} PASS ({len(files)} files)")


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root",type=pathlib.Path,required=True)
    p.add_argument("--archive",type=pathlib.Path,required=True)
    p.add_argument("--applied",action="store_true")
    a=p.parse_args()
    try:
        verify(a.root,a.archive,a.applied)
    except (ValueError,OSError,KeyError,TypeError,zipfile.BadZipFile) as e:
        print("CORE-07.1 delta guard failed:",e,file=sys.stderr)
        return 1
    return 0


if __name__=="__main__":
    sys.exit(main())
