#!/usr/bin/env python3
"""Run every check and write one readable report.

  scripts/check.py                 all jobs except the live clients
  scripts/check.py --jobs lint,unit
  scripts/check.py --live          also ask installed agents which skills they list (no account, no model)

Everything is compiled once. The jobs are independent and then run at the same time, except the timing job, which runs
alone so the others cannot distort it. Exit status: 0 only if nothing failed or was blocked.
"""
import argparse, json, os, platform, re, shutil, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OFFLINE = "(version 1)(allow default)(deny network*)"
TEST_SWITCHES = [b"SVM_FAULT_AT", b"SVM_FULL_AT", b"SVM_TEST_BASE", b"SVM_TEST_FIXTURES"]


def sh(cmd, **kw):
    t = time.time()
    p = subprocess.run(cmd, cwd=ROOT, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, **kw)
    return p.returncode, p.stdout, time.time() - t


def result(status, detail="", counts="", seconds=0.0):
    return {"status": status, "counts": counts, "seconds": round(seconds, 1), "detail": detail.strip()}


def simple(cmd):
    code, out, s = sh(cmd)
    return result("failed" if code else "passed", out[-3000:] if code else "", "", s)


def tests(binary, *args, offline=False):
    cmd = [binary, *args]
    if offline:
        if not shutil.which("sandbox-exec"):
            return result("blocked", "sandbox-exec is not available, so socket access could not be denied")
        cmd = ["sandbox-exec", "-p", OFFLINE, *cmd]
    code, out, s = sh(cmd)
    n = {k: sum(int(x) for x in re.findall(rf"(\d+) {k}", out)) for k in ("passed", "failed", "ignored")}
    counts = f"{n['passed']} passed, {n['failed']} failed, {n['ignored']} skipped"
    if code == 0 and n["passed"]:
        return result("passed", "", counts, s)
    status = "blocked" if "BLOCKED:" in out else "failed"
    return result(status, out[out.find("failures:"):][:3000], counts, s)


def release():
    code, out, s = sh(["cargo", "build", "--release", "--locked"])
    if code:
        return result("failed", out[-3000:], "", s)
    data = (ROOT / "target/release/svm").read_bytes()
    found = [x.decode() for x in TEST_SWITCHES if x in data]
    return result("failed" if found else "passed", f"test switches in the release build: {found}" if found else "", "no test switches found", s)


def versions():
    v = re.search(r'^version = "(.+)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
    lock = re.search(r'name = "svm"\nversion = "(.+)"', (ROOT / "Cargo.lock").read_text())[1]
    said = {"Cargo.toml": v, "Cargo.lock": lock}
    for p in (".claude-plugin", ".codex-plugin"):
        said[f"plugin/{p}"] = json.loads((ROOT / "plugin" / p / "plugin.json").read_text())["version"]
    log = ROOT / "CHANGELOG.md"
    said["CHANGELOG.md"] = (re.search(r"^## (\S+)", log.read_text(), re.M) or [0, "none"])[1] if log.exists() else "missing"
    said["svm --version"] = sh(["target/debug/svm", "--version"])[1].split()[-1]
    # A tag on this commit must match. Older tags, including the frozen baseline, are left alone.
    for tag in sh(["git", "tag", "--points-at", "HEAD"])[1].split():
        if not sh(["git", "status", "--porcelain"])[1]:
            said[f"tag {tag}"] = tag.removeprefix("v")
    wrong = {k: x for k, x in said.items() if x != v}
    return result("failed" if wrong else "passed", f"expected {v}, but {wrong}" if wrong else "", f"{v} in {len(said)} places")


def timing():
    code, out, s = sh([sys.executable, "scripts/bench.py", "target/release/svm"])
    return result("failed" if code else "passed", out if code else "", out.strip() if not code else "", s)


def full_volume():
    if sys.platform != "darwin":
        return result("skipped", "", "needs macOS disk images")
    code, out, s = sh([sys.executable, "scripts/full_volume.py", "target/debug/svm"])
    return result("failed" if code else "passed", out[-3000:] if code else "", "" if code else out.strip(), s)


def build():
    code, out, s = sh(["cargo", "test", "--locked", "--no-run", "--message-format=json-render-diagnostics"])
    if code:
        return None, result("failed", out[-3000:], "", s)
    bins = {}
    for line in out.splitlines():
        if line.startswith("{"):
            m = json.loads(line)
            if m.get("executable") and m["profile"]["test"]:
                bins["unit" if m["target"]["kind"] == ["bin"] else m["target"]["name"]] = m["executable"]
    return bins, result("passed", "", "", s)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--jobs")
    a.add_argument("--live", action="store_true")
    a.add_argument("--out", default="target/check-report.md")
    a = a.parse_args()
    bins, built = build()
    done = {"build": built}
    if bins:
        jobs = {
            "format": lambda: simple(["cargo", "fmt", "--check"]),
            "lint": lambda: simple(["cargo", "clippy", "--locked", "--all-targets", "--", "-D", "warnings"]),
            "versions": versions,
            "unit": lambda: tests(bins["unit"]),
            "offline-codex": lambda: tests(bins["codex"], offline=True),
            "offline-claude": lambda: tests(bins["claude"], offline=True),
            "full-volume": full_volume,
            "network": lambda: tests(bins["network"]),
            "release": release,
        }
        live = lambda: tests(bins["live"], "--ignored") if a.live else result("skipped", "", "run with --live")
        if "live" in bins:
            jobs["live-agents"] = live
        want = set(a.jobs.split(",")) if a.jobs else {*jobs, "performance"}
        if unknown := want - {*jobs, "performance"}:
            sys.exit(f"unknown jobs: {sorted(unknown)}")
        with ThreadPoolExecutor() as pool:
            running = {k: pool.submit(f) for k, f in jobs.items() if k in want}
            done |= {k: f.result() for k, f in running.items()}
        done |= {k: result("skipped", "", "not requested") for k in jobs if k not in want}
        if "performance" in want:
            if "release" not in want:
                done["release"] = release()
            ok = done["release"]["status"] == "passed"
            done["performance"] = timing() if ok else result("blocked", "there is no release build to measure")
        else:
            done["performance"] = result("skipped", "", "not requested")
    commit = sh(["git", "rev-parse", "HEAD"])[1].strip()
    dirty = bool(sh(["git", "status", "--porcelain"])[1])
    lines = ["# SVM check report", "",
             f"- Commit: `{commit}`{' with uncommitted changes' if dirty else ''}",
             f"- System: {platform.platform()} {platform.machine()}",
             f"- Toolchain: {sh(['rustc', '--version'])[1].strip()}",
             f"- Finished: {time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())}", "",
             "| Suite | Result | Details | Seconds |", "|---|---|---|---|"]
    lines += [f"| {k} | {r['status']} | {r['counts'].replace(chr(10), '<br>')} | {r['seconds']} |" for k, r in done.items()]
    for k, r in done.items():
        if r["detail"]:
            lines += ["", f"## {k}", "", "```text", r["detail"], "```"]
    text = "\n".join(lines) + "\n"
    out = ROOT / a.out
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(text)
    out.with_suffix(".json").write_text(json.dumps({"commit": commit, "dirty": dirty, "suites": done}, indent=1))
    print(text)
    sys.exit(any(r["status"] in ("failed", "blocked") for r in done.values()))


main()
