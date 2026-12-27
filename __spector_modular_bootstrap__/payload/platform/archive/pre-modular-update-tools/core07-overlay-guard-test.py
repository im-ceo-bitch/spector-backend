#!/usr/bin/env python3
"""Check cumulative CORE-07 overlay against original baseline and prior CORE-01 through CORE-06."""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--baseline",type=Path,required=True)
    p.add_argument("--core01",type=Path,required=True)
    p.add_argument("--core02",type=Path,required=True)
    p.add_argument("--core03",type=Path,required=True)
    p.add_argument("--core04",type=Path,required=True)
    p.add_argument("--core05",type=Path,required=True)
    p.add_argument("--core06",type=Path,required=True)
    p.add_argument("--archive",type=Path,required=True)
    a=p.parse_args()
    archive=a.archive.resolve(strict=True)
    guard=Path(__file__).resolve().with_name("core07-overlay-guard.py")
    count=0
    with tempfile.TemporaryDirectory() as td:
        root=Path(td)/"backend"
        shutil.copytree(a.baseline.resolve(strict=True),root,ignore=shutil.ignore_patterns("target",".git","__pycache__"))
        def check(ok,label,applied=False,source=archive):
            nonlocal count
            r=subprocess.run([sys.executable,str(guard),"--root",str(root),"--archive",str(source)]+(["--applied"] if applied else []),capture_output=True,text=True)
            assert (r.returncode==0)==ok,(label,r.stdout,r.stderr)
            count+=1
            print(label,"PASS")
        check(True,"original baseline")
        check(False,"unapplied postcheck",True)
        with zipfile.ZipFile(a.core01) as z: z.extractall(root)
        check(True,"CORE-01 already applied")
        with zipfile.ZipFile(a.core02) as z: z.extractall(root)
        check(True,"CORE-02 already applied")
        with zipfile.ZipFile(a.core03) as z: z.extractall(root)
        check(True,"CORE-03 already applied")
        with zipfile.ZipFile(a.core04) as z: z.extractall(root)
        check(True,"CORE-04 already applied")
        with zipfile.ZipFile(a.core05) as z: z.extractall(root)
        check(True,"CORE-05 already applied")
        with zipfile.ZipFile(a.core06) as z: z.extractall(root)
        check(True,"CORE-06 already applied")
        shared=root/"crates/spector-api/src/lib.rs"; old=shared.read_bytes()
        shared.write_bytes(old+b"\n// another branch changed shared API\n")
        check(False,"shared-file conflict")
        shared.write_bytes(old)
        (root/"independent-branch-test.txt").write_text("unrelated")
        check(True,"unrelated branch source")
        migration=root/"crates/spector-storage/migrations"
        coll=migration/"0013_other_branch.sql"; coll.write_text("-- conflicting reservation\n")
        check(False,"migration 0013 collision before upload")
        coll.unlink()
        coll=migration/"0014_other_branch.sql"; coll.write_text("-- conflicting reservation\n")
        check(False,"migration 0014 collision before upload")
        coll.unlink()
        coll=migration/"0015_other_branch.sql"; coll.write_text("-- conflicting reservation\n")
        check(False,"migration 0015 collision before upload")
        coll.unlink()
        coll=migration/"0016_other_branch.sql"; coll.write_text("-- conflicting reservation\n")
        check(False,"migration 0016 collision before upload")
        coll.unlink()
        coll=migration/"0017_other_branch.sql"; coll.write_text("-- conflicting reservation\n")
        check(False,"migration 0017 collision before upload")
        coll.unlink()
        coll=migration/"0018_other_branch.sql"; coll.write_text("-- conflicting reservation\n")
        check(False,"migration 0018 collision before upload"); coll.unlink()
        higher=migration/"0019_other_branch.sql"; higher.write_text("-- another migration\n")
        check(False,"migration order gap")
        higher.unlink()
        historic=migration/"0001_core.sql"; content=historic.read_bytes()
        historic.write_bytes(content+b"\n-- changed immutable migration\n")
        check(False,"baseline migration alteration")
        historic.write_bytes(content)
        with zipfile.ZipFile(archive) as z:z.extractall(root)
        check(True,"applied integrity",True)
        check(True,"idempotent prior apply")
        higher.write_text("-- later coordinated extension\n")
        check(True,"coordinated append after CORE-07")
        higher.unlink()
        manifest=root/"docs/core-foundation/core07-overlay.json"
        data=manifest.read_bytes();manifest.write_bytes(data+b" ")
        check(False,"applied manifest tamper",True)
        manifest.write_bytes(data)
        tamper=Path(td)/"tamper.zip"
        with zipfile.ZipFile(archive) as z,zipfile.ZipFile(tamper,"w") as w:
            for item in z.infolist():
                data=z.read(item)
                if item.filename=="crates/spector-storage/migrations/0018_core07_fare_intelligence.sql":data+=b" "
                w.writestr(item,data)
        check(False,"tampered migration payload",source=tamper)
        unsafe=Path(td)/"unsafe.zip";shutil.copyfile(archive,unsafe)
        with zipfile.ZipFile(unsafe,"a") as w:w.writestr("../outside.txt","not safe")
        check(False,"traversal",source=unsafe)
        protected=Path(td)/"protected.zip";shutil.copyfile(archive,protected)
        with zipfile.ZipFile(protected,"a") as w:w.writestr(".github/workflows/custom.yml","not allowed")
        check(False,"workflow overwrite",source=protected)
    print(f"CORE-07 cumulative overlay regression: {count} checks passed")


if __name__=="__main__":
    main()
