#!/usr/bin/env python3
"""PostgreSQL custom-format backups and non-destructive restore drills."""
import argparse
import hashlib
import json
import os
import pathlib
import stat
import subprocess
import tempfile


def run(argv, *, capture=False):
    return subprocess.run(argv, check=True, text=True, capture_output=capture)


def query(sql):
    return run(["psql", "-X", "-A", "-t", "-v", "ON_ERROR_STOP=1", "-c", sql],
               capture=True).stdout.strip()


def sha(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def check_target(expected):
    # Uses the caller's libpq PGSERVICE/PGPASSFILE or PG* settings. Avoid DSNs in argv.
    if not expected or expected in ("postgres", "template0", "template1"):
        raise SystemExit("specify a dedicated Spector database, not a system database")
    if query("SELECT current_database()") != expected:
        raise SystemExit("database identity mismatch")


def check_private(path):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or stat.S_IMODE(info.st_mode) & 0o077:
        raise SystemExit("backup must be a private regular file")


def backup(args):
    check_target(args.database)
    mode = query("SELECT mode FROM public.spector_runtime_identity WHERE singleton=true")
    if mode not in ("sandbox", "production"):
        raise SystemExit("Spector database marker missing")
    dest = args.file
    if dest.exists() or dest.is_symlink():
        raise SystemExit("backup destination already exists")
    parent = dest.parent
    if not parent.is_dir() or parent.is_symlink() or parent.stat().st_mode & 0o077:
        raise SystemExit("backup directory must be private (0700)")
    with tempfile.TemporaryDirectory(dir=parent) as work:
        tmp = pathlib.Path(work) / "archive.dump"
        run(["pg_dump", "--format=custom", "--no-privileges", "--file", str(tmp)])
        tmp.chmod(0o600)
        run(["pg_restore", "--list", str(tmp)], capture=True)
        digest = sha(tmp)
        # Atomic no-overwrite publish within the destination filesystem.
        os.link(tmp, dest)
        print(json.dumps({"database": args.database, "runtime_mode": mode, "sha256": digest, "bytes": dest.stat().st_size}))
    print("Keep the digest separately in the trusted backup catalog; encrypt backups at rest.")


def restore(args):
    check_private(args.file)
    if sha(args.file) != args.sha256.lower():
        raise SystemExit("backup SHA-256 mismatch")
    run(["pg_restore", "--list", str(args.file)], capture=True)
    check_target(args.database)
    # Explicitly target a NEW empty database. Never --clean or --create.
    populated = query("SELECT EXISTS(SELECT 1 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname NOT IN ('pg_catalog','information_schema') AND n.nspname NOT LIKE 'pg_toast%' AND c.relkind IN ('r','p','v','m','S','f'))")
    if populated != "f":
        raise SystemExit("restore target is not empty; use a fresh isolated database")
    run(["pg_restore", "--no-owner", "--no-privileges", "--single-transaction",
         "--exit-on-error", "--dbname", args.database, str(args.file)])
    print("Restored to the isolated target; verify identity, schema and application queries before any cutover.")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    actions = p.add_subparsers(dest="action", required=True)
    create = actions.add_parser("backup")
    create.add_argument("--database", required=True)
    create.add_argument("--file", required=True, type=pathlib.Path)
    target = actions.add_parser("restore")
    target.add_argument("--database", required=True)
    target.add_argument("--file", required=True, type=pathlib.Path)
    target.add_argument("--sha256", required=True)
    target.add_argument("--confirm-empty", required=True, action="store_true")
    args = p.parse_args()
    os.umask(0o077)
    # Avoid a URI or a password on process command lines.
    if not args.database or not all(c.isascii() and (c.isalnum() or c in "_-") for c in args.database):
        p.error("database must be a simple literal name")
    if args.action == "backup":
        backup(args)
    else:
        restore(args)


if __name__ == "__main__":
    main()
