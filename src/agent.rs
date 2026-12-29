//! The agents SVM can write for: where each one looks, and how it treats duplicate names.
use crate::error::*;
use crate::project::repo_root;
use crate::skill;
use crate::tree::{clean, Tree};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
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
                v.push(self.profile().join("skills"));
                v.push("/etc/codex/skills".into());
            }
            Agent::Claude => v.extend(self.stronger()),
        }
        v
    }

    /// The user's own settings folder for this agent.
    pub fn profile(self) -> PathBuf {
        match self {
            Agent::Codex => env_dir("CODEX_HOME").unwrap_or_else(|| home().join(".codex")),
            Agent::Claude => env_dir("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home().join(".claude")),
        }
    }

    /// Folders whose skills replace a project skill with the same name, strongest first.
    fn stronger(self) -> Vec<PathBuf> {
        match self {
            Agent::Codex => vec![],
            Agent::Claude => vec![managed_claude(), self.profile().join("skills")],
        }
    }

    /// Skill folders below `dir` that this agent finds. Codex searches nested folders, Claude Code only direct children.
    fn skill_folders(self, dir: &Path) -> Vec<PathBuf> {
        let deepest = if self == Agent::Codex { 6 } else { 1 };
        let (mut out, mut todo, mut looked) = (vec![], vec![(dir.to_owned(), 0)], 0);
        while let Some((d, depth)) = todo.pop() {
            looked += 1;
            if depth > 0 && d.join("SKILL.md").is_file() {
                out.push(d);
                continue;
            }
            // The limits also end link cycles.
            if depth == deepest || looked > 5000 {
                continue;
            }
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let hidden = e.file_name().to_string_lossy().starts_with('.') && e.file_name() != ".system";
                if !hidden && e.path().is_dir() {
                    todo.push((e.path(), depth + 1));
                }
            }
        }
        out.sort();
        out
    }

    /// Codex goes by the declared name. Claude Code answers to both the declared name and the folder name.
    fn answers_to(self, dir: &Path, name: &str) -> bool {
        declared_name(dir).as_deref() == Some(name) || self == Agent::Claude && dir.file_name().is_some_and(|f| f == name)
    }

    /// Other visible skills with this name.
    pub fn duplicates(self, root: &Path, name: &str) -> Vec<PathBuf> {
        let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
        let own = root.join(self.skills());
        // The same folder can be reachable twice, for example through a link to the project's copy.
        let mut seen = BTreeSet::from([real(&own.join(name))]);
        let mut out = vec![];
        for d in std::iter::once(own).chain(self.search_dirs(root)) {
            for f in self.skill_folders(&d) {
                if self.answers_to(&f, name) && seen.insert(real(&f)) {
                    out.push(f);
                }
            }
        }
        out
    }

    /// The copy this agent uses instead of the project's, if there is one.
    pub fn overridden_by(self, root: &Path, name: &str) -> Option<PathBuf> {
        let own = root.join(self.skills()).join(name);
        self.stronger().iter().flat_map(|d| self.skill_folders(d)).find(|f| *f != own && self.answers_to(f, name))
    }

    pub fn duplicate_warning(self, root: &Path, name: &str, other: &Path) -> String {
        if self.overridden_by(root, name).as_deref() == Some(other) {
            return format!("Claude Code will use the skill {} instead of this project's \"{name}\"", other.display());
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

/// Skills an organization installs for every user of this machine.
fn managed_claude() -> PathBuf {
    if cfg!(target_os = "macos") { "/Library/Application Support/ClaudeCode/.claude/skills" } else { "/etc/claude-code/.claude/skills" }.into()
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
