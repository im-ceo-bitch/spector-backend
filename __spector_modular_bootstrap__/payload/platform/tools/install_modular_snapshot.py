#!/usr/bin/env python3
"""One-time migration from the exact uploaded main3 Git tree; never pushes."""
import argparse, hashlib, json, os, subprocess, sys
from pathlib import Path, PurePosixPath

SNAPSHOT = Path(__file__).resolve().parents[2]
REL_MANIFEST = "platform/contracts/modular-migration-manifest.json"


def git(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args])


def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def path_at(root, name):
    p = PurePosixPath(name)
    if p.is_absolute() or p.as_posix() != name or not p.parts or any(a in {".git", "..", "."} for a in p.parts) or "\\" in name:
        raise ValueError(f"unsafe migration path: {name}")
    f = root / name
    if any(t.is_symlink() for t in [f, *f.parents] if t != root):
        raise ValueError(f"symlink path refused: {name}")
    return f


def verify(root, manifest):
    if root == SNAPSHOT or SNAPSHOT in root.parents or root in SNAPSHOT.parents:
        raise ValueError("use separate extracted baseline and original Git checkout")
    if git(root, "rev-parse", "--show-toplevel").decode().strip() != str(root):
        raise ValueError("target must be Git repository root")
    branch = git(root, "branch", "--show-current").decode().strip()
    if not branch or branch in {"main", "master"}:
        raise ValueError("create a dedicated migration branch first; not main/master")
    if git(root, "status", "--porcelain", "--untracked-files=all"):
        raise ValueError("target checkout must be clean")
    old, new = manifest["before"], manifest["after"]
    tracked = set(git(root, "ls-files", "-z").decode().rstrip("\0").split("\0"))
    if tracked != set(old):
        extra = sorted(tracked - set(old)); missing = sorted(set(old) - tracked)
        raise ValueError(f"tracked tree differs from main3: extra={extra[:8]}, missing={missing[:8]}")
    for name, expected in old.items():
        p = path_at(root, name)
        if not p.is_file() or digest(p) != expected:
            raise ValueError(f"existing content differs from uploaded snapshot: {name}")
    for name, item in new.items():
        source = path_at(SNAPSHOT, name)
        dest = path_at(root, name)
        if not source.is_file() or digest(source) != item["sha256"]:
            raise ValueError(f"snapshot SHA mismatch: {name}")
        if name not in old and dest.exists():
            raise ValueError(f"destination exists; will not overwrite: {name}")
    if path_at(root, REL_MANIFEST).exists():
        raise ValueError("migration receipt already exists")
    return old, new


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("target", type=Path)
    ap.add_argument("--apply", action="store_true")
    args = ap.parse_args()
    root = args.target.resolve()
    try:
        manifest = json.loads((SNAPSHOT / REL_MANIFEST).read_text())
        if manifest["architecture"] != "spector-modular-1.0":
            raise ValueError("wrong architecture")
        old, new = verify(root, manifest)
        obsolete = set(old) - set(new)
        print(f"Verified {len(old)} original files; {len(new)} destination files; {len(obsolete)} obsolete paths.")
        if not args.apply:
            print("Dry run. No writes.")
            return 0
        for name, item in sorted(new.items()):
            p = root / name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes((SNAPSHOT / name).read_bytes())
            p.chmod(int(item["mode"], 8))
        # Only exact old tracked files, never ignored or user-specific local files.
        for name in sorted(obsolete):
            (root / name).unlink()
        p = root / REL_MANIFEST
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes((SNAPSHOT / REL_MANIFEST).read_bytes())
        for name, item in new.items():
            if digest(root / name) != item["sha256"]:
                raise ValueError(f"post-apply mismatch: {name}")
        print("Migration applied to working tree. Review git diff/add and test before commit. No push.")
        return 0
    except (ValueError, OSError, subprocess.CalledProcessError, KeyError) as e:
        print(f"REFUSED or failed: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
