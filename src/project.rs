//! Shared project files: skills.toml (intent) and skills.lock (exact resolved inputs).
use crate::error::*;
use crate::skill::{valid_label, valid_name};
use crate::store::Store;
use crate::tree::{self, is_digest};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const RENDERER: u32 = 1;

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub version: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_edit: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    #[serde(default)]
    pub skills: BTreeMap<String, Entry>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Locked {
    /// "project" for an explicit choice, "global" for an inherited default.
    pub selected_by: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub enabled: bool,
    pub base_digest: String,
    /// Personal edit first, then project edit.
    pub edits: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_edit: Option<String>,
    pub renderer: u32,
    pub export_name: String,
    pub output_digest: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub schema: u32,
    #[serde(default)]
    pub skills: BTreeMap<String, Locked>,
}

#[derive(Clone)]
pub struct Project {
    pub id: String,
    pub alias: String,
    pub root: PathBuf,
    pub manifest_text: String,
    pub lock_text: String,
    pub manifest: Manifest,
    pub lock: Lock,
}

fn bad(file: &str, why: impl std::fmt::Display) -> Fail {
    fail(Code::Invalid, format!("{file}: {}", tree::clean(&why.to_string())))
}

pub fn parse_manifest(text: &str) -> Res<Manifest> {
    let f = "skills.toml";
    let m: Manifest = toml::from_str(text).map_err(|e| bad(f, e.message()))?;
    if m.schema != 1 {
        return Err(fail(Code::Unsupported, format!("{f}: schema {} is not supported", m.schema)));
    }
    for (a, e) in &m.skills {
        if !valid_name(a) || e.export_name.as_ref().is_some_and(|n| !valid_name(n)) {
            return Err(bad(f, format!("invalid skill name in \"{a}\"")));
        }
        if !valid_label(&e.version) {
            return Err(bad(f, format!("invalid version for {a}")));
        }
        if e.project_edit.as_ref().is_some_and(|d| !is_digest(d)) {
            return Err(bad(f, format!("invalid project_edit for {a}")));
        }
    }
    Ok(m)
}

/// A lock may come from someone else, so every field used in a path is validated here.
pub fn parse_lock(text: &str) -> Res<Lock> {
    let f = "skills.lock";
    let l: Lock = toml::from_str(text).map_err(|e| bad(f, e.message()))?;
    if l.schema != 1 {
        return Err(fail(Code::Unsupported, format!("{f}: schema {} is not supported", l.schema)));
    }
    for (a, e) in &l.skills {
        let ok = valid_name(a)
            && valid_name(&e.export_name)
            && valid_label(&e.version)
            && is_digest(&e.base_digest)
            && is_digest(&e.output_digest)
            && e.edits.len() <= 2
            && e.edits.iter().chain(&e.project_edit).all(|d| is_digest(d))
            && (e.project_edit.is_none() || e.edits.last() == e.project_edit.as_ref())
            && ["project", "global"].contains(&e.selected_by.as_str())
            && e.commit.as_ref().is_none_or(|c| c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit()));
        if !ok {
            return Err(bad(f, format!("invalid entry for {a}")));
        }
        if e.renderer != RENDERER {
            return Err(fail(Code::Unsupported, format!("{f}: {a} needs renderer {}", e.renderer)));
        }
    }
    Ok(l)
}

pub fn project_id(root: &Path) -> String {
    format!("pj_{}", &tree::sha(root.as_os_str().as_encoded_bytes())[..16])
}

/// Topmost directory considered part of this project: the Git root, or the start itself.
pub fn repo_root(start: &Path) -> Option<PathBuf> {
    start.ancestors().find(|a| a.join(".git").exists()).map(Path::to_owned)
}

