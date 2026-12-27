#!/usr/bin/env python3
"""Opt-in exact CORE-07 / MAPS-06 / LAB-06 integration, after both source overlays.
Review the source patches before --apply. Unknown input => no writes.
Does not fetch, deploy, modify locks, or overwrite separately customized files.
"""
import argparse,hashlib,json,subprocess,tempfile
from pathlib import Path

def digest(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def main():
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument("--apply",action="store_true");args=ap.parse_args()
    root=Path.cwd();directory=root/"docs/mobility-lab/lab-m01-integration"
    files=json.loads((directory/"merge.json").read_text())["files"]
    pending=[];unknown=[]
    for f in files:
        p=root/f["path"]
        if not p.is_file() or p.is_symlink():
            unknown.append(f["path"]);continue
        current=digest(p)
        if current==f["merged_sha256"]:continue
        match=f["inputs"].get(current)
        if not match:unknown.append(f["path"]);continue
        print(f'{f["path"]}: exact {match["side"]} input')
        pending.append((f,current,directory/match["patch"]))
    if unknown:
        print("Unknown/newer source; refusing all writes:",*unknown,sep="\n  ");return 2
    if not pending:
        print("Exact CORE-07 / MAPS-06 / LAB-06 merge already present.");return 0
    if not args.apply:
        print("Review patches, then use --apply. No writes performed.");return 2
    with tempfile.TemporaryDirectory(prefix="spector-labm01-merge-") as name:
        tmp=Path(name);patch=tmp/"pending.patch"
        patch.write_bytes(b"".join(p.read_bytes() for _,_,p in pending))
        for f,_,_ in pending:
            dst=tmp/f["path"];dst.parent.mkdir(parents=True,exist_ok=True);dst.write_bytes((root/f["path"]).read_bytes())
        subprocess.run(["git","apply","--check",str(patch)],cwd=tmp,check=True)
        subprocess.run(["git","apply",str(patch)],cwd=tmp,check=True)
        if any(digest(tmp/f["path"])!=f["merged_sha256"] for f,_,_ in pending):
            raise SystemExit("Preflight mismatch; no repository writes.")
        if any(digest(root/f["path"])!=previous for f,previous,_ in pending):
            raise SystemExit("Repository changed during preflight; no writes.")
        subprocess.run(["git","apply","--check",str(patch)],cwd=root,check=True)
        subprocess.run(["git","apply",str(patch)],cwd=root,check=True)
    if any(digest(root/f["path"])!=f["merged_sha256"] for f in files):
        raise SystemExit("Final verification failed: inspect source.")
    print("Verified all four merged source files; no other source changes.")
    return 0
if __name__=="__main__":raise SystemExit(main())
