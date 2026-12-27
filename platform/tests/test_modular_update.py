import hashlib
import importlib.util
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

spec=importlib.util.spec_from_file_location("guard", Path(__file__).resolve().parents[1]/"tools/modular_update.py")
g=importlib.util.module_from_spec(spec); spec.loader.exec_module(g)

class TestGuard(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(); self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)/"repo"; self.root.mkdir()
        (self.root/"Cargo.toml").write_text("[workspace]\n")
        (self.root/"platform/contracts").mkdir(parents=True)
        (self.root/"platform/contracts/modular-architecture.json").write_text(json.dumps({"architecture":g.ARCHITECTURE}))
        for owner in g.OWNERS:
            (self.root/owner).mkdir()
            (self.root/owner/"item.txt").write_bytes(b"original")
        self.index=0
    def archive(self, owner="core", changes=None, extras=None, revision="base", filename=None):
        self.index+=1
        p=Path(self.tmp.name)/(filename or f"spector-backend-update-{owner}-{self.index}.zip")
        changes=changes or [(f"{owner}/item.txt",b"original",b"new")]
        doc={"schema":g.SCHEMA,"architecture":g.ARCHITECTURE,"owner":owner,"source_revision":revision,
             "changes":[dict(path=n,before=g.digest(a) if a is not None else None,after=g.digest(b) if b is not None else None) for n,a,b in changes]}
        with zipfile.ZipFile(p,"w") as z:
            z.writestr(g.MANIFEST,json.dumps(doc))
            for n,a,b in changes:
                if b is not None:z.writestr(n,b)
            for n,b in (extras or {}).items():z.writestr(n,b)
        return p
    def unchanged(self):
        for o in g.OWNERS:self.assertEqual((self.root/o/"item.txt").read_bytes(),b"original")
    def test_disjoint(self):
        a=self.archive("core"); b=self.archive("maps"); c=self.archive("labs")
        g.apply(self.root,[a,b,c],False);self.unchanged()
        g.apply(self.root,[a,b,c],True)
        for o in g.OWNERS:self.assertEqual((self.root/o/"item.txt").read_bytes(),b"new")
        self.assertFalse(g.preflight(self.root,[a,b,c]))
    def test_cross_owner(self):
        with self.assertRaises(ValueError):g.apply(self.root,[self.archive(changes=[("maps/item.txt",b"original",b"x")])],True)
        self.unchanged()
    def test_root_lock(self):
        with self.assertRaises(ValueError):g.apply(self.root,[self.archive(changes=[("Cargo.lock",None,b"x")])],True)
    def test_stale_batch(self):
        with self.assertRaises(ValueError):g.apply(self.root,[self.archive(),self.archive("maps",[("maps/item.txt",b"obsolete",b"x")])],True)
        self.unchanged()
    def test_legacy(self):
        p=Path(self.tmp.name)/"spector-backend-update-lab-01-06-cumulative.zip"
        with zipfile.ZipFile(p,"w") as z:z.writestr("Cargo.lock","old")
        with self.assertRaises(ValueError):g.apply(self.root,[p],True)
        self.unchanged()
    def test_undeclared_member(self):
        with self.assertRaises(ValueError):g.apply(self.root,[self.archive(extras={"core/undeclared.txt":b"x"})],True)
    def test_traversal(self):
        with self.assertRaises(ValueError):g.apply(self.root,[self.archive(changes=[("core/../maps/item.txt",None,b"x")])],True)
        self.unchanged()
    def test_symlink_parent(self):
        (self.root/"core"/"link").symlink_to(self.root/"maps",target_is_directory=True)
        with self.assertRaises(ValueError):g.apply(self.root,[self.archive(changes=[("core/link/item.txt",b"original",b"x")])],True)
        self.unchanged()
    def test_delete_requires_pr(self):
        p=self.archive(changes=[("core/item.txt",b"original",None),("core/fresh.txt",None,b"fresh")])
        with self.assertRaises(ValueError): g.apply(self.root,[p],True)
        self.unchanged()
        self.assertFalse((self.root/"core/fresh.txt").exists())
    def test_create(self):
        p=self.archive(changes=[("core/fresh.txt",None,b"fresh")])
        g.apply(self.root,[p],True)
        self.assertEqual((self.root/"core/fresh.txt").read_bytes(),b"fresh")
        self.assertFalse(g.preflight(self.root,[p]))
    def test_case_alias(self):
        with self.assertRaises(ValueError):g.apply(self.root,[self.archive(changes=[("core/item.txt",b"original",b"x"),("core/ITEM.txt",None,b"y")])],True)
    def test_tampering(self):
        p=self.archive()
        with zipfile.ZipFile(p) as z:m=z.read(g.MANIFEST)
        with zipfile.ZipFile(p,"w") as z:z.writestr(g.MANIFEST,m);z.writestr("core/item.txt","tampered")
        with self.assertRaises(ValueError):g.apply(self.root,[p],True)
        self.unchanged()

if __name__=="__main__":unittest.main()
