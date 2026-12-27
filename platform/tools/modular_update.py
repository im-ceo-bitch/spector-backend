#!/usr/bin/env python3
"""Trusted modular ZIP packer and fail-closed preflight/applier (Python stdlib)."""
import argparse
import hashlib
import json
import re
import stat
import subprocess
import sys
import zipfile
from pathlib import Path, PurePosixPath

SCHEMA = "spector.modular-overlay.v2"
ARCHITECTURE = "spector-modular-2.0"
OWNERS = {"core", "maps", "labs"}
MAX_FILES = 5000
MAX_BYTES = 256 * 1024 * 1024
MANIFEST = "update-manifest.json"
HEX = re.compile(r"[0-9a-f]{64}\Z")
FILENAME = re.compile(r"spector-backend-update-(core|maps|labs)-[a-zA-Z0-9][a-zA-Z0-9._-]*\.zip\Z")


def fail(message):
    raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def json_unique(raw):
    def unique(pairs):
        result = {}
        for k, v in pairs:
            if k in result:
                fail(f"duplicate JSON key: {k}")
            result[k] = v
        return result
    return json.loads(raw, object_pairs_hook=unique)


def sha(value):
    return value is None or isinstance(value, str) and HEX.fullmatch(value)


def validate_path(name, owner):
    if not isinstance(name, str) or len(name) > 500 or "\\" in name or "\x00" in name:
        fail("unsafe path")
    p = PurePosixPath(name)
    if p.as_posix() != name or p.is_absolute() or len(p.parts) < 2 or p.parts[0] != owner:
        fail(f"outside owner {owner}: {name}")
    if any(x in {"..", ".", ".git", ".github", "target", "node_modules", "__pycache__", "secrets", "__MACOSX", ".DS_Store"} or x.startswith(".env") and x != ".env.example" or ":" in x or any(ord(c) < 32 for c in x) for x in p.parts):
        fail(f"protected path: {name}")
    if p.suffix.lower() in {".zip", ".pyc", ".log"}:
        fail(f"disallowed archive/artifact: {name}")
    return p


def file_state(root, name):
    p = root / name
    for part in [p, *p.parents]:
        if part == root:
            break
        if part.is_symlink():
            fail(f"symlink refused: {name}")
        if part != p and part.exists() and not part.is_dir():
            fail(f"parent is not a directory: {name}")
    # The MacBook commonly uses a case-insensitive filesystem. Refuse case
    # aliases even if one exact relative path would work on Linux.
    cursor = root
    for component in PurePosixPath(name).parts:
        if cursor.is_dir():
            for child in cursor.iterdir():
                if child.name.casefold() == component.casefold() and child.name != component:
                    fail(f"case alias against checkout: {name}")
        cursor = cursor / component
    if not p.exists():
        return None
    if not p.is_file():
        fail(f"not a regular file: {name}")
    return digest(p.read_bytes())


def load_archive(path):
    match = FILENAME.fullmatch(path.name)
    if not match:
        fail(f"legacy or invalid ZIP name: {path.name}")
    owner = match[1]
    with zipfile.ZipFile(path) as z:
        infos = z.infolist()
        if not infos or len(infos) > MAX_FILES + 1 or sum(i.file_size for i in infos) > MAX_BYTES:
            fail("archive exceeds limits")
        names = set()
        folded = set()
        for i in infos:
            if i.filename.casefold() in folded or i.filename in names or i.is_dir():
                fail("duplicate/case-insensitive alias or directory member")
            mode = stat.S_IFMT(i.external_attr >> 16)
            if mode not in (0, stat.S_IFREG):
                fail("nonregular ZIP member")
            names.add(i.filename)
            folded.add(i.filename.casefold())
            if i.filename != MANIFEST:
                validate_path(i.filename, owner)
        if MANIFEST not in names:
            fail("manifest required; legacy cumulative archive rejected")
        manifest = json_unique(z.read(MANIFEST))
        if not isinstance(manifest, dict) or set(manifest) != {"schema", "architecture", "owner", "source_revision", "changes"}:
            fail("invalid manifest fields")
        if manifest["schema"] != SCHEMA or manifest["architecture"] != ARCHITECTURE or manifest["owner"] != owner:
            fail("manifest schema/architecture/owner mismatch")
        revision = manifest["source_revision"]
        if not isinstance(revision, str) or not revision.strip() or len(revision) > 200:
            fail("source revision required")
        changes = manifest["changes"]
        if not isinstance(changes, list) or not 1 <= len(changes) <= MAX_FILES:
            fail("empty or excessive changes")
        data = {}
        expected = {MANIFEST}
        seen = set()
        for c in changes:
            if not isinstance(c, dict) or set(c) != {"path", "before", "after"}:
                fail("invalid change")
            name, before, after = c["path"], c["before"], c["after"]
            validate_path(name, owner)
            if after is None:
                fail(f"deletion requires reviewed Git PR, not ZIP overlay: {name}")
            if name.casefold() in seen or not sha(before) or not sha(after) or before == after:
                fail(f"duplicate/no-op/invalid hash: {name}")
            seen.add(name.casefold())
            if after is not None:
                expected.add(name)
                if name not in names:
                    fail(f"payload absent: {name}")
                data[name] = z.read(name)
                if digest(data[name]) != after:
                    fail(f"payload SHA mismatch: {name}")
        if expected != names:
            fail("undeclared payload")
        return manifest, data


