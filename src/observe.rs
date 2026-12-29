//! Asks an installed client which skills it finds. No account is used and no model is called.
use crate::agent::{home, Agent};
use crate::error::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const BUNDLED_CODEX: &str = "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex";

pub fn binary(agent: Agent, config: &Value) -> Res<PathBuf> {
    let key = format!("{}_bin", agent.key());
    if let Some(p) = config[&key].as_str() {
        return Ok(p.into());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut places: Vec<PathBuf> = std::env::split_paths(&path).map(|d| d.join(agent.key())).collect();
    match agent {
        Agent::Codex => places.push(BUNDLED_CODEX.into()),
        Agent::Claude => {
            places.extend(std::env::var_os("CLAUDE_CODE_EXECPATH").map(PathBuf::from));
            places.push(home().join(".claude/local/claude"));
            places.extend(desktop_claude());
        }
    }
    places
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| fail(Code::Unsupported, format!("{} was not found", agent.title())).hint(format!("set {key} in ~/.svm/config.toml")))
}

/// Copies kept by the Claude desktop app, newest version first.
fn desktop_claude() -> Vec<PathBuf> {
    let dirs = |p: PathBuf| std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let mut v = dirs(home().join("Library/Application Support/Claude/claude-code"));
    let number = |p: &PathBuf| -> Vec<u64> { p.file_name().unwrap_or_default().to_string_lossy().split('.').map(|n| n.parse().unwrap_or(0)).collect() };
    v.sort_by_key(|p| std::cmp::Reverse(number(p)));
    v.into_iter().flat_map(dirs).map(|p| p.join("claude.app/Contents/MacOS/claude")).collect()
}

pub struct Seen {
    pub client: String,
    /// Skill name, and its file when the client reports one.
    pub skills: Vec<(String, Option<PathBuf>)>,
}

pub fn observe(agent: Agent, bin: &Path, root: &Path, scratch: &Path) -> Res<Seen> {
    match agent {
        Agent::Codex => codex(bin, root, scratch),
        Agent::Claude => claude(bin, root, scratch),
    }
}

/// First output line that `pick` accepts, within a time limit. The process is always stopped.
fn first(mut child: Child, input: &[Value], pick: fn(&Value) -> bool) -> Res<Option<Value>> {
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&l) {
                if pick(&v) && tx.send(v).is_err() {
                    break;
                }
            }
        }
    });
    let sent = match child.stdin.as_mut() {
        Some(i) => input.iter().try_for_each(|m| writeln!(i, "{m}")),
        None => Ok(()),
    };
    let reply = rx.recv_timeout(Duration::from_secs(20)).ok();
    let _ = child.kill();
    let _ = child.wait();
    sent?;
    Ok(reply)
}

/// Claude Code prints its skills before it contacts any service. It starts in an empty folder and reads the project
/// as an additional directory, because starting inside the project would run hooks from its settings.
fn claude(bin: &Path, root: &Path, scratch: &Path) -> Res<Seen> {
    let (cwd, profile) = (scratch.join("empty"), scratch.join("profile"));
    std::fs::create_dir_all(&cwd)?;
    std::fs::create_dir_all(&profile)?;
    let mut c = Command::new(bin);
    // Nothing from the caller's environment may supply an account, a key or a provider.
    c.env_clear();
    for k in ["HOME", "PATH", "TMPDIR", "LANG", "USER"] {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
    let child = c
        .args(["-p", "hi", "--output-format", "stream-json", "--verbose", "--no-session-persistence", "--strict-mcp-config", "--add-dir"])
        .arg(root)
        .current_dir(&cwd)
        .env("CLAUDE_CONFIG_DIR", &profile)
        // An address that refuses connections, so a request cannot leave the machine.
        .env("ANTHROPIC_BASE_URL", "http://127.0.0.1:9")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let v = first(child, &[], |v| v["subtype"] == "init")?.ok_or_else(|| fail(Code::Unsupported, "Claude Code did not report its skills"))?;
    let list = v["skills"].as_array().ok_or_else(|| fail(Code::Unsupported, "this Claude Code version does not report its skills"))?;
    Ok(Seen {
        client: format!("Claude Code {}", v["claude_code_version"].as_str().unwrap_or("(unknown version)")),
        skills: list.iter().filter_map(|s| Some((s.as_str()?.to_owned(), None))).collect(),
    })
}

/// Ask a fresh Codex app server which skills it finds for this project, with an empty profile.
fn codex(bin: &Path, root: &Path, scratch: &Path) -> Res<Seen> {
    let version = Command::new(bin).arg("--version").env("CODEX_HOME", scratch).output()?;
    let client = String::from_utf8_lossy(&version.stdout).trim().to_owned();
    let child = Command::new(bin)
        .arg("app-server")
        .current_dir(root)
        .env("CODEX_HOME", scratch)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let ask = [
        json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "svm", "version": env!("CARGO_PKG_VERSION")}}}),
        json!({"method": "initialized"}),
        json!({"id": 2, "method": "skills/list", "params": {"cwds": [root], "forceReload": true}}),
    ];
    let v = first(child, &ask, |v| v["id"] == 2)?.ok_or_else(|| fail(Code::Unsupported, format!("{client} did not report its skills")))?;
    let list = v["result"]["data"][0]["skills"].as_array().ok_or_else(|| fail(Code::Unsupported, format!("{client} returned an unexpected skill list")))?;
    let skills = list
        .iter()
        .filter(|s| s["enabled"] != false)
        .filter_map(|s| Some((s["name"].as_str()?.to_owned(), Some(PathBuf::from(s["path"].as_str()?)))))
        .collect();
    Ok(Seen { client, skills })
}
