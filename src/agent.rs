//! The agents SVM can write for: where each one looks, and how it treats duplicate names.
use crate::error::*;
use crate::project::repo_root;
use crate::skill;
use crate::tree::{clean, Tree};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    #[default]
    Codex,
    Claude,
}

pub const ALL: [Agent; 2] = [Agent::Codex, Agent::Claude];

impl Agent {
    pub fn parse(s: &str) -> Res<Agent> {
        match s {
            "codex" => Ok(Agent::Codex),
            "claude" => Ok(Agent::Claude),
            _ => Err(fail(Code::Unsupported, format!("agent \"{}\" is not supported", clean(s))).hint("--agent codex, or --agent claude")),
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Agent::Codex => "codex",
            Agent::Claude => "claude",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Agent::Codex => "Codex",
            Agent::Claude => "Claude Code",
        }
    }
    /// Recorded with every deployment. Raise the number if the way files are written changes.
    pub fn adapter(self) -> &'static str {
        match self {
            Agent::Codex => "codex-1",
            Agent::Claude => "claude-1",
        }
    }
    /// Hidden folder inside the project that holds this agent's files.
    pub fn base(self) -> &'static str {
        match self {
            Agent::Codex => ".agents",
            Agent::Claude => ".claude",
        }
    }
    pub fn skills(self) -> String {
        format!("{}/skills", self.base())
    }

    /// Other folders this agent searches for a session in `root`.
    pub fn search_dirs(self, root: &Path) -> Vec<PathBuf> {
        let mut v = vec![];
        if let Some(top) = repo_root(root) {
            v.extend(root.ancestors().skip(1).take_while(|a| a.starts_with(&top)).map(|a| a.join(self.skills())));
        }
        match self {
            Agent::Codex => {
                v.push(home().join(".agents/skills"));
                v.push(env_dir("CODEX_HOME").unwrap_or_else(|| home().join(".codex")).join("skills"));
                v.push("/etc/codex/skills".into());
            }
            Agent::Claude => v.push(self.personal()),
        }
        v
    }

    fn personal(self) -> PathBuf {
        env_dir("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home().join(".claude")).join("skills")
    }

    /// Other visible skills with this name.
    pub fn duplicates(self, root: &Path, name: &str) -> Vec<PathBuf> {
        let own = root.join(self.skills());
        let mut out = vec![];
        for d in std::iter::once(own.clone()).chain(self.search_dirs(root)) {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let same_folder = e.file_name() == name;
                if d == own && same_folder {
                    continue;
                }
                // Claude Code names a skill after its folder; Codex uses the declared name.
                let hit = match self {
                    Agent::Claude => same_folder && e.path().join("SKILL.md").is_file(),
                    Agent::Codex => (same_folder || d == own) && declared_name(&e.path()).as_deref() == Some(name),
                };
                if hit {
                    out.push(e.path());
                }
            }
        }
        out
    }

    /// The copy this agent uses instead of the project's, if there is one.
    pub fn overridden_by(self, root: &Path, name: &str) -> Option<PathBuf> {
        let p = self.personal().join(name);
        (self == Agent::Claude && p != root.join(self.skills()).join(name) && p.join("SKILL.md").is_file()).then_some(p)
    }

    pub fn duplicate_warning(self, root: &Path, name: &str, other: &Path) -> String {
        if self.overridden_by(root, name).as_deref() == Some(other) {
            return format!(
                "Claude Code will use your personal skill {} instead of this project's \"{name}\"; rename one, for example with --as <name>",
                other.display()
            );
        }
        match self {
            Agent::Codex => format!("Codex will also list another skill named \"{name}\" from {} and cannot tell them apart", other.display()),
            Agent::Claude => format!("Claude Code also finds a skill named \"{name}\" in {}", other.display()),
        }
    }

    /// Reason these exact files must not be written for this agent.
    pub fn refuses(self, t: &Tree) -> Option<String> {
        let text = String::from_utf8_lossy(t.get("SKILL.md")?);
        (self == Agent::Claude && skill::runs_on_load(&text))
            .then(|| "SKILL.md contains a command that Claude Code runs while loading the skill (!`…` or ```!)".into())
    }
}

fn env_dir(k: &str) -> Option<PathBuf> {
    std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn home() -> PathBuf {
    env_dir("HOME").unwrap_or_default()
}

fn declared_name(dir: &Path) -> Option<String> {
    let f = dir.join("SKILL.md");
    if std::fs::metadata(&f).ok()?.len() > crate::tree::MAX_FILE {
        return None;
    }
    Some(skill::parse(&std::fs::read_to_string(f).ok()?).ok()?.name)
}
