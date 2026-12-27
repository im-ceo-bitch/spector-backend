#!/usr/bin/env python3
"""Exercise CORE-07.1 cumulative and delta preflight, including prior merge."""
import argparse
from pathlib import Path
import subprocess
import shutil
import sys
import tempfile
import zipfile

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for arg in ["baseline","core07","merge","maps","lab","cumulative","delta"]:
        p.add_argument("--"+arg,type=Path,required=True)
    a=p.parse_args()
    guard=Path(__file__).resolve().with_name("core071-overlay-guard.py")
    dg=guard.with_name("core071-delta-guard.py")
    count=0
    with tempfile.TemporaryDirectory() as tmp:
        tmp=Path(tmp)
        root=tmp/"backend";root.mkdir()
        def baseline():
            shutil.rmtree(root)
            root.mkdir()
            with zipfile.ZipFile(a.baseline) as z:
                for n in z.namelist():
                    k=n.partition("/")[2]
                    if k and not n.endswith("/"):
                        dest=root/k;dest.parent.mkdir(parents=True,exist_ok=True);dest.write_bytes(z.read(n))
        baseline()
        def apply(archive):
            with zipfile.ZipFile(archive) as z:z.extractall(root)
        def check(ok,label,archive,script,applied=False):
            nonlocal count
            res=subprocess.run([sys.executable,str(script),"--root",str(root),"--archive",str(archive)]+(["--applied"] if applied else []),capture_output=True,text=True)
            assert (res.returncode==0)==ok,(label,res.stdout,res.stderr)
            count+=1;print(label,"PASS")
        check(True,"cumulative original",a.cumulative,guard)
        check(False,"delta rejects original",a.delta,dg)
        apply(a.core07)
        check(True,"cumulative CORE-07",a.cumulative,guard)
        check(True,"delta CORE-07",a.delta,dg)
        shared=root/"crates/spector-api/src/lib.rs";before=shared.read_bytes()
        shared.write_bytes(before+b"\n// conflicting change")
        check(False,"cumulative shared conflict",a.cumulative,guard)
        check(False,"delta shared conflict",a.delta,dg)
        shared.write_bytes(before)
        apply(a.cumulative)
        check(True,"cumulative postcheck",a.cumulative,guard,True)
        check(True,"cumulative idempotence",a.cumulative,guard)
        # Reconstruct previous shared-file merge plus latest independent branch overlays.
        # This is a path-integrity fixture, not a certified merged workspace.
        baseline();apply(a.core07);apply(a.maps);apply(a.lab);apply(a.merge)
        check(False,"cumulative refuses merged shared paths",a.cumulative,guard)
        check(True,"delta accepts previous merged CORE-07",a.delta,dg)
        prior=(root/"crates/spector-api/src/mobile/intelligence.rs").read_bytes()
        apply(a.delta)
        assert prior==(root/"crates/spector-api/src/mobile/intelligence.rs").read_bytes()
        check(True,"delta postcheck preserves shared source",a.delta,dg,True)
        check(True,"delta idempotence",a.delta,dg)
        tamper=tmp/"tamper.zip"
        with zipfile.ZipFile(a.delta) as x,zipfile.ZipFile(tamper,"w") as y:
            for n in x.namelist():
                y.writestr(n,x.read(n)+(b" " if n=="crates/spector-demand/src/market_balance.rs" else b""))
        check(False,"tampered delta",tamper,dg)
        with zipfile.ZipFile(a.cumulative) as x,zipfile.ZipFile(tamper,"w") as y:
            for n in x.namelist():y.writestr(n,x.read(n))
            y.writestr("../bad","bad")
        check(False,"cumulative traversal",tamper,guard)
        with zipfile.ZipFile(a.delta) as x,zipfile.ZipFile(tamper,"w") as y:
            for n in x.namelist():y.writestr(n,x.read(n))
            y.writestr(".github/workflows/bad.yml","bad")
        check(False,"delta refuses workflow mutation",tamper,dg)
    print(f"CORE-07.1 overlay checks: {count} passed")

if __name__=="__main__":
    main()
