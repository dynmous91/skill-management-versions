#!/usr/bin/env python3
"""Time release builds: bench.py <svm> [<another svm>]. 100 skills with five versions each, 50 warm runs per command.

Fails when a warm p95 is above the 250 ms ceiling. Several builds are measured in turn, run by run, so background load
affects them equally. "First run" is the first after seeding; the file cache is warm, so it is not a true cold start.
"""
import os, re, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

SKILLS, VERSIONS, RUNS, CEILING = 100, 5, 50, 250


def size(d):
    return sum(f.stat().st_size for f in Path(d).rglob("*") if f.is_file())


class Bench:
    def __init__(self, svm, tmp):
        self.svm, self.dir = str(Path(svm).resolve()), Path(tmp)
        self.project = self.dir / "project"
        self.project.mkdir(parents=True)
        self.env = {"HOME": str(self.dir), "SVM_HOME": str(self.dir / "svm"), "SVM_AGENT": "codex", "PATH": "/usr/bin:/bin"}

    def run(self, *args, code=0):
        p = subprocess.run([self.svm, *args, "--json"], cwd=self.project, env=self.env, capture_output=True, text=True)
        assert p.returncode == code, (args, p.stdout, p.stderr)
        return p.stdout

    def add(self, i):
        for v in range(1, VERSIONS + 1):
            f = self.dir / f"s{i}" / "SKILL.md"
            f.parent.mkdir(exist_ok=True)
            f.write_text(f"---\nname: skill-{i}\ndescription: Skill {i}.\n---\n" + f"Rule {i} version {v}.\n" * 100)
            a = ["import", str(f.parent), "--label", f"v{v}"]
            self.run(*a, "--approve", re.search(r'"approve":"(\w+)"', self.run(*a, code=4))[1])

    def seed(self):
        self.run("init")
        self.empty = size(self.env["SVM_HOME"])
        with ThreadPoolExecutor(4) as pool:
            list(pool.map(self.add, range(SKILLS)))
        self.full = size(self.env["SVM_HOME"])
        for i in range(10):
            self.run("use", f"skill-{i}@v3")

    def ms(self, cmd):
        t = time.perf_counter()
        self.run(cmd)
        return (time.perf_counter() - t) * 1000

    def peak(self, cmd):
        flag, unit = ("-l", 1) if sys.platform == "darwin" else ("-v", 1024)
        try:
            p = subprocess.run(["/usr/bin/time", flag, self.svm, cmd], cwd=self.project, env=self.env, capture_output=True, text=True)
        except FileNotFoundError:
            return "not measured"
        m = re.search(r"(\d+)\s+maximum resident|Maximum resident.*?: (\d+)", p.stderr)
        return f"{int(m[1] or m[2]) * unit / 1e6:.1f} MB" if m else "not measured"


with tempfile.TemporaryDirectory() as tmp:
    all_ = [Bench(b, f"{tmp}/{i}") for i, b in enumerate(sys.argv[1:])]
    slow = False
    for b in all_:
        b.seed()
    for cmd in ("list", "current"):
        first = [b.ms(cmd) for b in all_]
        times = [[] for _ in all_]
        for _ in range(RUNS):
            for b, t in zip(all_, times):
                t.append(b.ms(cmd))
        for i, (b, t) in enumerate(zip(all_, times)):
            t.sort()
            p95 = t[int(RUNS * 0.95) - 1]
            slow |= p95 > CEILING
            name = f"build {i + 1} " if len(all_) > 1 else ""
            print(f"{name}{cmd}: p95 {p95:.1f} ms, median {t[RUNS // 2]:.1f} ms, first run {first[i]:.1f} ms, peak {b.peak(cmd)}")
    for i, b in enumerate(all_):
        print(f"{f'build {i + 1} ' if len(all_) > 1 else ''}disk: {(b.full - b.empty) / 1e6:.1f} MB for {SKILLS * VERSIONS} versions")
    sys.exit(slow)