pub fn find_root(explicit: Option<&Path>, cwd: &Path) -> Res<PathBuf> {
    if let Some(p) = explicit {
        let p = p.canonicalize().map_err(|e| fail(Code::Invalid, format!("{}: {e}", p.display())))?;
        if !p.join("skills.toml").is_file() {
            return Err(fail(Code::Unresolved, format!("{} is not an SVM project", p.display())).hint("svm init"));
        }
        return Ok(p);
    }
    let cwd = cwd.canonicalize()?;
    let top = repo_root(&cwd);
    let mut found = vec![];
    for a in cwd.ancestors() {
        if a.join("skills.toml").is_file() {
            found.push(a.to_owned());
        }
        // Outside a repository only the current directory counts.
        if top.is_none() || Some(a) == top.as_deref() {
            break;
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(fail(Code::Unresolved, "this directory is not an SVM project").hint("svm init, or pass --root <project>")),
        _ => {
            let l: Vec<_> = found.iter().map(|p| format!("  {}", p.display())).collect();
            Err(fail(Code::Unresolved, format!("several SVM projects contain this directory:\n{}", l.join("\n"))).hint("choose one with --root <project>"))
        }
    }
}

fn read_text(p: &Path) -> Res<String> {
    String::from_utf8(tree::read_bounded(p)?).map_err(|_| fail(Code::Invalid, format!("{} is not UTF-8", p.display())))
}

impl Project {
    pub fn load(root: &Path) -> Res<Project> {
        let manifest_text = read_text(&root.join("skills.toml"))?;
        let lp = root.join("skills.lock");
        // symlink_metadata so a dangling link is reported instead of treated as absent
        let lock_text = if fs::symlink_metadata(&lp).is_ok() { read_text(&lp)? } else { "schema = 1\n".into() };
        Ok(Project {
            id: project_id(root),
            alias: root.file_name().map_or("project".into(), |n| tree::clean(&n.to_string_lossy())),
            root: root.to_owned(),
            manifest: parse_manifest(&manifest_text)?,
            lock: parse_lock(&lock_text)?,
            manifest_text,
            lock_text,
        })
    }

    pub fn register(&self, s: &Store) -> Res<()> {
        s.db.execute("INSERT OR IGNORE INTO projects VALUES(?1,?2,?3)", rusqlite::params![self.id, self.root.to_string_lossy(), self.alias])?;
        Ok(())
    }

    /// Update one manifest entry while keeping the user's comments and ordering.
    pub fn with_entry(&self, alias: &str, e: &Entry) -> Res<String> {
        let mut doc: toml_edit::DocumentMut = self.manifest_text.parse().map_err(|e: toml_edit::TomlError| bad("skills.toml", e.message()))?;
        let skills = doc.entry("skills").or_insert_with(|| {
            let mut t = toml_edit::Table::new();
            t.set_implicit(true);
            t.into()
        });
        let table = skills.as_table_like_mut().ok_or_else(|| bad("skills.toml", "skills is not a table"))?;
        if table.get(alias).is_none() {
            table.insert(alias, toml_edit::Item::Table(toml_edit::Table::new()));
        }
        let t = table.get_mut(alias).unwrap().as_table_like_mut().ok_or_else(|| bad("skills.toml", "entry is not a table"))?;
        t.insert("source", toml_edit::value(&e.source));
        t.insert("version", toml_edit::value(&e.version));
        t.insert("enabled", toml_edit::value(e.enabled));
        for (k, v) in [("path", Some(&e.path).filter(|p| !p.is_empty())), ("export_name", e.export_name.as_ref()), ("project_edit", e.project_edit.as_ref())] {
            match v {
                Some(v) => {
                    t.insert(k, toml_edit::value(v));
                }
                None => {
                    t.remove(k);
                }
            }
        }
        let text = doc.to_string();
        parse_manifest(&text)?;
        Ok(text)
    }

    /// Reasons the lock no longer describes the manifest.
    pub fn stale(&self) -> Vec<String> {
        let mut out = vec![];
        for (a, m) in &self.manifest.skills {
            match self.lock.skills.get(a) {
                None => out.push(format!("{a} is selected in skills.toml but not locked")),
                Some(l) => {
                    let same = l.selected_by == "project"
                        && l.version == m.version
                        && l.source == m.source
                        && l.path == m.path
                        && l.enabled == m.enabled
                        && l.project_edit == m.project_edit
                        && m.export_name.as_ref().is_none_or(|n| *n == l.export_name);
                    if !same {
                        out.push(format!("{a} differs between skills.toml and skills.lock"));
                    }
                }
            }
        }
        for (a, l) in &self.lock.skills {
            if l.selected_by == "project" && !self.manifest.skills.contains_key(a) {
                out.push(format!("{a} is locked but no longer in skills.toml"));
            }
        }
        out
    }

    pub fn require_fresh(&self) -> Res<()> {
        let s = self.stale();
        if s.is_empty() {
            return Ok(());
        }
        Err(fail(Code::Unresolved, format!("the lock is out of date:\n  {}", s.join("\n  "))).data(json!({"stale": s})).hint("svm lock"))
    }

    pub fn summary(&self) -> Value {
        json!({"id": self.id, "alias": self.alias, "root": self.root})
    }
}

pub fn lock_text(l: &Lock) -> String {
    format!("# Generated by svm. Change selections with svm commands.\n{}", toml::to_string(l).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_rejects_path_escape() {
        let d = "a".repeat(64);
        let mk = |n: &str| {
            format!("schema=1\n[skills.a]\nselected_by='project'\nsource='local'\nversion='r1'\nenabled=true\nbase_digest='{d}'\nedits=[]\nrenderer=1\nexport_name='{n}'\noutput_digest='{d}'\n")
        };
        assert!(parse_lock(&mk("ok")).is_ok());
        assert!(parse_lock(&mk("../../etc")).is_err());
    }
}
