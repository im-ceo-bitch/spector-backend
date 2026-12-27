#!/usr/bin/env python3
"""Read-only CORE-07.1 overlay collision and migration guard (stdlib only).

Run the trusted copy from the delivery before uploading the ZIP, against the
current repository. The existing GitHub Apply workflow does not invoke this
automatically; keep ZIP application under the user's control.
"""
import argparse
import hashlib
import json
import pathlib
import re
import stat
import sys
import zipfile

MANIFEST = "docs/core-foundation/core071-overlay.json"
MAX_FILE = 4 * 1024 * 1024
MAX_TOTAL = 16 * 1024 * 1024
HEX = re.compile(r"[a-f0-9]{64}")
NEW_MIGRATIONS = {13: "crates/spector-storage/migrations/0013_core02_hybrid_channels.sql",
                  14: "crates/spector-storage/migrations/0014_core03_trip_recovery.sql",
                  15: "crates/spector-storage/migrations/0015_core04_dispatch_queue.sql",
                  16: "crates/spector-storage/migrations/0016_core05_eta_decisions.sql",
                  17: "crates/spector-storage/migrations/0017_core06_demand_positioning.sql",
                  18: "crates/spector-storage/migrations/0018_core07_fare_intelligence.sql"}
MIGRATION = re.compile(r"(\d+)_[A-Za-z0-9_]+\.sql")


def fail(message):
    raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def is_hash(value):
    return isinstance(value, str) and HEX.fullmatch(value) is not None


def safe_relative(name):
    if not isinstance(name, str) or "\\" in name or "\0" in name:
        fail("unsafe path")
    path = pathlib.PurePosixPath(name)
    if (not path.parts or path.is_absolute() or str(path) != name
            or any(part in (".", "..") for part in path.parts)
            or ":" in name):
        fail(f"unsafe path: {name!r}")
    if (path.parts[0] == ".git" or path.parts[0] == ".github"
            or any(part == ".env" or part.startswith(".env.") for part in path.parts)
            or path.name in {"Cargo.lock", "Cargo.toml", "rust-toolchain.toml"}
            or (name.startswith("crates/spector-storage/migrations/") and name not in NEW_MIGRATIONS.values())
            or name == "update-manifest.json" or name.endswith(".zip")):
        fail(f"CORE-07.1 must not overwrite shared/protected path: {name}")
    return path


