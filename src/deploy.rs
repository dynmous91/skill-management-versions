//! Every write into a project goes through here: locked, journaled, verified and recoverable.
use crate::agent::Agent;
use crate::error::*;
use crate::project::*;
use crate::resolve;
use crate::store::*;
use crate::tree::{self, digest, short, Tree};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Lets tests stop the process at every persistent write. Absent from release builds.
fn fault() {
    #[cfg(debug_assertions)]
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(1);
        let n = N.fetch_add(1, Ordering::SeqCst);
        if std::env::var("SVM_FAULT_AT").ok().and_then(|v| v.parse().ok()) == Some(n) {
            std::process::exit(99);
        }
    }
}

// ---- locking and journals

pub struct Guard(#[allow(dead_code)] fs::File);

pub fn lock_project(s: &Store, pid: &str) -> Res<Guard> {
    let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(s.home.join("locks").join(pid))?;
    f.try_lock().map_err(|_| fail(Code::Conflict, "another svm command is changing this project").hint("wait for it to finish and retry"))?;
    Ok(Guard(f))
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Op {
    name: String,
    from: Option<String>,
    to: Option<String>,
    alias: String,
    version: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct FileChange {
    name: String,
    before: Option<String>,
    after: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Work {
    Selection { files: Vec<FileChange> },
    Apply { ops: Vec<Op>, renamed: bool, n: i64, gen_kind: String, manifest: String, lock: String, plan: String },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Journal {
    id: String,
    project_id: String,
    root: PathBuf,
    #[serde(default)]
    agent: Agent,
    work: Work,
}

fn save_journal(s: &Store, j: &Journal) -> Res<()> {
    let dir = s.home.join("transactions").join(&j.id);
    fs::create_dir_all(&dir)?;
    fault();
    tree::write_atomic(&dir.join("journal.json"), &serde_json::to_vec_pretty(j)?)?;
    fault();
    Ok(())
}

fn finish(s: &Store, j: &Journal) -> Res<()> {
    fs::remove_dir_all(s.home.join("transactions").join(&j.id))?;
    fault();
    Ok(())
}

fn journals(s: &Store) -> Res<Vec<Journal>> {
    let mut v = vec![];
    for e in fs::read_dir(s.home.join("transactions"))? {
        let p = e?.path().join("journal.json");
        if p.is_file() {
            v.push(serde_json::from_slice(&fs::read(&p)?)?);
        }
    }
    Ok(v)
}

pub fn pending(s: &Store, pid: &str) -> Res<bool> {
    Ok(journals(s)?.iter().any(|j| j.project_id == pid))
}

fn require_settled(s: &Store, pid: &str) -> Res<()> {
    if pending(s, pid)? {
        return Err(fail(Code::RecoveryRequired, "an earlier change to this project was interrupted").hint("svm recover"));
    }
    Ok(())
}

// ---- selection files

fn current_text(p: &Path) -> Res<Option<String>> {
    match fs::symlink_metadata(p) {
        Err(_) => Ok(None),
        Ok(_) => Ok(Some(String::from_utf8_lossy(&tree::read_bounded(p)?).into_owned())),
    }
}

/// Replace skills.toml and skills.lock together. Returns false when nothing changed.
pub fn write_selection(s: &Store, p: &Project, manifest: &str, lock: &str) -> Res<bool> {
    let _g = lock_project(s, &p.id)?;
    require_settled(s, &p.id)?;
    parse_manifest(manifest)?;
    parse_lock(lock)?;
    let files = [("skills.toml", manifest, &p.manifest_text), ("skills.lock", lock, &p.lock_text)];
    let mut changes = vec![];
    for (name, after, loaded) in files {
        let before = current_text(&p.root.join(name))?;
        if before.as_ref().is_some_and(|b| b != loaded) {
            return Err(fail(Code::Conflict, format!("{name} changed while this command was running")).hint("review it and retry"));
        }
        if before.as_deref() != Some(after) {
            changes.push(FileChange { name: name.into(), before, after: after.into() });
        }
    }
    if changes.is_empty() {
        return Ok(false);
    }
    p.register(s)?;
    s.db.execute("INSERT INTO selection_history(project_id,manifest,lock,created) VALUES(?1,?2,?3,?4)", params![p.id, p.manifest_text, p.lock_text, s.now()?])?;
    let j = Journal { id: new_id("tx"), project_id: p.id.clone(), root: p.root.clone(), agent: Agent::default(), work: Work::Selection { files: changes } };
    save_journal(s, &j)?;
    recover_one(s, &j)?;
    Ok(true)
}

pub fn undo(s: &Store, p: &Project) -> Res<Project> {
    let row: Option<(String, String)> =
        s.db.query_row("SELECT manifest,lock FROM selection_history WHERE project_id=?1 ORDER BY id DESC LIMIT 1", [&p.id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
    let (m, l) = row.ok_or_else(|| fail(Code::Unresolved, "no earlier selection is recorded for this project"))?;
    write_selection(s, p, &m, &l)?;
    Project::load(&p.root)
}

// ---- observing the project

fn skills_dir(root: &Path, a: Agent) -> PathBuf {
    root.join(a.skills())
}
fn txn_dir(root: &Path, a: Agent, id: &str) -> PathBuf {
    // Beside the skills folder, so it shares a filesystem but is not searched by the agent.
    root.join(a.base()).join(".svm-txn").join(id)
}

fn check_dirs(root: &Path, a: Agent) -> Res<()> {
    for d in [a.base().to_owned(), a.skills(), format!("{}/.svm-txn", a.base())] {
        if let Ok(m) = fs::symlink_metadata(root.join(&d)) {
            if !m.is_dir() {
                return Err(fail(Code::Conflict, format!("{d} is a link or file, not a folder")).hint("svm only writes to real folders inside the project"));
            }
        }
    }
    Ok(())
}

/// None when absent. Anything unreadable or linked is an error, never treated as absent.
pub fn on_disk(root: &Path, a: Agent, name: &str) -> Res<Option<Tree>> {
    let p = skills_dir(root, a).join(name);
    match fs::symlink_metadata(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(m) if m.is_dir() => Ok(Some(tree::read_dir(&p)?.tree)),
        Ok(_) => Err(fail(Code::Conflict, format!("{}/{name} is a link or file, not a folder", a.skills()))),
    }
}

fn digest_at(p: &Path) -> Res<Option<String>> {
    if fs::symlink_metadata(p).is_err() {
        return Ok(None);
    }
    Ok(Some(digest(&tree::read_dir(p)?.tree)))
}

#[derive(Debug, Clone)]
pub struct Deployment {
    pub name: String,
    pub digest: String,
    pub alias: String,
    pub version: String,
}

pub fn deployments(s: &Store, pid: &str, a: Agent) -> Res<BTreeMap<String, Deployment>> {
    let mut q = s.db.prepare("SELECT name,digest,alias,version FROM deployments WHERE project_id=?1 AND adapter=?2")?;
    let v = q
        .query_map([pid, a.adapter()], |r| Ok(Deployment { name: r.get(0)?, digest: r.get(1)?, alias: r.get(2)?, version: r.get(3)? }))?
        .map(|r| r.map(|d| (d.name.clone(), d)))
        .collect::<Result<_, _>>()?;
    Ok(v)
}

// ---- planning

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct PlanOpts {
    #[serde(default)]
    pub agent: Agent,
    /// Exports whose hand-made changes may be replaced after a backup.
    #[serde(default)]
    pub replace_drift: Vec<String>,
    #[serde(default)]
    pub uninstall: bool,
    #[serde(default)]
    pub rollback_to: Option<i64>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Action {
    pub name: String,
    pub action: &'static str,
    pub from: Option<String>,
    pub to: Option<String>,
    pub alias: String,
    pub version: String,
    pub path: String,
}

pub struct Plan {
    pub id: String,
    pub agent: Agent,
    pub actions: Vec<Action>,
    pub blocked: Vec<String>,
    pub warnings: Vec<String>,
    pub diff: String,
    /// What a rollback restores, what stays selected, and what the next apply would do.
    pub rollback: Option<Value>,
    outputs: BTreeMap<String, Tree>,
    target: Option<(String, String)>,
}

impl Plan {
    pub fn changes(&self) -> impl Iterator<Item = &Action> {
        self.actions.iter().filter(|a| a.action != "unchanged")
    }
    pub fn data(&self) -> Value {
        json!({"plan_id": self.id, "agent": self.agent, "adapter": self.agent.adapter(), "actions": self.actions, "blocked": self.blocked, "diff": self.diff, "rollback": self.rollback})
    }
    pub fn text(&self) -> String {
        let mut s = String::new();
        for a in &self.actions {
            let d = |x: &Option<String>| x.as_deref().map_or("absent".to_owned(), |d| short(d).to_owned());
            s.push_str(&format!("{:<17} {}  {}@{}  {} -> {}\n", a.action, a.path, a.alias, a.version, d(&a.from), d(&a.to)));
        }
        if self.actions.is_empty() {
            s.push_str("No managed skills.\n");
        }
        if let Some(r) = &self.rollback {
            s.push_str(&rollback_text(r));
        }
        for b in &self.blocked {
            s.push_str(&format!("BLOCKED  {b}\n"));
        }
        if !self.diff.is_empty() {
            s.push('\n');
            s.push_str(&self.diff);
        }
        s
    }
}

/// One agent's files go back; skills.toml and skills.lock stay as they are.
fn rollback_info(p: &Project, a: Agent, n: i64, restored: &Lock) -> Value {
    type Exports<'a> = BTreeMap<&'a str, (&'a String, &'a Locked)>;
    fn exports(l: &Lock) -> Exports<'_> {
        l.skills.iter().filter(|(_, l)| l.enabled).map(|(a, l)| (l.export_name.as_str(), (a, l))).collect()
    }
    let list = |e: &Exports| e.iter().map(|(n, (a, l))| json!({"name": n, "skill": a, "version": l.version})).collect::<Vec<_>>();
    let (old, selected) = (exports(restored), exports(&p.lock));
    let mut next = vec![];
    for (name, (alias, l)) in &selected {
        if old.get(name).is_none_or(|(_, o)| o.output_digest != l.output_digest) {
            next.push(format!("apply {alias}@{}", l.version));
        }
    }
    next.extend(old.iter().filter(|(n, _)| !selected.contains_key(*n)).map(|(_, (alias, l))| format!("remove {alias}@{}", l.version)));
    json!({"agent": a, "generation": n, "restores": list(&old), "selected": list(&selected), "selection_changed": false,
        "lock_is_stale": !p.stale().is_empty(), "next_apply": next})
}

pub fn rollback_text(r: &Value) -> String {
    let list = |k: &str| {
        let v: Vec<_> =
            r[k].as_array().into_iter().flatten().map(|x| format!("{}@{}", x["skill"].as_str().unwrap_or(""), x["version"].as_str().unwrap_or(""))).collect();
        if v.is_empty() {
            "no skills".to_owned()
        } else {
            v.join(", ")
        }
    };
    let next: Vec<_> = r["next_apply"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let agent = r["agent"].as_str().and_then(|a| Agent::parse(a).ok()).map_or("?", Agent::title);
    format!(
        "\nRestores      {agent} to generation {}: {}\nSelection     unchanged: {}\nNext apply    {}{}\nOther agents  unchanged\n",
        r["generation"],
        list("restores"),
        list("selected"),
        if next.is_empty() { "nothing".to_owned() } else { format!("would {}", next.join(", ")) },
        if r["lock_is_stale"] == true { " (after svm lock)" } else { "" },
    )
}

fn generation(s: &Store, pid: &str, a: Agent, n: i64) -> Res<(String, String)> {
    s.db.query_row("SELECT manifest,lock FROM generations WHERE project_id=?1 AND n=?2 AND adapter=?3", params![pid, n, a.adapter()], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .optional()?
    .ok_or_else(|| fail(Code::Unresolved, format!("no applied generation {n} in this project")).hint("svm generations"))
}

/// Agents that currently have files here, or whose last change was not an uninstall.
pub fn used_agents(s: &Store, pid: &str) -> Res<Vec<Agent>> {
    let mut v = vec![];
    for a in crate::agent::ALL {
        let kind: Option<String> =
            s.db.query_row("SELECT kind FROM generations WHERE project_id=?1 AND adapter=?2 ORDER BY n DESC LIMIT 1", [pid, a.adapter()], |r| r.get(0))
                .optional()?;
        if kind.is_some_and(|k| k != "uninstall") || !deployments(s, pid, a)?.is_empty() {
            v.push(a);
        }
    }
    Ok(v)
}

/// The agent a command means: named, set as default, or the only one in use.
pub fn choose_agent(s: &Store, pid: &str, given: Option<&str>) -> Res<Agent> {
    if let Some(g) = given {
        return Agent::parse(g);
    }
    if let Some(d) = default_agent(s)? {
        return Ok(d);
    }
    match used_agents(s, pid)?.as_slice() {
        [one] => Ok(*one),
        _ => Err(fail(Code::Unresolved, "name the agent to use")
            .hint("--agent codex, or --agent claude; to set a default, put agent = \"claude\" in ~/.svm/config.toml")),
    }
}

pub fn default_agent(s: &Store) -> Res<Option<Agent>> {
    let env = std::env::var("SVM_AGENT").ok().filter(|v| !v.is_empty());
    env.or_else(|| s.config().ok()?["agent"].as_str().map(str::to_owned)).map(|a| Agent::parse(&a)).transpose()
}

pub fn last_generation(s: &Store, pid: &str) -> Res<i64> {
    Ok(s.db.query_row("SELECT COALESCE(MAX(n),0) FROM generations WHERE project_id=?1", [pid], |r| r.get(0))?)
}

/// Compare desired output with disk. Reads only.
pub fn plan(s: &Store, p: &Project, o: &PlanOpts) -> Res<Plan> {
    let agent = o.agent;
    check_dirs(&p.root, agent)?;
    let mut warnings = vec![];
    let target = o.rollback_to.map(|n| generation(s, &p.id, agent, n)).transpose()?;
    let lock = match &target {
        Some((_, l)) => parse_lock(l)?,
        None => {
            if !o.uninstall {
                p.require_fresh()?;
            }
            p.lock.clone()
        }
    };
    let mut outputs: BTreeMap<String, (Tree, String, String)> = BTreeMap::new();
    if !o.uninstall {
        for (alias, l) in lock.skills.iter().filter(|(_, l)| l.enabled) {
            let r = resolve::render_locked(s, alias, l)?;
            if let Some((_, other, _)) = outputs.insert(l.export_name.clone(), (r.output, alias.clone(), l.version.clone())) {
                return Err(fail(Code::Conflict, format!("{alias} and {other} both export \"{}\"", l.export_name)).hint("svm use <skill> --as <name>"));
            }
        }
        if target.is_none() {
            for sk in s.skills()? {
                if s.default_for(&sk.id)?.is_some() && !lock.skills.contains_key(&sk.alias) {
                    warnings.push(format!("global default {} is not locked here and is not part of this plan; run svm lock to include it", sk.alias));
                }
            }
        }
    }
    let owned = deployments(s, &p.id, agent)?;
    let names: BTreeSet<_> = outputs.keys().chain(owned.keys()).cloned().collect();
    let (mut actions, mut blocked, mut diff) = (vec![], vec![], String::new());
    for name in names {
        let want = outputs.get(&name);
        let have = owned.get(&name);
        let path = format!("{}/{name}", agent.skills());
        if let Some(why) = want.and_then(|w| agent.refuses(&w.0)) {
            blocked.push(format!("{path}: {why}; remove it with svm edit {} --project", want.unwrap().1));
            continue;
        }
        let cur = match on_disk(&p.root, agent, &name) {
            Ok(c) => c,
            Err(e) => {
                blocked.push(format!("{path}: {}", e.msg));
                continue;
            }
        };
        let from = cur.as_ref().map(digest);
        let to = want.map(|w| digest(&w.0));
        let drifted = have.is_some() && from.is_some() && from != have.map(|h| h.digest.clone());
        let action = match (&from, &to, have) {
            (None, None, _) => "forget",
            (None, Some(_), _) => "create",
            (Some(_), _, None) => {
                blocked.push(format!("{path} already exists and is not managed by svm; rename it, or select this skill with --as <name>"));
                continue;
            }
            (Some(f), Some(t), Some(_)) if f == t => {
                if drifted {
                    "record"
                } else {
                    "unchanged"
                }
            }
            (Some(_), _, Some(_)) if drifted => {
                if !o.replace_drift.contains(&name) {
                    blocked.push(format!(
                        "{path} was changed by hand; keep it with svm capture {} --project, or back it up and replace it with --replace-drift {name}",
                        have.unwrap().alias
                    ));
                    continue;
                }
                if to.is_some() {
                    "replace-drifted"
                } else {
                    "remove-drifted"
                }
            }
            (Some(_), Some(_), Some(_)) => "replace",
            (Some(_), None, Some(_)) => "remove",
        };
        if action != "unchanged" && action != "record" {
            let empty = Tree::new();
            let d = tree::diff(cur.as_ref().unwrap_or(&empty), want.map_or(&empty, |w| &w.0));
            diff.push_str(&format!("== {path}\n{d}"));
        }
        let (alias, version) = want.map(|w| (w.1.clone(), w.2.clone())).unwrap_or_else(|| have.map(|h| (h.alias.clone(), h.version.clone())).unwrap());
        actions.push(Action { name, action, from, to, alias, version, path });
    }
    for name in outputs.keys() {
        for other in agent.duplicates(&p.root, name) {
            warnings.push(agent.duplicate_warning(&p.root, name, &other));
        }
    }
    if repo_root(&p.root).is_some() && actions.iter().any(|a| a.action == "create") {
        warnings.push(format!("this project is in Git; to keep generated files out of commits, ignore {0}/skills/<name>/ and {0}/.svm-txn/", agent.base()));
    }
    let body = json!({
        "project": p.id, "adapter": agent.adapter(), "options": o, "actions": actions, "blocked": blocked,
        "manifest": tree::sha(p.manifest_text.as_bytes()), "lock": tree::sha(p.lock_text.as_bytes()),
    });
    Ok(Plan {
        id: tree::sha(body.to_string().as_bytes())[..16].to_owned(),
        agent,
        actions,
        blocked,
        warnings,
        diff,
        rollback: o.rollback_to.map(|n| rollback_info(p, agent, n, &lock)),
        outputs: outputs.into_iter().map(|(k, v)| (k, v.0)).collect(),
        target,
    })
}

pub fn save_plan(s: &Store, p: &Project, plan: &Plan, o: &PlanOpts) -> Res<()> {
    p.register(s)?;
    s.db.execute("INSERT OR IGNORE INTO plans VALUES(?1,?2,?3,?4,NULL)", params![plan.id, p.id, serde_json::to_string(o)?, s.now()?])?;
    Ok(())
}

// ---- applying

pub enum Applied {
    NoChange,
    Generation(i64),
}

pub fn apply(s: &Store, p: &Project, plan_id: &str) -> Res<(Applied, Plan)> {
    let _g = lock_project(s, &p.id)?;
    require_settled(s, &p.id)?;
    let row: Option<(String, Option<i64>)> =
        s.db.query_row("SELECT options,generation FROM plans WHERE id=?1 AND project_id=?2", [plan_id, &p.id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let (opts, done) = row.ok_or_else(|| fail(Code::Unresolved, "no such plan for this project").hint("svm plan"))?;
    let o: PlanOpts = serde_json::from_str(&opts)?;
    let pl = plan(s, p, &o)?;
    if done.is_some() && pl.changes().next().is_none() && pl.blocked.is_empty() {
        return Ok((Applied::NoChange, pl));
    }
    if pl.id != plan_id {
        return Err(fail(Code::Conflict, "something changed since this plan was reviewed; nothing was applied").hint("svm plan"));
    }
    if !pl.blocked.is_empty() {
        return Err(fail(Code::Conflict, format!("this plan is blocked:\n  {}", pl.blocked.join("\n  "))));
    }
    if pl.changes().next().is_none() {
        return Ok((Applied::NoChange, pl));
    }
    // A generation records what was deployed. After a rollback that differs from the project's selection.
    let (manifest, lock) = pl.target.clone().unwrap_or_else(|| (p.manifest_text.clone(), p.lock_text.clone()));
    let id = new_id("tx");
    let ops: Vec<Op> =
        pl.changes().map(|a| Op { name: a.name.clone(), from: a.from.clone(), to: a.to.clone(), alias: a.alias.clone(), version: a.version.clone() }).collect();
    let n = last_generation(s, &p.id)? + 1;
    let gen_kind = if o.rollback_to.is_some() {
        "rollback"
    } else if o.uninstall {
        "uninstall"
    } else {
        "apply"
    };
    let mut j = Journal {
        id: id.clone(),
        project_id: p.id.clone(),
        root: p.root.clone(),
        agent: o.agent,
        work: Work::Apply { ops: ops.clone(), renamed: false, n, gen_kind: gen_kind.into(), manifest, lock, plan: plan_id.into() },
    };
    // Outputs are kept as objects, so any generation can be rebuilt offline.
    for t in pl.outputs.values() {
        s.put(t)?;
    }
    for a in pl.changes().filter(|a| a.action.ends_with("-drifted")) {
        if let Some(t) = on_disk(&p.root, o.agent, &a.name)? {
            tree::write_dir(&s.home.join("backups").join(&id).join(&a.name), &t)?;
        }
    }
    save_journal(s, &j)?;
    let r = swap(&p.root, o.agent, &id, &ops, &pl.outputs).and_then(|_| {
        if let Work::Apply { renamed, .. } = &mut j.work {
            *renamed = true;
        }
        save_journal(s, &j)
    });
    if let Err(e) = r {
        return Err(match recover_one(s, &j) {
            Ok(_) => fail(e.code, format!("apply failed and the previous files were restored: {}", e.msg)),
            Err(r) => fail(Code::RecoveryRequired, format!("apply failed: {}; automatic recovery stopped: {}", e.msg, r.msg)).hint("svm recover"),
        });
    }
    recover_one(s, &j)?;
    for op in &ops {
        s.record(&format!("{}-{n}-{}", p.id, op.name), gen_kind, Some(&op.alias), Some(&op.version), Some(&p.alias), "verified files")?;
    }
    Ok((Applied::Generation(n), pl))
}

fn swap(root: &Path, a: Agent, id: &str, ops: &[Op], outputs: &BTreeMap<String, Tree>) -> Res<()> {
    let txn = txn_dir(root, a, id);
    let (new, old) = (txn.join("new"), txn.join("old"));
    fs::create_dir_all(&new)?;
    fs::create_dir_all(&old)?;
    fs::create_dir_all(skills_dir(root, a))?;
    fault();
    for op in ops.iter().filter(|o| o.to.is_some() && o.to != o.from) {
        tree::write_dir(&new.join(&op.name), &outputs[&op.name])?;
        if digest_at(&new.join(&op.name))? != op.to {
            return Err(fail(Code::Io, format!("staged copy of {} failed verification", op.name)));
        }
        fault();
    }
    for op in ops.iter().filter(|o| o.to != o.from) {
        let target = skills_dir(root, a).join(&op.name);
        if op.from.is_some() {
            fs::rename(&target, old.join(&op.name))?;
            fault();
            if digest_at(&old.join(&op.name))? != op.from {
                return Err(fail(Code::Conflict, format!("{} changed while applying", op.name)));
            }
        } else if fs::symlink_metadata(&target).is_ok() {
            return Err(fail(Code::Conflict, format!("{} appeared while applying", op.name)));
        }
        if op.to.is_some() {
            fs::rename(new.join(&op.name), &target)?;
            fault();
        }
        if digest_at(&target)? != op.to {
            return Err(fail(Code::Io, format!("{} failed verification after writing", op.name)));
        }
    }
    fs::File::open(skills_dir(root, a))?.sync_all()?;
    Ok(())
}

// ---- recovery

fn recover_one(s: &Store, j: &Journal) -> Res<&'static str> {
    match &j.work {
        Work::Selection { files } => {
            // The full new content is in the journal, so finishing is always possible.
            for f in files {
                let cur = current_text(&j.root.join(&f.name))?;
                if cur != f.before && cur.as_deref() != Some(&f.after) {
                    return Err(fail(Code::Conflict, format!("{} was changed by something else during an interrupted update", f.name))
                        .hint("restore or remove that file, then run svm recover"));
                }
            }
            for f in files {
                tree::write_atomic(&j.root.join(&f.name), f.after.as_bytes())?;
                fault();
            }
            finish(s, j)?;
            Ok("selection completed")
        }
        Work::Apply { ops, renamed, n, gen_kind, manifest, lock, plan } => {
            check_dirs(&j.root, j.agent)?;
            let txn = txn_dir(&j.root, j.agent, &j.id);
            let at = |n: &str| digest_at(&skills_dir(&j.root, j.agent).join(n));
            let mut complete = true;
            for op in ops {
                complete &= at(&op.name)? == op.to;
            }
            if *renamed || complete {
                if !complete {
                    return Err(stopped(j, "an applied skill no longer matches"));
                }
                record(s, j, ops, *n, gen_kind, manifest, lock, plan)?;
                fault();
                clear_txn(&txn)?;
                finish(s, j)?;
                return Ok("apply completed");
            }
            // Check everything before moving anything back.
            for op in ops {
                let cur = at(&op.name)?;
                let old = digest_at(&txn.join("old").join(&op.name))?;
                let ok = cur == op.from || (cur == op.to || cur.is_none()) && (old.is_some() || op.from.is_none());
                if !ok {
                    return Err(stopped(j, &format!("{} was changed by something else", op.name)));
                }
            }
            for op in ops {
                let target = skills_dir(&j.root, j.agent).join(&op.name);
                let old = txn.join("old").join(&op.name);
                let cur = at(&op.name)?;
                if cur == op.from {
                    continue;
                }
                if cur.is_some() {
                    let aside = txn.join("discard");
                    fs::create_dir_all(&aside)?;
                    fs::rename(&target, aside.join(&op.name))?;
                    fault();
                }
                if fs::symlink_metadata(&old).is_ok() {
                    fs::rename(&old, &target)?;
                    fault();
                }
            }
            clear_txn(&txn)?;
            finish(s, j)?;
            Ok("previous files restored")
        }
    }
}

fn stopped(j: &Journal, why: &str) -> Fail {
    fail(Code::RecoveryRequired, format!("recovery stopped: {why}; no files were overwritten"))
        .data(json!({"backup": txn_dir(&j.root, j.agent, &j.id)}))
        .hint(format!("compare the project with {}, put back the version you want, then run svm recover", txn_dir(&j.root, j.agent, &j.id).display()))
}

fn clear_txn(txn: &Path) -> Res<()> {
    if txn.exists() {
        fs::remove_dir_all(txn)?;
    }
    let _ = fs::remove_dir(txn.parent().unwrap()); // only succeeds when empty
    fault();
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn record(s: &Store, j: &Journal, ops: &[Op], n: i64, kind: &str, manifest: &str, lock: &str, plan: &str) -> Res<()> {
    let now = s.now()?;
    let tx = s.db.unchecked_transaction()?;
    for op in ops {
        match &op.to {
            Some(d) => tx.execute(
                "INSERT OR REPLACE INTO deployments VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![j.project_id, j.agent.adapter(), op.name, d, op.alias, op.version, n],
            )?,
            None => tx.execute("DELETE FROM deployments WHERE project_id=?1 AND adapter=?2 AND name=?3", params![j.project_id, j.agent.adapter(), op.name])?,
        };
    }
    tx.execute(
        "INSERT OR IGNORE INTO generations VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![j.project_id, n, kind, manifest, lock, plan, now, j.agent.adapter()],
    )?;
    tx.execute("UPDATE plans SET generation=?1 WHERE id=?2", params![n, plan])?;
    tx.commit()?;
    Ok(())
}

pub fn recover(s: &Store) -> Res<Vec<(PathBuf, &'static str)>> {
    let mut out = vec![];
    for j in journals(s)? {
        let _g = lock_project(s, &j.project_id)?;
        out.push((j.root.clone(), recover_one(s, &j)?));
    }
    Ok(out)
}
