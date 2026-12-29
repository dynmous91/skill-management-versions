//! Turns exact inputs into the instructions an agent will see: source, personal edit, project edit, export.
use crate::deploy;
use crate::error::*;
use crate::project::*;
use crate::skill;
use crate::store::*;
use crate::tree::{self, digest, short, Tree};
use crate::Ctx;
use serde_json::json;
use std::collections::BTreeMap;

pub fn make_edit(skill_id: &str, scope: &str, project_id: Option<&str>, base: &Tree, result: &Tree, parent: Option<String>) -> Res<(Edit, Tree)> {
    let mut files = BTreeMap::new();
    for p in base.keys().chain(result.keys()) {
        if base.get(p) != result.get(p) {
            let v = match result.get(p) {
                Some(b) => Some(String::from_utf8(b.clone()).map_err(|_| fail(Code::Invalid, format!("{p} is not UTF-8 text")))?),
                None => None,
            };
            files.insert(p.clone(), v);
        }
    }
    let doc = json!({"schema": 1, "scope": scope, "skill": skill_id, "base": digest(base), "files": files});
    let obj = Tree::from([("edit.json".to_owned(), serde_json::to_vec_pretty(&doc)?)]);
    let e = Edit {
        digest: digest(&obj),
        skill_id: skill_id.into(),
        scope: scope.into(),
        project_id: project_id.map(str::to_owned),
        base: digest(base),
        result: digest(result),
        parent,
    };
    Ok((e, obj))
}

/// Apply a stored edit to exactly the bytes it was made for.
pub fn apply_edit(obj: &Tree, e: &Edit, base: &Tree) -> Res<Tree> {
    if digest(base) != e.base {
        return Err(fail(Code::Conflict, format!("edit {} was made for different content", short(&e.digest))));
    }
    let raw = obj.get("edit.json").ok_or_else(|| fail(Code::Invalid, "stored edit is malformed"))?;
    let doc: serde_json::Value = serde_json::from_slice(raw)?;
    let mut out = base.clone();
    for (p, v) in doc["files"].as_object().ok_or_else(|| fail(Code::Invalid, "stored edit is malformed"))? {
        match v.as_str() {
            Some(s) => out.insert(p.clone(), s.as_bytes().to_vec()),
            None => out.remove(p),
        };
    }
    tree::check_tree(&out)?;
    if digest(&out) != e.result {
        return Err(fail(Code::Invalid, format!("edit {} does not produce its recorded result", short(&e.digest))));
    }
    Ok(out)
}

pub struct Rendered {
    pub layer: Tree,
    pub output: Tree,
}

pub fn export(t: &Tree, name: &str) -> Res<Tree> {
    let mut out = t.clone();
    let text = out.get("SKILL.md").and_then(|b| std::str::from_utf8(b).ok()).ok_or_else(|| fail(Code::Invalid, "missing SKILL.md"))?;
    let text = skill::set_name(text, name)?;
    out.insert("SKILL.md".into(), text.into_bytes());
    let r = skill::validate(&out, &[])?;
    if !r.unsupported.is_empty() {
        return Err(fail(Code::Unsupported, format!("cannot activate {name}: {}", r.unsupported.join("; "))));
    }
    Ok(out)
}

/// Deterministic and offline. Every input must already be approved on this machine.
pub fn render(s: &Store, base: &str, edits: &[String], export_name: &str) -> Res<Rendered> {
    if !s.is_approved_base(base)? {
        return Err(fail(Code::Unresolved, format!("missing input: revision {} is not approved on this machine", short(base)))
            .data(json!({"missing": base}))
            .hint("svm restore --fetch, or svm bundle import <file>"));
    }
    let mut cur = s.get(base)?;
    for d in edits {
        let e = s.edit(d)?.ok_or_else(|| {
            fail(Code::Unresolved, format!("missing input: edit {} is not approved on this machine", short(d)))
                .data(json!({"missing": d}))
                .hint("ask its author for a bundle, then svm bundle import <file>")
        })?;
        cur = apply_edit(&s.get(d)?, &e, &cur)?;
    }
    let output = export(&cur, export_name)?;
    Ok(Rendered { layer: cur, output })
}

pub fn render_locked(s: &Store, alias: &str, l: &Locked) -> Res<Rendered> {
    let r = render(s, &l.base_digest, &l.edits, &l.export_name)?;
    if digest(&r.output) != l.output_digest {
        return Err(fail(Code::Conflict, format!("{alias}: rendered output does not match skills.lock")));
    }
    Ok(r)
}