def preflight(root, archives):
    # Detect conflicts against a virtual combined state, before any disk writes.
    virtual = {}
    pending = {}
    case_names = {}
    for archive in archives:
        manifest, data = load_archive(archive)
        for c in manifest["changes"]:
            name, before, after = c["path"], c["before"], c["after"]
            existing = case_names.setdefault(name.casefold(), name)
            if existing != name:
                fail(f"case-insensitive path collision: {name}")
            cur = virtual[name] if name in virtual else file_state(root, name)
            if cur == after:
                continue  # exact idempotent replay
            if cur != before:
                fail(f"base SHA mismatch: {name}; rebase from latest repository")
            virtual[name] = after
            pending[name] = data[name] if after is not None else None
    # Disallow ancestor/descendant collision in a single batch.
    names = set(pending)
    for name in names:
        if any(str(p) in names for p in PurePosixPath(name).parents):
            fail(f"file/directory collision: {name}")
    # A later archive may turn a sequence back into its starting state.
    return {name: value for name, value in pending.items()
            if file_state(root, name) != (digest(value) if value is not None else None)}


def apply(root, archives, write):
    root = root.resolve()
    if not (root / "Cargo.toml").is_file() or not (root / "platform/contracts/modular-architecture.json").is_file():
        fail("not a modular checkout")
    policy = json_unique((root / "platform/contracts/modular-architecture.json").read_bytes())
    if policy.get("architecture") != ARCHITECTURE:
        fail("architecture mismatch")
    pending = preflight(root, archives)
    print(f"Verified {len(archives)} archive(s), {len(pending)} actual change(s).")
    if not write:
        return
    # In CI this is a disposable checkout; commit only if every gate passes.
    for name, value in sorted(pending.items()):
        p = root / name
        if value is None:
            p.unlink()
        else:
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(value)
    print("Applied only declared owner paths; not committed.")


def pack(root, owner, base_ref, output):
    root = root.resolve()
    name = FILENAME.fullmatch(output.name)
    if not name or name[1] != owner:
        fail("output name must identify the owner")
    def git(*args):
        return subprocess.check_output(["git", "-C", str(root), *args])
    # Base must exist, and include the modular policy.
    git("show", f"{base_ref}:platform/contracts/modular-architecture.json")
    rev = git("rev-parse", f"{base_ref}^{{commit}}").decode().strip()
    # All changes vs base, including untracked nonignored files. Disallow unrelated modifications.
    changed = set(git("diff", "--no-renames", "--name-only", "-z", rev, "--").decode().rstrip("\0").split("\0"))
    changed |= set(git("ls-files", "--others", "--exclude-standard", "-z").decode().rstrip("\0").split("\0"))
    changed.discard("")
    changes, data = [], {}
    for path in sorted(changed):
        validate_path(path, owner)
        # Read at exact commit, not arbitrary untrusted path.
        r = subprocess.run(["git", "-C", str(root), "show", f"{rev}:{path}"], capture_output=True)
        before = digest(r.stdout) if r.returncode == 0 else None
        after = file_state(root, path)
        if before == after:
            continue
        if after is None:
            fail(f"deletion requires reviewed Git PR, not ZIP overlay: {path}")
        if after is not None:
            data[path] = (root / path).read_bytes()
        changes.append(dict(path=path, before=before, after=after))
    if not changes:
        fail("no owner changes")
    manifest = dict(schema=SCHEMA, architecture=ARCHITECTURE, owner=owner, source_revision=rev, changes=changes)
    if output.exists():
        fail("output already exists")
    with zipfile.ZipFile(output, "x", zipfile.ZIP_DEFLATED) as z:
        z.writestr(MANIFEST, json.dumps(manifest, indent=2)+"\n")
        for path, value in data.items():
            z.writestr(path, value)
    load_archive(output)
    print(f"Packed {len(changes)} changed paths: {output}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subs = parser.add_subparsers(dest="cmd", required=True)
    q = subs.add_parser("preflight", help="check one or more ZIPs without changing the repository")
    q.add_argument("--root", type=Path, default=Path.cwd())
    q.add_argument("archives", type=Path, nargs="+")
    a = subs.add_parser("apply")
    a.add_argument("--root", type=Path, default=Path.cwd())
    a.add_argument("--write", action="store_true")
    a.add_argument("archives", type=Path, nargs="+")
    p = subs.add_parser("pack")
    p.add_argument("--root", type=Path, default=Path.cwd())
    p.add_argument("--owner", choices=sorted(OWNERS), required=True)
    p.add_argument("--base", required=True)
    p.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.cmd == "preflight":
            apply(args.root, sorted(args.archives, key=lambda p:p.name), False)
        elif args.cmd == "apply":
            apply(args.root, sorted(args.archives, key=lambda p:p.name), args.write)
        else:
            pack(args.root, args.owner, args.base, args.out)
    except (ValueError, OSError, zipfile.BadZipFile, subprocess.CalledProcessError) as e:
        print(f"REFUSED: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
