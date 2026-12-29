//! Writes the management plugin with the location of this binary. One folder serves Codex and Claude Code.
//!
//! Codex uses the .codex-plugin layout: 0.180.0-alpha.5.1 also accepts a portable root plugin.json, but then
//! ignores the local tool server, and a root plugin.json hides the working one.
use crate::agent::Agent;
use crate::error::*;
use crate::tree::{write_dir, Tree};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const SKILL: &str = include_str!("../plugin/skills/svm-status/SKILL.md");
const CODEX: &str = include_str!("../plugin/.codex-plugin/plugin.json");
const CLAUDE: &str = include_str!("../plugin/.claude-plugin/plugin.json");

/// Whether this agent has the plugin and the program it starts still exists. Reads the agent's own records.
pub fn installed(a: Agent) -> (bool, String) {
    let folders = match a {
        Agent::Claude => {
            let f = a.profile().join("plugins/installed_plugins.json");
            let v: Value = std::fs::read(f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            v["plugins"]["svm@svm-local"].as_array().into_iter().flatten().filter_map(|i| i["installPath"].as_str().map(PathBuf::from)).collect()
        }
        Agent::Codex => {
            let dir = a.profile().join("plugins/cache/svm-local/svm");
            std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>()
        }
    };
    if folders.is_empty() {
        return (true, "is not installed (optional)".into());
    }
    let program = |d: &PathBuf| -> Option<PathBuf> {
        let v: Value = serde_json::from_slice(&std::fs::read(d.join(".mcp.json")).ok()?).ok()?;
        v["mcpServers"]["svm"]["command"].as_str().map(PathBuf::from)
    };
    match folders.iter().filter_map(program).find(|p| !p.is_file()) {
        Some(_) => (false, "starts an svm program that no longer exists".into()),
        None if folders.iter().all(|d| program(d).is_none()) => (false, "is installed but its tool server is not set up".into()),
        None => (true, "is installed".into()),
    }
}

/// A local marketplace folder containing one plugin.
pub fn export(out: &Path, home: Option<&Path>) -> Res<String> {
    if out.exists() {
        return Err(fail(Code::Conflict, format!("{} already exists", out.display())).hint("choose a new folder with --out"));
    }
    let exe = std::env::current_exe()?.canonicalize()?;
    let mut server = json!({"command": exe, "args": ["mcp"]});
    if let Some(h) = home {
        server["env"] = json!({"SVM_HOME": h});
    }
    let versioned = |text: &str| -> Res<Value> {
        let mut m: Value = serde_json::from_str(text)?;
        m["version"] = env!("CARGO_PKG_VERSION").into();
        Ok(m)
    };
    let market = json!({
        "name": "svm-local", "interface": {"displayName": "SVM (local)"},
        "plugins": [{"name": "svm", "source": {"source": "local", "path": "./plugins/svm"},
            "policy": {"installation": "AVAILABLE", "authentication": "ON_INSTALL"}, "category": "Productivity"}]
    });
    let claude_market = json!({
        "name": "svm-local", "description": "Read-only view of the skill versions in a project", "owner": {"name": "SVM (local)"}, "plugins": [{"name": "svm", "source": "./plugins/svm"}]
    });
    let j = |v: &Value| serde_json::to_vec_pretty(v).unwrap();
    let files = [
        (".agents/plugins/marketplace.json", j(&market)),
        (".claude-plugin/marketplace.json", j(&claude_market)),
        ("plugins/svm/.codex-plugin/plugin.json", j(&versioned(CODEX)?)),
        ("plugins/svm/.claude-plugin/plugin.json", j(&versioned(CLAUDE)?)),
        ("plugins/svm/.mcp.json", j(&json!({"mcpServers": {"svm": server}}))),
        ("plugins/svm/skills/svm-status/SKILL.md", SKILL.as_bytes().to_vec()),
    ];
    write_dir(out, &files.into_iter().map(|(p, b)| (p.to_owned(), b)).collect::<Tree>())?;
    let o = out.canonicalize()?;
    let o = o.display();
    let mut t = format!("Wrote the plugin to {o}.\n");
    for (name, c, add) in [("Codex", "codex", "add"), ("Claude Code", "claude", "install")] {
        t.push_str(&format!(
            "\n{name}\n  Install:  {c} plugin marketplace add \"{o}\" && {c} plugin {add} svm@svm-local\n  Remove:   {c} plugin remove svm@svm-local && {c} plugin marketplace remove svm-local\n"
        ));
    }
    Ok(t)
}