#[derive(Default, Clone)]
pub struct Opts {
    pub no_user: bool,
    pub no_project: bool,
    pub export_name: Option<String>,
    pub enabled: Option<bool>,
    pub approve: Option<String>,
}

pub struct Conflict {
    pub scope: &'static str,
    pub paths: Vec<String>,
    pub merged: Tree,
    pub base: Tree,
    pub local: Tree,
    pub incoming: Tree,
    pub user_edit: Option<String>,
}

pub struct Resolved {
    pub user: Option<Edit>,
    pub project: Option<Edit>,
    /// Edits rebased onto new base bytes, not saved yet.
    pub fresh: Vec<(Edit, Tree, Tree)>,
    pub output: Tree,
    pub notes: Vec<String>,
}

pub enum Outcome {
    Ready(Box<Resolved>),
    Conflict(Box<Conflict>),
}

enum Layer {
    Keep(Option<Edit>, Tree),
    Fresh(Edit, Tree, Tree),
    Conflict(Conflict),
}

fn rebase(s: &Store, scope: &'static str, project_id: Option<&str>, prev: Option<Edit>, onto: &Tree) -> Res<Layer> {
    let Some(prev) = prev else { return Ok(Layer::Keep(None, onto.clone())) };
    if prev.base == digest(onto) {
        let t = apply_edit(&s.get(&prev.digest)?, &prev, onto)?;
        return Ok(Layer::Keep(Some(prev), t));
    }
    let (base, local) = (s.get(&prev.base)?, s.get(&prev.result)?);
    let (merged, paths) = tree::merge(&base, &local, onto);
    if !paths.is_empty() {
        return Ok(Layer::Conflict(Conflict { scope, paths, merged, base, local, incoming: onto.clone(), user_edit: None }));
    }
    if merged == *onto {
        return Ok(Layer::Keep(None, merged)); // the change is already part of the new base
    }
    let (e, obj) = make_edit(&prev.skill_id, scope, project_id, onto, &merged, Some(prev.digest))?;
    Ok(Layer::Fresh(e, obj, merged))
}

/// Work out what selecting `base` would produce, without writing anything.
pub fn resolve(s: &Store, sk: &Skill, base: &Tree, project: Option<&Project>, prior: Option<Edit>, export_name: &str, o: &Opts) -> Res<Outcome> {
    let mut r = Resolved { user: None, project: None, fresh: vec![], output: Tree::new(), notes: vec![] };
    let latest = if o.no_user { None } else { s.latest_user_head(&sk.id)? };
    let exact = if o.no_user { None } else { s.user_head(&sk.id, &digest(base))? };
    if let (Some(e), Some(l)) = (&exact, &latest) {
        if e.digest != l.digest {
            r.notes.push("a newer personal edit exists on another version; the one saved for this version is used".into());
        }
    }
    let user = match rebase(s, "user", None, exact.or(latest), base)? {
        Layer::Keep(e, t) => {
            r.user = e;
            t
        }
        Layer::Fresh(e, obj, t) => {
            r.notes.push("personal edit carried over to this version".into());
            r.fresh.push((e.clone(), obj, t.clone()));
            r.user = Some(e);
            t
        }
        Layer::Conflict(c) => return Ok(Outcome::Conflict(Box::new(c))),
    };
    let mut prior = if o.no_project { None } else { prior };
    if let (Some(p), Some(pr)) = (&prior, project) {
        if p.base != digest(&user) {
            if let Some(e) = s.project_edit_on(&sk.id, &pr.id, &digest(&user))? {
                r.notes.push("using the project edit previously saved for this exact version".into());
                prior = Some(e);
            }
        }
    }
    let layer = match rebase(s, "project", project.map(|p| p.id.as_str()), prior, &user)? {
        Layer::Keep(e, t) => {
            r.project = e;
            t
        }
        Layer::Fresh(e, obj, t) => {
            r.notes.push("project edit carried over to this version".into());
            r.fresh.push((e.clone(), obj, t.clone()));
            r.project = Some(e);
            t
        }
        Layer::Conflict(mut c) => {
            if r.fresh.is_empty() {
                c.user_edit = r.user.map(|e| e.digest);
                return Ok(Outcome::Conflict(Box::new(c)));
            }
            // The personal layer has to be saved first so the project draft has a stable base.
            c.user_edit = Some(r.fresh[0].0.digest.clone());
            return Ok(Outcome::Conflict(Box::new(c)));
        }
    };
    r.output = export(&layer, export_name)?;
    Ok(Outcome::Ready(Box::new(r)))
}

