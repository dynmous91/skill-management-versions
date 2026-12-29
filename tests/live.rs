//! Checks against the agents installed on this machine. Run on request: scripts/check.py --live, or
//! cargo test --test live -- --ignored <name>. Each uses an empty profile. No account is used and no model is asked,
//! so these say nothing about whether a model chooses the management tools by itself.
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct T(tempfile::TempDir);

impl T {
    fn p(&self, s: &str) -> PathBuf {
        self.0.path().canonicalize().unwrap().join(s)
    }
    /// The real home is needed to find the desktop app's copy of the client. The profile and catalog are separate.
    fn cmd(&self, bin: &Path, args: &[&str]) -> Command {
        let mut c = Command::new(bin);
        c.args(args).current_dir(self.p("project")).env_clear();
        for k in ["HOME", "PATH", "TMPDIR", "USER"] {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        c.env("SVM_HOME", self.p("svm")).env("CLAUDE_CONFIG_DIR", self.p("profile")).env("CODEX_HOME", self.p("profile"));
        c.env("ANTHROPIC_BASE_URL", "http://127.0.0.1:9");
        c
    }
    fn svm(&self, args: &[&str]) -> Value {
        let o = self.cmd(Path::new(env!("CARGO_BIN_EXE_svm")), &[args, &["--json"]].concat()).output().unwrap();
        serde_json::from_slice(&o.stdout).unwrap()
    }
    /// A project where version one of a skill is applied, and the path of the client.
    fn new(agent: &str) -> (T, PathBuf) {
        let t = T(tempfile::tempdir().unwrap());
        for d in ["project", "profile", "demo"] {
            fs::create_dir(t.p(d)).unwrap();
        }
        let d = t.svm(&["doctor", "--agent", agent]);
        let line = d["data"]["checks"].as_array().unwrap().iter().find_map(|c| c["detail"].as_str()?.strip_prefix(&format!("{agent}: /"))).map(str::to_owned);
        let bin = PathBuf::from(format!("/{}", line.unwrap_or_else(|| panic!("BLOCKED: {agent} is not installed here"))));
        fs::write(t.p("demo/SKILL.md"), "---\nname: svm-live-demo\ndescription: Demo.\n---\none\n").unwrap();
        let src = t.p("demo");
        let a = ["import", src.to_str().unwrap(), "--label", "v1"];
        let id = t.svm(&a)["data"]["approve"].as_str().unwrap().to_owned();
        t.svm(&[&a[..], &["--approve", &id]].concat());
        t.svm(&["init"]);
        t.svm(&["use", "svm-live-demo@v1"]);
        let id = t.svm(&["plan", "--agent", agent])["data"]["plan_id"].as_str().unwrap().to_owned();
        assert_eq!(t.svm(&["apply", "--plan", &id])["result"], "success");
        (t, bin)
    }
}

fn text(o: Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn lists_the_applied_skill(agent: &str) {
    let (t, _) = T::new(agent);
    let v = t.svm(&["observe", "--agent", agent]);
    println!("{}: {}", agent, v["data"]["client"]);
    assert_eq!((v["data"]["skills"][0]["listed"].as_bool(), v["data"]["skills"][0]["copies"].as_i64()), (Some(true), Some(1)), "{v}");
}

fn installs_and_removes_the_plugin(agent: &str) {
    let (t, bin) = T::new(agent);
    let out = t.p("plugin");
    t.svm(&["plugin", "export", "--out", out.to_str().unwrap()]);
    let run = |args: &[&str]| {
        let o = t.cmd(&bin, args).output().unwrap();
        let ok = o.status.success();
        let s = text(o);
        assert!(ok, "{args:?}: {s}");
        s
    };
    let plugin = || t.svm(&["doctor", "--agent", agent])["data"].to_string();
    run(&["plugin", "marketplace", "add", out.to_str().unwrap()]);
    run(&["plugin", if agent == "claude" { "install" } else { "add" }, "svm@svm-local"]);
    assert!(plugin().contains("management plugin is installed"), "{}", plugin());
    if agent == "claude" {
        let s = run(&["mcp", "list"]);
        // Claude Code starts a plugin's server only in a folder the user has trusted, which a test must not do for them.
        assert!(s.contains(env!("CARGO_BIN_EXE_svm")), "{s}");
    }
    let server: Value = serde_json::from_slice(&fs::read(out.join("plugins/svm/.mcp.json")).unwrap()).unwrap();
    let command = PathBuf::from(server["mcpServers"]["svm"]["command"].as_str().unwrap());
    let mut c = t.cmd(&command, &["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let ask = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "svm_status", "arguments": {"project_root": t.p("project")}}});
    writeln!(c.stdin.take().unwrap(), "{ask}").unwrap();
    let v: Value = serde_json::from_slice(&c.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(v["result"]["structuredContent"]["data"], t.svm(&["current"])["data"]);
    run(&["plugin", "remove", "svm@svm-local"]);
    run(&["plugin", "marketplace", "remove", "svm-local"]);
    assert!(!run(&["plugin", "list"]).contains("svm@svm-local"));
}

#[test]
#[ignore = "needs Claude Code"]
fn claude_lists_the_applied_skill() {
    lists_the_applied_skill("claude");
}
#[test]
#[ignore = "needs Claude Code"]
fn claude_installs_and_removes_the_plugin() {
    installs_and_removes_the_plugin("claude");
}
#[test]
#[ignore = "needs Codex"]
fn codex_lists_the_applied_skill() {
    lists_the_applied_skill("codex");
}
#[test]
#[ignore = "needs Codex"]
fn codex_installs_and_removes_the_plugin() {
    installs_and_removes_the_plugin("codex");
}
