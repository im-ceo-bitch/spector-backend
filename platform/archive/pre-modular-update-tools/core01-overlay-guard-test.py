#!/usr/bin/env python3
"""Independent collision/integrity regression for a trusted CORE-01 ZIP and its baseline."""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=Path)
    parser.add_argument("--archive", required=True, type=Path)
    args = parser.parse_args()
    archive = args.archive.resolve(strict=True)
    guard = Path(__file__).resolve().with_name("core01-overlay-guard.py")
    with tempfile.TemporaryDirectory() as td:
        root = Path(td) / "backend"
        shutil.copytree(args.baseline.resolve(strict=True), root, ignore=shutil.ignore_patterns("target", ".git", "__pycache__"))
        def check(expected, label, apply=False, source=archive):
            proc = subprocess.run([sys.executable, str(guard), "--root", str(root),
                                   "--archive", str(source)] + (["--applied"] if apply else []),
                                  capture_output=True, text=True)
            assert (proc.returncode == 0) == expected, (label, proc.stdout, proc.stderr)
            print(label, "PASS")
        check(True, "clean baseline")
        check(False, "unapplied postcheck", apply=True)
        shared = root / "crates/spector-api/src/http.rs"
        content = shared.read_bytes()
        shared.write_bytes(content + b"\n// parallel edit\n")
        check(False, "parallel shared-file conflict")
        shared.write_bytes(content)
        (root / "maps-sibling-test.txt").write_text("unrelated branch contribution")
        new = root / "crates/spector-storage/migrations/0013_other_branch.sql"
        new.write_text("-- new separately approved migration\n")
        check(True, "unrelated path and unique appended migration")
        duplicate = new.with_name("0012_duplicate.sql")
        duplicate.write_text("-- conflict\n")
        check(False, "duplicate migration")
        duplicate.unlink()
        original = root / "crates/spector-storage/migrations/0001_core.sql"
        data = original.read_bytes()
        original.write_bytes(data + b"\n-- changed after apply\n")
        check(False, "changed historical migration")
        original.write_bytes(data)
        with zipfile.ZipFile(archive) as z:
            z.extractall(root)  # only after trusted preflight has passed
        check(True, "post-apply integrity", apply=True)
        check(True, "idempotent preflight")
        manifest = root / "docs/core-foundation/core01-overlay.json"
        manifest.write_bytes(manifest.read_bytes() + b" ")
        check(False, "post-apply manifest changed", apply=True)
        with zipfile.ZipFile(archive) as z:
            manifest.write_bytes(z.read("docs/core-foundation/core01-overlay.json"))
        tampered = Path(td) / "tampered.zip"
        with zipfile.ZipFile(archive) as z, zipfile.ZipFile(tampered, "w") as w:
            for item in z.infolist():
                data = z.read(item)
                if item.filename == "crates/spector-api/src/http.rs":
                    data += b" "
                w.writestr(item, data)
        check(False, "tampered archive entry", source=tampered)
        unsafe = Path(td) / "unsafe.zip"
        shutil.copyfile(archive, unsafe)
        with zipfile.ZipFile(unsafe, "a") as w:
            w.writestr("../outside.txt", "not safe")
        check(False, "ZIP traversal", source=unsafe)
        print("CORE-01 overlay regression: 11 checks passed; no real repository modified")


if __name__ == "__main__":
    main()
