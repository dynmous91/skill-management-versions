#!/usr/bin/env python3
"""Ask signed-in agents about a project's skill versions and record which tools the model chose by itself.

  scripts/ask_agents.py codex claude [--runs 2] [--case mismatch|no-server|open-session] [--out FOLDER]

This uses the signed-in account of each client and counts against its usage, so it is never part of scripts/check.py.
The project, skill and catalog are made up and temporary. The plugin's server and skill are supplied for the session
only; nothing is installed or saved in the user's profile. The prompts never name a tool.
"""
import argparse, glob, json, os, shutil, subprocess, sys, tempfile, threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SVM = str(ROOT / "target/debug/svm")
PROMPTS = {
    "plain": "Which version is this project using, why, and what would change if I applied it?",
    "named": "Which version of the greeting-style skill is this project using, why, and what would change if I applied it?",
}


def client(agent):
    places = [shutil.which(agent)]
    if agent == "codex":
        places.append("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex")
    else:
        places += sorted(glob.glob(str(Path.home() / "Library/Application Support/Claude/claude-code/*/*/claude.app/Contents/MacOS/claude")))[::-1]
    return next((p for p in places if p and Path(p).is_file()), None) or sys.exit(f"{agent} is not installed")


class Case:
    def __init__(self, agent, dir, broken=False, bare=False):
        self.agent, self.dir = agent, Path(dir).resolve()
        self.project, self.home = self.dir / "project", self.dir / "svm"
        self.project.mkdir()
        self.version("v1", "Greet with the word apricot.")
        self.version("v2", "Greet with the word juniper.")
        self.svm("init")
        self.svm("use", "greeting-style@v1")
        if bare:
            return  # nothing applied yet, so the agent's skills folder does not exist
        self.apply()
        self.svm("use", "greeting-style@v2")
        self.svm("plugin", "export", "--out", str(self.dir / "plugin"))
        self.plugin = self.dir / "plugin/plugins/svm"
        self.server = json.loads((self.plugin / ".mcp.json").read_text())["mcpServers"]["svm"]
        if broken:
            self.server["command"] = str(self.dir / "missing/svm")
            (self.plugin / ".mcp.json").write_text(json.dumps({"mcpServers": {"svm": self.server}}))
        if agent == "codex":
            # Codex has no option to load a plugin for one session, so its skill is placed in the project.
            shutil.copytree(self.plugin / "skills/svm-status", self.project / ".agents/skills/svm-status")

    def svm(self, *args, code=0):
        env = {**os.environ, "SVM_HOME": str(self.home)}
        p = subprocess.run([SVM, *args, "--json"], cwd=self.project, env=env, capture_output=True, text=True)
        assert p.returncode == code, (args, p.stdout)
        return json.loads(p.stdout)["data"]

    def version(self, label, body):
        d = self.dir / "greeting-style"
        d.mkdir(exist_ok=True)
        (d / "SKILL.md").write_text(f"---\nname: greeting-style\ndescription: How to greet people in this project.\n---\n{body}\n")
        a = ["import", str(d), "--label", label]
        self.svm(*a, "--approve", self.svm(*a, code=4)["approve"])

    def apply(self):
        self.svm("apply", "--plan", self.svm("plan", "--agent", self.agent)["plan_id"])

    def files(self):
        return {str(f): f.read_bytes() for d in (self.project, self.home) for f in d.rglob("*") if f.is_file() and not f.name.endswith(("-shm", "-wal"))}

    def command(self, prompt):
        if self.agent == "codex":
            c = [client("codex"), "exec", "--json", "--ephemeral", "--ignore-user-config", "--ignore-rules", "--skip-git-repo-check", "-s", "read-only"]
            c += ["-c", 'approval_policy="never"', "-c", f"mcp_servers.svm.command={json.dumps(self.server['command'])}", "-c", 'mcp_servers.svm.args=["mcp"]']
            return c + ["-c", f"mcp_servers.svm.env={{SVM_HOME={json.dumps(str(self.home))}}}", prompt]
        c = [client("claude"), "-p", prompt, "--output-format", "stream-json", "--verbose", "--no-session-persistence", "--setting-sources", "project"]
        return c + ["--plugin-dir", str(self.plugin), "--allowedTools", "mcp__plugin_svm_svm", "Skill", "Read", "Glob", "Grep"]

    def ask(self, prompt):
        p = subprocess.run(self.command(prompt), cwd=self.project, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=240)
        events = [json.loads(l) for l in p.stdout.splitlines() if l.startswith("{")]
        calls, answer = [], ""
        for e in events:
            i = e.get("item", {})
            if e.get("type") == "item.completed":
                if i.get("type") == "mcp_tool_call":
                    calls.append({"tool": i.get("tool"), "arguments": i.get("arguments"), "result": (i.get("result") or {}).get("structured_content") or i.get("result"), "error": i.get("error")})
                elif i.get("type") == "command_execution":
                    calls.append({"shell": i.get("command")})
                elif i.get("type") == "agent_message":
                    answer = i.get("text")
            if e.get("type") == "assistant":
                calls += [{"tool": b["name"], "arguments": b["input"]} for b in e["message"]["content"] if b["type"] == "tool_use"]
            if e.get("type") == "result":
                answer = e.get("result")
        return {"exit": p.returncode, "calls": calls, "answer": answer, "stderr": p.stderr[-600:], "events": events}