pub fn conflict_text(c: &Conflict) -> String {
    let mut s = format!("Conflict in the {} edit: {}\n", c.scope, c.paths.join(", "));
    for p in &c.paths {
        for (what, t) in [("previous base", &c.base), ("your version", &c.local), ("incoming base", &c.incoming)] {
            let b = t.get(p).map_or("(absent)".into(), |b| tree::clean(&String::from_utf8_lossy(b)));
            s.push_str(&format!("--- {p}: {what}\n{b}\n"));
        }
    }
    s
}

/// The project edit a new selection starts from.
fn prior_edit(ctx: &Ctx, p: &Project, alias: &str) -> Res<Option<Edit>> {
    let d = p.manifest.skills.get(alias).map(|e| e.project_edit.clone()).unwrap_or_default();
    match d {
        None => Ok(None),
        Some(d) => ctx
            .store
            .edit(&d)?
            .map(Some)
            .ok_or_else(|| fail(Code::Unresolved, format!("missing input: project edit {} for {alias}", short(&d))).hint("svm bundle import <file>")),
    }
}

pub fn export_name_for(p: &Project, alias: &str, o: &Opts) -> Res<String> {
    let n = o
        .export_name
        .clone()
        .or_else(|| p.manifest.skills.get(alias).and_then(|e| e.export_name.clone()))
        .or_else(|| p.lock.skills.get(alias).map(|l| l.export_name.clone()))
        .unwrap_or_else(|| alias.to_owned());
    skill::check_name(&n)?;
    if let Some((other, _)) = p.lock.skills.iter().find(|(a, l)| *a != alias && l.enabled && l.export_name == n) {
        return Err(fail(Code::Conflict, format!("{other} already exports the name \"{n}\" in this project")).hint("choose another name with --as <name>"));
    }
    Ok(n)
}

pub fn preview(ctx: &Ctx, p: &Project, sk: &Skill, base: &Tree, o: &Opts) -> Res<Outcome> {
    resolve(&ctx.store, sk, base, Some(p), prior_edit(ctx, p, &sk.alias)?, &export_name_for(p, &sk.alias, o)?, o)
}

/// Output currently locked for a skill, used as the left side of diffs.
pub fn locked_output(ctx: &Ctx, p: &Project, alias: &str) -> Tree {
    p.lock.skills.get(alias).and_then(|l| render_locked(&ctx.store, alias, l).ok()).map(|r| r.output).unwrap_or_default()
}

pub fn save_conflict(ctx: &Ctx, sk: &Skill, rev: &Revision, p: &Project, c: &Conflict) -> Res<Fail> {
    let pid = (c.scope == "project").then_some(p.id.as_str());
    let flag = if c.scope == "project" { "project" } else { "user" };
    if ctx.store.draft(&sk.id, c.scope, pid)?.is_some() {
        return Err(fail(Code::Conflict, format!("{} already has an open {flag} draft", sk.alias))
            .hint(format!("svm save {} --{flag}, or svm cancel {} --{flag}", sk.alias, sk.alias)));
    }
    let d = Draft {
        id: new_id("dr"),
        skill_id: sk.id.clone(),
        scope: c.scope.into(),
        project_id: pid.map(str::to_owned),
        revision_id: rev.id.clone(),
        user_edit: c.user_edit.clone(),
        conflict: true,
    };
    let dir = ctx.store.work(&d.id);
    for (n, t) in [("files", &c.merged), ("base", &c.base), ("local", &c.local), ("incoming", &c.incoming)] {
        tree::write_dir(&dir.join(n), t)?;
    }
    ctx.store.add_draft(&d)?;
    Ok(fail(Code::Conflict, format!("{}@{} conflicts with your {flag} edit; the current selection was kept", sk.alias, rev.version()))
        .preview(conflict_text(c))
        .data(json!({"draft": dir.join("files"), "base": dir.join("base"), "local": dir.join("local"), "incoming": dir.join("incoming"), "conflicts": c.paths}))
        .hint(format!("resolve the markers in {}, then svm save {} --{flag}", dir.join("files").display(), sk.alias)))
}