def target_hash(root, relative):
    path = root
    for part in pathlib.PurePosixPath(relative).parts:
        path = path / part
        if path.is_symlink():
            fail(f"symlink in path: {relative}")
        if not path.exists():
            return None
    if not path.is_file() or path.stat().st_size > MAX_FILE:
        fail(f"not a bounded regular file: {relative}")
    return sha(path.read_bytes())


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            fail(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def read_overlay(archive):
    with zipfile.ZipFile(archive) as z:
        entries = {}
        folded = set()
        size = 0
        for item in z.infolist():
            name = item.filename
            safe_relative(name)
            if (item.is_dir() or stat.S_ISLNK(item.external_attr >> 16)
                    or name.casefold() in folded or item.file_size > MAX_FILE):
                fail(f"invalid/duplicate ZIP member: {name}")
            size += item.file_size
            if size > MAX_TOTAL:
                fail("overlay too large")
            folded.add(name.casefold())
            entries[name] = z.read(item)
    if MANIFEST not in entries:
        fail("manifest missing")
    manifest_bytes = entries.pop(MANIFEST)
    manifest = json.loads(manifest_bytes, object_pairs_hook=unique_object)
    if (not isinstance(manifest, dict) or manifest.get("schema_version") != 1
            or manifest.get("stage") != "CORE-07.1"
            or not is_hash(manifest.get("baseline_archive_sha256"))
            or not is_hash(manifest.get("core01_archive_sha256"))
            or not is_hash(manifest.get("core02_archive_sha256"))
            or not is_hash(manifest.get("core03_archive_sha256"))
            or not is_hash(manifest.get("core04_archive_sha256"))
            or not is_hash(manifest.get("core05_archive_sha256"))
            or not is_hash(manifest.get("core06_archive_sha256"))
            or not is_hash(manifest.get("core07_archive_sha256"))):
        fail("invalid overlay identity")
    rows = manifest.get("files")
    if not isinstance(rows, dict) or set(rows) != set(entries) or not rows or not set(NEW_MIGRATIONS.values()).issubset(rows):
        fail("manifest / ZIP path set mismatch")
    for name, row in rows.items():
        if (not isinstance(row, dict) or set(row) != {"base_sha256", "core01_sha256", "core02_sha256", "core03_sha256", "core04_sha256", "core05_sha256", "core06_sha256", "core07_sha256", "result_sha256"}
                or (row["base_sha256"] is not None and not is_hash(row["base_sha256"]))
                or (row["core01_sha256"] is not None and not is_hash(row["core01_sha256"]))
                or (row["core02_sha256"] is not None and not is_hash(row["core02_sha256"]))
                or (row["core03_sha256"] is not None and not is_hash(row["core03_sha256"]))
                or (row["core04_sha256"] is not None and not is_hash(row["core04_sha256"]))
                or (row["core05_sha256"] is not None and not is_hash(row["core05_sha256"]))
                or (row["core06_sha256"] is not None and not is_hash(row["core06_sha256"]))
                or (row["core07_sha256"] is not None and not is_hash(row["core07_sha256"]))
                or not is_hash(row["result_sha256"])
                or sha(entries[name]) != row["result_sha256"]):
            fail(f"invalid content digest: {name}")
    return manifest, sha(manifest_bytes)


def check_migrations(root, baseline):
    if not isinstance(baseline, dict) or len(baseline) != 12:
        fail("CORE-07.1 requires the baseline 12 SQL migrations")
    directory = root / "crates/spector-storage/migrations"
    for part in (root / "crates", root / "crates/spector-storage", directory):
        if part.is_symlink() or not part.is_dir():
            fail("migration directory path invalid")
    versions = set()
    for path in sorted(directory.glob("*.sql")):
        match = MIGRATION.fullmatch(path.name)
        if not match or path.is_symlink() or int(match[1]) in versions:
            fail(f"invalid or duplicate migration version: {path.name}")
        version = int(match[1])
        if version in NEW_MIGRATIONS and path.name != pathlib.PurePosixPath(NEW_MIGRATIONS[version]).name:
            fail(f"migration {version:04d} already allocated by another branch; merge and renumber before apply")
        versions.add(int(match[1]))
    for name, digest in baseline.items():
        match = MIGRATION.fullmatch(name)
        if not is_hash(digest) or not match or not 1 <= int(match[1]) <= 12:
            fail("invalid baseline migration identity")
        relative = "crates/spector-storage/migrations/" + name
        if target_hash(root, relative) != digest:
            fail(f"baseline migration changed or missing: {name}")
    if any(any(missing < present for present in versions) for missing in (13, 14, 15, 16, 17, 18) if missing not in versions):
        fail("newer migrations already present; coordinate migration order before apply")
    if not set(range(1, 13)).issubset(versions):
        fail("missing migration version")


def verify(root, archive, applied=False):
    root = root.resolve(strict=True)
    if not (root / "Cargo.toml").is_file():
        fail("not a Spector backend checkout")
    manifest, manifest_digest = read_overlay(archive)
    if applied and target_hash(root, MANIFEST) != manifest_digest:
        fail("applied manifest missing or changed")
    check_migrations(root, manifest.get("baseline_migrations"))
    conflicts = []
    for name, row in sorted(manifest["files"].items()):
        actual = target_hash(root, name)
        permitted = {row["result_sha256"]} if applied else {row["base_sha256"], row["core01_sha256"], row["core02_sha256"], row["core03_sha256"], row["core04_sha256"], row["core05_sha256"], row["core06_sha256"], row["core07_sha256"], row["result_sha256"]}
        if actual not in permitted:
            conflicts.append(name)
    if conflicts:
        fail("STOP: reconcile changed paths before applying: " + ", ".join(conflicts))
    print(f"CORE-07.1 {'post-apply integrity' if applied else 'preflight'} PASS: "
          f"{len(manifest['files'])} paths, baseline migrations unchanged; no content modified")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True, type=pathlib.Path)
    parser.add_argument("--archive", required=True, type=pathlib.Path)
    parser.add_argument("--applied", action="store_true")
    args = parser.parse_args()
    try:
        verify(args.root, args.archive, args.applied)
    except (ValueError, OSError, TypeError, KeyError, zipfile.BadZipFile, RuntimeError) as e:
        print(f"CORE-07.1 guard failed: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