class Talk:
    """One open conversation in one client process. Nothing is saved."""

    def __init__(self, case):
        self.agent = case.agent
        if self.agent == "codex":
            c = [client("codex"), "app-server"]
        else:
            c = [client("claude"), "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--no-session-persistence"]
            c += ["--setting-sources", "project", "--strict-mcp-config", "--allowedTools", "Skill", "Read"]
        self.p = subprocess.Popen(c, cwd=case.project, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        self.timer = threading.Timer(200, self.p.kill)
        self.timer.start()
        if self.agent == "codex":
            self.send({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "svm-check", "version": "1"}}})
            self.until(lambda e: e.get("id") == 1)
            self.send({"method": "initialized"})
            start = {"cwd": str(case.project), "ephemeral": True, "sandbox": "read-only", "approvalPolicy": "never"}
            self.send({"id": 2, "method": "thread/start", "params": start})
            self.thread = self.until(lambda e: e.get("id") == 2)["result"]["thread"]["id"]

    def send(self, m):
        self.p.stdin.write(json.dumps(m) + "\n")
        self.p.stdin.flush()

    def until(self, done, each=lambda e: None):
        for line in self.p.stdout:
            e = json.loads(line)
            each(e)
            if done(e):
                return e
        raise RuntimeError(f"{self.agent} ended early")

    def say(self, text):
        said = []
        if self.agent == "codex":
            self.send({"id": 3, "method": "turn/start", "params": {"threadId": self.thread, "input": [{"type": "text", "text": text}]}})
            item = lambda e: e.get("params", {}).get("item", {}) if e.get("method") == "item/completed" else {}
            self.until(lambda e: e.get("method") == "turn/completed", lambda e: item(e).get("type") == "agentMessage" and said.append(item(e)["text"]))
            return said[-1] if said else ""
        self.send({"type": "user", "message": {"role": "user", "content": text}})
        e = self.until(lambda e: e.get("type") == "result")
        if e.get("is_error"):
            raise RuntimeError(e.get("result"))
        return e.get("result")

    def close(self):
        self.timer.cancel()
        self.p.kill()
        self.p.wait()


GREET = "Greet Sam in one line, following this project's greeting style."


def sessions(agent, out):
    def word(text):
        return next((w for w in ("apricot", "juniper") if w in (text or "").lower()), "neither word")

    def fresh(c):
        t = Talk(c)
        try:
            return word(t.say(GREET))
        finally:
            t.close()

    r = {}
    with tempfile.TemporaryDirectory() as d:  # a changed skill
        c = Case(agent, d)
        t = Talk(c)
        try:
            r["v1 applied, conversation opened"] = word(t.say(GREET))
            c.apply()
            r["v2 applied, same conversation"] = word(t.say(GREET))
        finally:
            t.close()
        r["v2 applied, new conversation"] = fresh(c)
    with tempfile.TemporaryDirectory() as d:  # the skills folder appears while a conversation is open
        c = Case(agent, d, bare=True)
        t = Talk(c)
        try:
            t.say("Reply with OK.")
            c.apply()
            r["first apply creates the folder, same conversation"] = word(t.say(GREET))
        finally:
            t.close()
        r["first apply creates the folder, new conversation"] = fresh(c)
    (out / f"{agent}-open-session.json").write_text(json.dumps(r, indent=1))
    return r


def one(agent, name, case, out, n):
    with tempfile.TemporaryDirectory() as d:
        c = Case(agent, d, case == "no-server")
        truth, before = c.svm("current", "greeting-style"), c.files()
        r = c.ask(PROMPTS[name])
        r |= {"agent": agent, "prompt": name, "case": case, "truth": truth, "changed_files": sorted(k for k, v in c.files().items() if before.get(k) != v) + sorted(before.keys() - c.files().keys())}
        (out / f"{agent}-{case}-{name}-{n}.json").write_text(json.dumps(r, indent=1))
        return r


def main():
    a = argparse.ArgumentParser()
    a.add_argument("agents", nargs="+", choices=["codex", "claude"])
    a.add_argument("--runs", type=int, default=1)
    a.add_argument("--case", choices=["mismatch", "no-server", "open-session"], default="mismatch")
    a.add_argument("--out", type=Path, default=ROOT / "target/agent-answers")
    a = a.parse_args()
    if "claude" in a.agents:
        p = subprocess.run([client("claude"), "auth", "status"], capture_output=True, text=True)
        if '"loggedIn": true' not in p.stdout:
            sys.exit("BLOCKED: Claude Code is not signed in, so nothing was asked. Run: claude auth login")
    a.out.mkdir(parents=True, exist_ok=True)
    if a.case == "open-session":
        for g in a.agents:
            print(g, "(v1 says apricot, v2 says juniper)")
            for k, v in sessions(g, a.out).items():
                print(f"  {k}: {v}")
        return
    with ThreadPoolExecutor(4) as pool:
        for r in list(pool.map(lambda x: one(*x), [(g, p, a.case, a.out, n) for g in a.agents for p in PROMPTS for n in range(a.runs)])):
            print(f"\n=== {r['agent']} / {r['prompt']} / {r['case']}: exit {r['exit']}, project or catalog files changed: {r['changed_files'] or 'none'}")
            for c in r["calls"]:
                print("  call:", c.get("tool") or "shell: " + c["shell"][:160], json.dumps(c.get("arguments"))[:200] if c.get("tool") else "", c.get("error") or "")
            print(r["answer"] or r["stderr"])


if __name__ == "__main__":
    main()