pub fn persist(ctx: &Ctx, fresh: &[(Edit, Tree, Tree)]) -> Res<()> {
    for (e, obj, result) in fresh {
        ctx.store.put(obj)?;
        ctx.store.put(result)?;
        ctx.store.add_edit(e)?;
        if e.scope == "user" {
            ctx.store.set_user_head(e)?;
        }
    }
    Ok(())
}

pub struct Choice<'a> {
    pub sk: &'a Skill,
    pub rev: &'a Revision,
    pub user: Option<String>,
    pub project: Option<String>,
    pub output: &'a Tree,
    pub export_name: String,
    pub enabled: bool,
    pub by: &'a str,
}

/// Write the choice to skills.toml and skills.lock together.
pub fn commit(ctx: &Ctx, p: &Project, c: Choice) -> Res<Project> {
    let alias = &c.sk.alias;
    ctx.store.put(c.output)?;
    let mut lock = p.lock.clone();
    lock.schema = 1;
    lock.skills.insert(
        alias.clone(),
        Locked {
            selected_by: c.by.into(),
            source: c.sk.portable_source(),
            path: c.sk.subpath.clone(),
            version: c.rev.version(),
            commit: c.rev.commit.clone(),
            enabled: c.enabled,
            base_digest: c.rev.digest.clone(),
            edits: c.user.iter().chain(&c.project).cloned().collect(),
            project_edit: c.project.clone(),
            renderer: RENDERER,
            export_name: c.export_name.clone(),
            output_digest: digest(c.output),
        },
    );
    let manifest = if c.by == "project" {
        p.with_entry(
            alias,
            &Entry {
                source: c.sk.portable_source(),
                path: c.sk.subpath.clone(),
                version: c.rev.version(),
                enabled: c.enabled,
                export_name: (c.export_name != *alias).then_some(c.export_name),
                project_edit: c.project,
            },
        )?
    } else {
        p.manifest_text.clone()
    };
    let changed = deploy::write_selection(&ctx.store, p, &manifest, &lock_text(&lock))?;
    if changed {
        ctx.store.record(&Event {
            id: new_id("ev"),
            op: "select",
            skill: alias,
            version: &c.rev.version(),
            project_id: &p.id,
            project: &p.alias,
            agent: None,
            evidence: "svm command",
        })?;
    }
    Project::load(&p.root)
}

/// Select a revision in a project, carrying edits over and asking for review when that changes them.
pub fn select(ctx: &Ctx, p: &Project, sk: &Skill, rev: &Revision, by: &str, o: &Opts) -> Res<(Project, Vec<String>, String)> {
    let name = export_name_for(p, &sk.alias, o)?;
    let prior = if by == "project" { prior_edit(ctx, p, &sk.alias)? } else { None };
    let base = ctx.store.get(&rev.digest)?;
    let r = match resolve(&ctx.store, sk, &base, Some(p), prior, &name, o)? {
        Outcome::Ready(r) => r,
        Outcome::Conflict(c) => {
            if c.scope == "project" {
                // Keep a cleanly rebased personal edit so the project draft can build on it.
                let user_only = resolve(&ctx.store, sk, &base, None, None, &name, &Opts { no_project: true, ..o.clone() })?;
                if let Outcome::Ready(u) = user_only {
                    if !u.fresh.is_empty() {
                        let before = ctx.store.get(&rev.digest)?;
                        ctx.approve(&tree::diff(&before, &u.fresh[0].2), &digest(&u.fresh[0].2), &o.approve, "carry your personal edit over")?;
                        persist(ctx, &u.fresh)?;
                    }
                }
            }
            return Err(save_conflict(ctx, sk, rev, p, &c)?);
        }
    };
    let d = tree::diff(&locked_output(ctx, p, &sk.alias), &r.output);
    if !r.fresh.is_empty() {
        ctx.approve(&d, &digest(&r.output), &o.approve, "select this result")?;
        persist(ctx, &r.fresh)?;
    }
    let enabled = o.enabled.unwrap_or_else(|| p.lock.skills.get(&sk.alias).is_none_or(|l| l.enabled));
    let p = commit(
        ctx,
        p,
        Choice { sk, rev, user: r.user.map(|e| e.digest), project: r.project.map(|e| e.digest), output: &r.output, export_name: name, enabled, by },
    )?;
    Ok((p, r.notes, d))
}
