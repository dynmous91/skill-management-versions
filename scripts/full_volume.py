#!/usr/bin/env python3
"""Fill a real, disposable 12 MB volume (macOS) and change a project on it: full_volume.py <svm>

The tests simulate a full disk at every write. This checks the same promises when the file system and SQLite really run
out of space. Only the image made here is ever filled.
"""
import json, os, subprocess, sys, tempfile
from collections import Counter
from pathlib import Path

svm = str(Path(sys.argv[1]).resolve())


def disk(*a):
    subprocess.run(["hdiutil", *a, "-quiet"], check=True)


with tempfile.TemporaryDirectory() as tmp:
    image, vol = f"{tmp}/small.dmg", Path(tmp, "volume")
    disk("create", "-size", "12m", "-fs", "HFS+", "-volname", "svm-test", image)
    vol.mkdir()
    disk("attach", image, "-nobrowse", "-mountpoint", str(vol))
    try:
        project, skill = vol / "project", vol / "demo"
        project.mkdir(), skill.mkdir()
        env = {"HOME": str(vol), "SVM_HOME": str(vol / "svm"), "SVM_AGENT": "claude", "PATH": "/usr/bin:/bin"}

        def run(*args):
            p = subprocess.run([svm, *args, "--json"], cwd=project, env=env, capture_output=True, text=True)
            return p.returncode, json.loads(p.stdout)

        def ok(*args):
            code, v = run(*args)
            assert code == 0, (args, v)
            return v

        for v in ("v1", "v2"):
            (skill / "SKILL.md").write_text(f"---\nname: demo\ndescription: d\n---\n" + (f"{v} rule " * 1000 + "\n") * 8)
            code, r = run("import", str(skill), "--label", v)
            ok("import", str(skill), "--label", v, "--approve", r["data"]["approve"])
        ok("init")
        ok("use", "demo@v1")
        ok("apply", "--plan", ok("plan")["data"]["plan_id"])
        copy, filler = project / ".claude/skills/demo/SKILL.md", vol / "filler"
        seen = Counter()
        for free_kb in (0, 4, 12, 24, 48, 80, 100, 120, 160, 200, 260, 400):
            old = copy.read_bytes()
            ok("use", "demo@v2" if b"v1 rule" in old else "demo@v1")
            plan = ok("plan")["data"]["plan_id"]
            intent = [(project / f).read_bytes() for f in ("skills.toml", "skills.lock")]
            st = os.statvfs(vol)
            with open(filler, "wb") as f:
                try:
                    f.write(b"x" * max(0, st.f_bavail * st.f_frsize - free_kb * 1024))
                    f.flush()
                    while free_kb == 0:
                        os.write(f.fileno(), b"x" * 4096)
                except OSError:
                    pass
            code, r = run("apply", "--plan", plan)
            try:
                filler.unlink()
            except OSError:
                filler.write_bytes(b"")
                filler.unlink()
            assert code in (0, 6, 8), r
            if code:
                assert "disk space" in (r["next"] or ""), r
            waiting = any((vol / "svm/transactions").iterdir())
            assert waiting == (code == 8), (free_kb, code, r)
            if code == 8:
                ok("recover")
            if code == 6:
                assert copy.read_bytes() == old, "a failed apply changed the files"
            text = copy.read_bytes()
            assert (b"v1 rule" in text) != (b"v2 rule" in text), "mixed content"
            assert intent == [(project / f).read_bytes() for f in ("skills.toml", "skills.lock")], "the selection moved"
            ok("restore", "--frozen")
            assert "0 corrupted" in json.dumps(ok("doctor"))
            seen[{0: "completed", 6: "refused, old files kept", 8: "stopped, then recovered"}[code]] += 1
        assert len(seen) > 1, f"the volume was never full: {seen}"
        print("; ".join(f"{n} {k}" for k, n in seen.items()))
    finally:
        disk("detach", str(vol), "-force")
