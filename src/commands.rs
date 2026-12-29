use crate::agent::{self, Agent};
use crate::deploy::{self, Applied, PlanOpts};
use crate::error::*;
use crate::import;
use crate::project::*;
use crate::resolve::{self, Opts, Outcome};
use crate::store::*;
use crate::tree::{self, clean, digest, short, Tree};
use crate::*;
use std::fs;
use std::path::Path;

fn ok(text: impl Into<String>, data: Value) -> Out {
    Out { text: text.into(), data, ..Default::default() }
}

/// Split <skill>@<version>.
fn split(s: &str) -> (&str, Option<&str>) {
    s.split_once('@').map_or((s, None), |(a, v)| (a, Some(v)))
}

pub fn run(ctx: &Ctx, root: Option<&Path>, cmd: Cmd) -> Res<Out> {
    let s = &ctx.store;
    let cwd = std::env::current_dir()?;
    let project = || -> Res<Project> { Project::load(&find_root(root, &cwd)?) };
    match cmd {
        Cmd::Mcp => unreachable!("handled before the catalog is opened"),
        Cmd::Create { name, description, body, interactive, ok } => {
            if interactive && !ctx.interactive {
                return Err(fail(Code::Invalid, "--interactive needs a terminal"));
            }
            let mut a = ImportArgs { name, description, stdin: true, ok, ..Default::default() };
            if ctx.interactive && body.is_none() {
                return create_in_editor(ctx, a);
            }
            if let Some(b) = body {
                a.stdin = false;
                a.source = Some(b.to_string_lossy().into_owned());
                let mut src = import::read(ctx, &a)?;
                // The file only supplied the text; the new skill is not tied to it.
                src.kind = "text";
                src.locator = format!("text:{}", uuid::Uuid::new_v4().simple());
                return import::run(ctx, &a, src);
            }
            import::run(ctx, &a, import::read(ctx, &a)?)
        }
        Cmd::Import(a) => import::run(ctx, &a, import::read(ctx, &a)?),
        Cmd::Scan { from } => import::scan(&from, &cwd),
        Cmd::List { category, tag, search } => list(s, category, tag, search),
        Cmd::Info { skill } => {
            let (n, v) = split(&skill);
            let k = s.skill(n)?;
            let revs = s.revisions(&k.id)?;
            let r = match v {
                Some(_) => s.revision(&k, v)?,
                None => revs.last().cloned().ok_or_else(|| fail(Code::Unresolved, "no saved revision"))?,
            };
            let t = s.get(&r.digest)?;
            let mut o = format!(
                "{}  {}\nTitle         {}\nCategory      {}\nTags          {}\nName          {}\nSource        {} {} {}\nVersion       {}  digest {}\n",
                k.alias,
                k.id,
                clean(&k.title),
                clean(&k.category),
                clean(&k.tags.join(", ")),
                k.upstream_name,
                k.source_kind,
                clean(&k.locator),
                k.subpath,
                r.version(),
                short(&r.digest)
            );
            for (p, b) in &t {
                o.push_str(&format!("  {:>8} bytes  {p}\n", b.len()));
            }
            Ok(ok(o, json!({"skill": k, "revision": rev_json(&r), "origin": r.origin, "inventory": tree::inventory(&t)})))
        }
        Cmd::Label { skill, title, category, tags } => {
            let mut k = s.skill(&skill)?;
            if title.is_none() && category.is_none() && tags.is_none() {
                return Err(fail(Code::Invalid, "nothing to change").hint("--title, --category or --tags"));
            }
            for v in [&title, &category, &tags].into_iter().flatten() {
                if v.len() > 200 || v.chars().any(char::is_control) {
                    return Err(fail(Code::Invalid, "labels are limited to 200 printable characters"));
                }
            }
            k.title = title.filter(|t| !t.trim().is_empty()).unwrap_or(k.title);
            k.category = category.unwrap_or(k.category);
            if let Some(t) = tags {
                k.tags = t.split(',').map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()).collect();
            }
            s.db.execute(
                "UPDATE skills SET title=?1,category=?2,tags=?3 WHERE id=?4",
                rusqlite::params![k.title, k.category, serde_json::to_string(&k.tags)?, k.id],
            )?;
            Ok(ok(format!("Updated {}. Its instructions and versions are unchanged.", k.alias), json!({"skill": k})))
        }
        Cmd::Versions { skill } => {
            let k = s.skill(&skill)?;
            let revs = s.revisions(&k.id)?;
            let def = s.default_for(&k.id)?.map(|r| r.id);
            let mut o = String::new();
            for r in &revs {
                let src = match r.label_kind.as_deref() {
                    Some("publisher") => "publisher label",
                    Some(_) => "your label",
                    None => "local revision",
                };
                o.push_str(&format!(
                    "{:<14} r{:<4} {:<16} {}  {}{}\n",
                    r.version(),
                    r.seq,
                    src,
                    short(&r.digest),
                    r.created,
                    if def.as_ref() == Some(&r.id) { "  global default" } else { "" }
                ));
            }
            Ok(ok(o, json!({"skill": k.alias, "versions": revs.iter().map(rev_json).collect::<Vec<_>>()})))
        }
        Cmd::Diff { skill, other, effective, draft, upstream } => {
            let (n, v) = split(&skill);
            let k = s.skill(n)?;
            let (a, b) = if effective {
                let p = project()?;
                let l = p.lock.skills.get(&k.alias).ok_or_else(|| fail(Code::Unresolved, format!("{} is not locked in this project", k.alias)))?;
                (s.get(&l.base_digest)?, resolve::render_locked(s, &k.alias, l)?.output)
            } else if draft {
                let mut found = None;
                let pid = project().ok().map(|p| p.id);
                for (scope, id) in [("project", pid.as_deref()), ("user", None)] {
                    if let Some(d) = s.draft(&k.id, scope, id)?.filter(|_| scope == "user" || id.is_some()) {
                        found = Some(d);
                        break;
                    }
                }
                let d = found.ok_or_else(|| fail(Code::Unresolved, format!("{} has no open draft", k.alias)))?;
                (draft_base(s, &d)?, tree::read_dir(&s.work(&d.id).join("files"))?.tree)
            } else if upstream {
                let r = current_rev(s, &k, project().ok().as_ref(), v)?;
                (s.get(&r.digest)?, import::refetch(ctx, &k, &r)?.src.tree)
            } else {
                let o = other.ok_or_else(|| fail(Code::Invalid, "name two versions").hint(format!("svm diff {}@<version> <version>", k.alias)))?;
                (s.get(&s.revision(&k, v)?.digest)?, s.get(&s.revision(&k, Some(&o))?.digest)?)
            };
            let d = tree::diff(&a, &b);
            Ok(ok(if d.is_empty() { "No differences.".into() } else { d.clone() }, json!({"skill": k.alias, "from": digest(&a), "to": digest(&b), "diff": d})))
        }
        Cmd::Global { skill, unset } => {
            let (n, v) = split(&skill);
            let k = s.skill(n)?;
            if unset {
                s.db.execute("DELETE FROM defaults WHERE skill_id=?1", [&k.id])?;
                return Ok(ok(format!("{} has no global default. Existing locks are unchanged.", k.alias), json!({"skill": k.alias, "version": null})));
            }
            let r = s.revision(&k, v)?;
            s.db.execute("INSERT OR REPLACE INTO defaults VALUES(?1,?2)", [&k.id, &r.id])?;
            Ok(ok(
                format!("Default for {} is now {}. Projects that are already locked are unchanged.", k.alias, r.version()),
                json!({"skill": k.alias, "version": r.version()}),
            ))
        }
        Cmd::Init { moved_from } => init(s, root.unwrap_or(&cwd), moved_from.as_deref()),
        Cmd::Use(a) => {
            let p = project()?;
            let (n, v) = split(&a.skill);
            let k = s.skill(n)?;
            let r = s.revision(&k, v)?;
            let o = Opts { no_user: a.no_user_edits, no_project: a.no_project_edits, export_name: a.export_name, enabled: None, approve: a.ok.approve };
            let (p, notes, diff) = resolve::select(ctx, &p, &k, &r, "project", &o)?;
            selected(s, p, &k.alias, notes, diff)
        }
        Cmd::Enable { skill, project: _ } => toggle(ctx, project()?, &skill, true),
        Cmd::Disable { skill, project: _ } => toggle(ctx, project()?, &skill, false),
        Cmd::Current { skill, explain } => {
            let p = project()?;
            let v = status::project_status(s, &p, skill.as_deref())?;
            Ok(Out { text: status::text(&v, explain || skill.is_some()), project: Some(p.summary()), data: v, ..Default::default() })
        }
        Cmd::Lock { refresh, skill, ok } => lock(ctx, project()?, refresh, skill, ok),
        Cmd::Undo => {
            let p = deploy::undo(s, &project()?)?;
            Ok(Out {
                text: "Restored the previous selection, which every agent here shares. Applied files are unchanged.".into(),
                project: Some(p.summary()),
                next: Some("svm plan".into()),
                data: json!({}),
                ..Default::default()
            })
        }
        Cmd::Restore { frozen, offline: _, fetch, ok } => restore(ctx, project()?, frozen, fetch, ok),
        Cmd::Render { skill, once: _, out } => {
            let (n, v) = split(&skill);
            let k = s.skill(n)?;
            let p = project().ok();
            let t = match (v, &p) {
                (None, Some(p)) if p.lock.skills.contains_key(&k.alias) => resolve::render_locked(s, &k.alias, &p.lock.skills[&k.alias])?.output,
                _ => {
                    let r = s.revision(&k, v)?;
                    let base = s.get(&r.digest)?;
                    let o = Opts::default();
                    let r = match &p {
                        Some(p) => resolve::preview(ctx, p, &k, &base, &o)?,
                        None => resolve::resolve(s, &k, &base, None, None, &k.alias, &o)?,
                    };
                    match r {
                        Outcome::Ready(r) => r.output,
                        Outcome::Conflict(c) => return Err(fail(Code::Conflict, "your edits conflict with that version").preview(resolve::conflict_text(&c))),
                    }
                }
            };
            if let Some(d) = out {
                if d.exists() {
                    return Err(fail(Code::Conflict, format!("{} already exists", d.display())));
                }
                tree::write_dir(&d, &t)?;
                return Ok(super::commands::ok(
                    format!("Wrote {} file(s) to {}. No selection changed.", t.len(), d.display()),
                    json!({"digest": digest(&t), "path": d}),
                ));
            }
            // Raw text on purpose: this output is meant to be piped into a file or task.
            let text = String::from_utf8_lossy(&t["SKILL.md"]).into_owned();
            let text = if std::io::stdout().is_terminal() { clean(&text) } else { text };
            let mut o = super::commands::ok(text.clone(), json!({"digest": digest(&t), "instructions": text}));
            if t.len() > 1 {
                o.warnings.push(format!("{} supporting file(s) are not included; use --out <folder>", t.len() - 1));
            }
            Ok(o)
        }
        Cmd::Edit { skill, scope } => edit(ctx, project, &skill, &scope),
        Cmd::Save { skill, scope, ok } => save(ctx, project, &skill, &scope, &ok),
        Cmd::Cancel { skill, scope } => {
            let k = s.skill(split(&skill).0)?;
            let (d, _) = open_draft(ctx, &project, &k, &scope)?;
            s.remove_draft(&d.id)?;
            Ok(super::commands::ok("Discarded the draft. Selections and applied files are unchanged.", json!({"skill": k.alias})))
        }
        Cmd::Capture { skill, agent, project: _ } => {
            let p = project()?;
            let a = deploy::choose_agent(s, &p.id, agent.as_deref())?;
            capture(ctx, p, &skill, a)
        }
        Cmd::Check { skill, upstream: _ } => {
            let (n, v) = split(&skill);
            let k = s.skill(n)?;
            let r = current_rev(s, &k, project().ok().as_ref(), v)?;
            let c = import::refetch(ctx, &k, &r)?;
            let same = digest(&c.src.tree) == r.digest;
            let mut o = super::commands::ok(
                if same { format!("{} {} matches its source.", k.alias, r.version()) } else { format!("{} has changed since {}.", k.alias, r.version()) },
                json!({"skill": k.alias, "version": r.version(), "changed": !same, "commit": c.src.commit, "digest": digest(&c.src.tree)}),
            );
            o.next = (!same).then(|| format!("svm update {} --preview", k.alias));
            Ok(o)
        }
        Cmd::Update { skill, preview, ok } => update(ctx, project()?, &skill, preview, ok),
        Cmd::Plan { agent, replace_drift, allow_conflict } => {
            let p = project()?;
            let o = PlanOpts { agent: deploy::choose_agent(s, &p.id, agent.as_deref())?, replace_drift, allow_conflict, ..Default::default() };
            let pl = deploy::plan(s, &p, &o)?;
            deploy::save_plan(s, &p, &pl, &o)?;
            let none = pl.changes().next().is_none() && pl.blocked.is_empty();
            Ok(Out {
                text: format!("Project {}  {}\nAgent   {}\nPlan    {}\n\n{}", p.alias, p.root.display(), pl.agent.title(), pl.id, pl.text()),
                data: pl.data(),
                warnings: pl.warnings.clone(),
                next: (!none && pl.blocked.is_empty()).then(|| format!("svm apply --plan {}", pl.id)),
                project: Some(p.summary()),
            })
        }
        Cmd::Apply { plan } => apply(s, &project()?, &plan),
        Cmd::Rollback { agent, project: _, to, preview, replace_drift, allow_conflict, ok } => {
            let p = project()?;
            let agent = deploy::choose_agent(s, &p.id, agent.as_deref())?;
            let last: i64 =
                s.db.query_row("SELECT COALESCE(MAX(n),0) FROM generations WHERE project_id=?1 AND adapter=?2", [p.id.as_str(), agent.adapter()], |r| {
                    r.get(0)
                })?;
            if last == 0 {
                return Err(fail(Code::Unresolved, format!("nothing has been applied for {} in this project", agent.title())));
            }
            // An uninstall removed files; it is not a state to go back to.
            let n: Option<i64> = s.db.query_row(
                "SELECT MAX(n) FROM generations WHERE project_id=?1 AND adapter=?4 AND kind<>'uninstall' AND ((?2 IS NULL AND n<?3) OR n=?2)",
                rusqlite::params![p.id, to, last, agent.adapter()],
                |r| r.get(0),
            )?;
            let n = n.ok_or_else(|| fail(Code::Unresolved, "there is no such applied generation to return to").hint("svm generations"))?;
            let o = PlanOpts { agent, rollback_to: Some(n), replace_drift, allow_conflict, ..Default::default() };
            reviewed_plan(ctx, &p, o, preview, &ok, &format!("roll back to generation {n}"))
        }
        Cmd::Uninstall { agent, preview, ok } => {
            let p = project()?;
            let agent = deploy::choose_agent(s, &p.id, agent.as_deref())?;
            reviewed_plan(ctx, &p, PlanOpts { agent, uninstall: true, ..Default::default() }, preview, &ok, "remove these managed exports")
        }
        Cmd::Conflicts { agent } => {
            let p = project()?;
            let agents = match agent {
                Some(a) => vec![Agent::parse(&a)?],
                None => agent::ALL.to_vec(),
            };
            let mut found = vec![];
            for a in agents {
                found.extend(deploy::clashes(s, &p, a)?);
            }
            let t: Vec<_> = found.iter().map(|c| format!("{:<12} {:<17} {}", c.agent.title(), c.kind.replace('_', " "), clean(&c.detail))).collect();
            Ok(Out {
                text: if t.is_empty() { "No name conflicts for the selected skills.".into() } else { t.join("\n") },
                data: json!({"conflicts": found}),
                next: (!found.is_empty()).then(|| "svm use <skill>@<version> --as <another name>".into()),
                project: Some(p.summary()),
                ..Default::default()
            })
        }
        Cmd::Generations => {
            let p = project()?;
            let mut q = s.db.prepare("SELECT n,kind,created,lock,adapter FROM generations WHERE project_id=?1 ORDER BY n")?;
            let rows: Vec<(i64, String, String, String, String)> =
                q.query_map([&p.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
            let (mut t, mut d) = (String::new(), vec![]);
            for (n, kind, at, l, adapter) in rows {
                let l = parse_lock(&l)?;
                let v: Vec<_> = l.skills.iter().filter(|(_, l)| l.enabled).map(|(a, l)| format!("{a}@{}", l.version)).collect();
                t.push_str(&format!("{n:<4} {adapter:<9} {kind:<10} {at}  {}\n", v.join(" ")));
                d.push(json!({"n": n, "adapter": adapter, "kind": kind, "at": at, "skills": v}));
            }
            Ok(Out {
                text: if d.is_empty() { "Nothing has been applied.".into() } else { t },
                data: json!({"generations": d}),
                project: Some(p.summary()),
                ..Default::default()
            })
        }
        Cmd::Recover => {
            let done = deploy::recover(s)?;
            let t: Vec<_> = done.iter().map(|(p, op, what)| format!("{}: {what} ({op})", p.display())).collect();
            Ok(ok(if t.is_empty() { "Nothing to recover.".into() } else { t.join("\n") }, json!({"recovered": t})))
        }
        Cmd::Doctor { agent } => doctor(s, project().ok(), agent),
        Cmd::Observe { agent } => {
            let p = project()?;
            let a = deploy::choose_agent(s, &p.id, agent.as_deref())?;
            observe(s, p, a)
        }
        Cmd::Projects => {
            let mut q = s.db.prepare(
                "SELECT p.id,p.root,(SELECT group_concat(adapter||':'||name,' ') FROM deployments d WHERE d.project_id=p.id) FROM projects p ORDER BY root",
            )?;
            let rows: Vec<(String, String, Option<String>)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
            let t: Vec<_> = rows.iter().map(|(i, r, e)| format!("{i}  {r}   exports: {}", e.as_deref().unwrap_or("none"))).collect();
            Ok(ok(
                if t.is_empty() { "No projects.".into() } else { t.join("\n") },
                json!({"projects": rows.iter().map(|(i, r, e)| json!({"id": i, "root": r, "exports": e})).collect::<Vec<_>>()}),
            ))
        }
        Cmd::Diagnostics { operation, export, clear } => {
            if clear {
                let n = s.db.execute("DELETE FROM diagnostics", [])?;
                return Ok(ok(format!("Deleted {n} entries. Backups, locks and rollback history are unchanged."), json!({"deleted": n})));
            }
            let v = diagnostics::list(s, operation.as_deref())?;
            if let Some(f) = export {
                let mut h = fs::OpenOptions::new().write(true).create_new(true).open(&f)?;
                h.write_all(&serde_json::to_vec_pretty(&json!({"diagnostics": v}))?)?;
                return Ok(ok(format!("Wrote {}.", f.display()), json!({"file": f})));
            }
            let mut t = String::new();
            for e in &v {
                let f = |k: &str| clean(e[k].as_str().unwrap_or("-"));
                t.push_str(&format!(
                    "{}  {}  {:<16} {:<9} {:<12} {}  {}@{}  {}\n",
                    f("timestamp"),
                    f("operation_id"),
                    f("operation"),
                    f("stage"),
                    f("status"),
                    f("agent"),
                    f("skill_id"),
                    f("version"),
                    f("error")
                ));
            }
            Ok(ok(if v.is_empty() { "No failed or interrupted operations are recorded.".into() } else { t }, json!({"diagnostics": v})))
        }
        Cmd::Activity { cmd } => activity(s, cmd),
        Cmd::Bundle { cmd } => match cmd {
            BundleCmd::Export { file, include_personal } => Ok(ok(bundle::export(ctx, &project()?, &file, include_personal)?, json!({"file": file}))),
            BundleCmd::Import { file, ok: a } => Ok(ok(bundle::import(ctx, &file, &a.approve)?, json!({"file": file}))),
        },
        Cmd::Plugin { cmd: PluginCmd::Export { out } } => {
            let custom = std::env::var_os("SVM_HOME").is_some().then_some(s.home.as_path());
            Ok(ok(plugin::export(&out, custom)?, json!({"path": out})))
        }
        Cmd::Backup { dir } => backup(s, &dir),
    }
}

fn create_in_editor(ctx: &Ctx, mut a: ImportArgs) -> Res<Out> {
    let tmp = ctx.store.home.join("work").join(format!("{}.md", new_id("new")));
    fs::write(&tmp, "")?;
    let r = (|| {
        run_editor(&tmp)?;
        a.stdin = false;
        a.source = Some(tmp.to_string_lossy().into_owned());
        if fs::read(&tmp)?.is_empty() {
            return Err(fail(Code::ReviewRequired, "cancelled; the text was empty"));
        }
        if a.name.is_none() {
            print!("name: ");
            std::io::stdout().flush()?;
            let mut n = String::new();
            std::io::stdin().read_line(&mut n)?;
            a.name = Some(n.trim().to_owned());
        }
        let mut src = import::read(ctx, &a)?;
        src.kind = "text";
        src.locator = format!("text:{}", uuid::Uuid::new_v4().simple());
        import::run(ctx, &a, src)
    })();
    let _ = fs::remove_file(&tmp);
    r
}

fn run_editor(p: &Path) -> Res<()> {
    let e = std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).unwrap_or_else(|_| "vi".into());
    // The editor is the user's own setting and may carry arguments, such as "code --wait".
    let st = std::process::Command::new("sh").arg("-c").arg(format!("{e} \"$1\"")).arg("sh").arg(p).status()?;
    if !st.success() {
        return Err(fail(Code::Io, "the editor reported an error"));
    }
    Ok(())
}

fn list(s: &Store, category: Option<String>, tag: Option<String>, search: Option<String>) -> Res<Out> {
    let has = |a: &str, b: &str| a.to_lowercase().contains(&b.to_lowercase());
    let all = s.skills()?;
    let hit: Vec<_> = all
        .iter()
        .filter(|k| category.as_ref().is_none_or(|c| k.category.eq_ignore_ascii_case(c)))
        .filter(|k| tag.as_ref().is_none_or(|t| k.tags.iter().any(|x| x.eq_ignore_ascii_case(t))))
        .filter(|k| {
            search.as_ref().is_none_or(|q| [&k.alias, &k.upstream_name, &k.title, &k.category].iter().any(|f| has(f, q)) || k.tags.iter().any(|t| has(t, q)))
        })
        .collect();
    let (mut t, mut d) = (String::new(), vec![]);
    for k in &hit {
        let vs: Vec<_> = s.revisions(&k.id)?.iter().map(Revision::version).collect();
        t.push_str(&format!(
            "{:<28} {:<28} {:<14} {:<20} {}  [{}]\n",
            k.alias,
            clean(&k.title),
            clean(&k.category),
            clean(&k.tags.join(",")),
            clean(&k.portable_source()),
            vs.join(" ")
        ));
        let mut v = json!(k);
        v["versions"] = json!(vs);
        d.push(v);
    }
    let mut o = ok(t, json!({"skills": d}));
    if hit.is_empty() {
        o.text = if all.is_empty() { "The catalog is empty.".into() } else { "No skill matches these filters.".into() };
        o.next = Some(if all.is_empty() { "svm import <file, folder or source>" } else { "svm list" }.into());
    }
    Ok(o)
}

fn init(s: &Store, dir: &Path, moved: Option<&Path>) -> Res<Out> {
    let dir = dir.canonicalize()?;
    for name in ["skills.toml", "skills.lock"] {
        if fs::symlink_metadata(dir.join(name)).is_err() && (name == "skills.toml" || moved.is_none()) {
            let mut f = fs::OpenOptions::new().write(true).create_new(true).open(dir.join(name))?;
            f.write_all(if name == "skills.toml" {
                b"schema = 1\n"
            } else {
                b"# Generated by svm. Change selections with svm commands.\nschema = 1\n\n[skills]\n"
            })?;
        }
    }
    let p = Project::load(&dir)?;
    if let Some(old) = moved {
        if old.join("skills.toml").exists() {
            return Err(fail(Code::Conflict, format!("{} still contains a project", old.display())));
        }
        // The old folder may be gone, so compare against the paths recorded in the catalog.
        let old = std::path::absolute(old)?;
        let oid = project_id(&old);
        let known: bool = s.db.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)", [&oid], |r| r.get(0))?;
        if !known {
            return Err(fail(Code::Unresolved, format!("{} is not a registered project", old.display())).hint("svm projects"));
        }
        if deploy::pending(s, &oid)? {
            return Err(fail(Code::RecoveryRequired, "that project has an interrupted change; move it back and run svm recover first"));
        }
        let tx = s.db.unchecked_transaction()?;
        for t in ["deployments", "generations", "selection_history", "plans", "edits", "drafts", "observations", "events", "diagnostics"] {
            tx.execute(&format!("UPDATE {t} SET project_id=?1 WHERE project_id=?2"), [&p.id, &oid])?;
        }
        tx.execute("DELETE FROM projects WHERE id=?1", [&oid])?;
        tx.commit()?;
    }
    p.register(s)?;
    let mut o = ok(format!("Managing skills in {}.", p.root.display()), json!({}));
    o.project = Some(p.summary());
    let stale = p.stale();
    if !stale.is_empty() {
        o.next = Some("svm lock".into());
    } else if s.skills()?.iter().any(|k| matches!(s.default_for(&k.id), Ok(Some(_)))) {
        o.next = Some("svm lock   (adopts your global defaults here)".into());
    }
    Ok(o)
}

fn selected(s: &Store, p: Project, alias: &str, notes: Vec<String>, diff: String) -> Res<Out> {
    let v = status::project_status(s, &p, Some(alias))?;
    Ok(Out {
        text: format!("{}{}", if diff.is_empty() { String::new() } else { format!("{diff}\n") }, status::text(&v, true)),
        data: json!({"status": v["skills"][0], "diff": diff}),
        warnings: notes,
        project: Some(p.summary()),
        next: None,
    })
}

fn toggle(ctx: &Ctx, p: Project, skill: &str, on: bool) -> Res<Out> {
    let s = &ctx.store;
    let k = s.skill(skill)?;
    let l = p.lock.skills.get(&k.alias);
    p.stale().iter().find(|m| m.split(' ').next() == Some(&k.alias)).map_or(Ok(()), |m| Err(fail(Code::Unresolved, m.clone()).hint("svm lock")))?;
    let r = match l {
        Some(l) => s.revisions(&k.id)?.into_iter().find(|r| r.version() == l.version && r.digest == l.base_digest),
        None => s.default_for(&k.id)?,
    }
    .ok_or_else(|| fail(Code::Unresolved, format!("{} is not selected here", k.alias)).hint(format!("svm use {}@<version> --project", k.alias)))?;
    if let Some(l) = l {
        // Keep the exact locked inputs; only the switch changes.
        let out = resolve::render_locked(s, &k.alias, l)?.output;
        if on {
            resolve::export_name_for(&p, &k.alias, &Opts::default())?;
        }
        let user = l.edits.iter().find(|d| Some(*d) != l.project_edit.as_ref()).cloned();
        let c = resolve::Choice {
            sk: &k,
            rev: &r,
            user,
            project: l.project_edit.clone(),
            output: &out,
            export_name: l.export_name.clone(),
            enabled: on,
            by: "project",
        };
        let p = resolve::commit(ctx, &p, c)?;
        return selected(s, p, &k.alias, vec![], String::new());
    }
    let (p, notes, _) = resolve::select(ctx, &p, &k, &r, "project", &Opts { enabled: Some(on), ..Default::default() })?;
    selected(s, p, &k.alias, notes, String::new())
}

fn lock(ctx: &Ctx, mut p: Project, refresh: bool, only: Option<String>, a: Approve) -> Res<Out> {
    let s = &ctx.store;
    let only = only.map(|o| s.skill(&o).map(|k| k.alias)).transpose()?;
    let stale = p.stale();
    let mut notes = vec![];
    let mut changed = vec![];
    let is_stale = |x: &str| stale.iter().any(|m| m.split(' ').next() == Some(x));
    for (alias, m) in p.manifest.skills.clone() {
        let wanted = refresh && only.as_ref().is_none_or(|o| *o == alias);
        if !is_stale(&alias) && !wanted {
            continue;
        }
        let k = s.skill(&alias)?;
        if k.portable_source() != m.source || k.subpath != m.path {
            return Err(fail(
                Code::Unresolved,
                format!(
                    "{alias} in skills.toml comes from {} {}, but your catalog has {} {}",
                    clean(&m.source),
                    clean(&m.path),
                    k.portable_source(),
                    k.subpath
                ),
            )
            .hint("import that source, or fix skills.toml"));
        }
        let r = s.revision(&k, Some(&m.version))?;
        let o = Opts {
            enabled: Some(m.enabled),
            export_name: Some(m.export_name.clone().unwrap_or(alias.clone())),
            approve: a.approve.clone(),
            ..Default::default()
        };
        let (np, n, _) = resolve::select(ctx, &p, &k, &r, "project", &o)?;
        p = np;
        notes.extend(n);
        changed.push(alias);
    }
    for k in s.skills()? {
        if p.manifest.skills.contains_key(&k.alias) {
            continue;
        }
        let have = p.lock.skills.contains_key(&k.alias);
        let wanted = refresh && only.as_ref().is_none_or(|o| *o == k.alias);
        if let Some(r) = s.default_for(&k.id)? {
            if !have || wanted {
                let (np, n, _) = resolve::select(ctx, &p, &k, &r, "global", &Opts { enabled: Some(true), approve: a.approve.clone(), ..Default::default() })?;
                p = np;
                notes.extend(n);
                changed.push(k.alias);
            }
        } else if have && wanted {
            let mut l = p.lock.clone();
            l.skills.remove(&k.alias);
            deploy::write_selection(s, &p, &p.manifest_text, &lock_text(&l))?;
            p = Project::load(&p.root)?;
            changed.push(k.alias);
        }
    }
    // Entries whose explicit choice was deleted from skills.toml.
    let mut l = p.lock.clone();
    l.skills.retain(|a, e| e.selected_by == "global" || p.manifest.skills.contains_key(a));
    if l.skills.len() != p.lock.skills.len() {
        deploy::write_selection(s, &p, &p.manifest_text, &lock_text(&l))?;
        p = Project::load(&p.root)?;
        changed.push("removed entries".into());
    }
    Ok(Out {
        text: if changed.is_empty() { "The lock is up to date.".into() } else { format!("Locked: {}", changed.join(", ")) },
        data: json!({"locked": changed}),
        warnings: notes,
        project: Some(p.summary()),
        next: Some("svm plan".into()),
    })
}

fn restore(ctx: &Ctx, p: Project, frozen: bool, fetch: bool, a: Approve) -> Res<Out> {
    if !frozen {
        return Err(fail(Code::Invalid, "restore only verifies an exact lock").hint("svm restore --frozen"));
    }
    p.require_fresh()?;
    let s = &ctx.store;
    if fetch {
        for (alias, l) in &p.lock.skills {
            if s.is_approved_base(&l.base_digest)? && s.get(&l.base_digest).is_ok() {
                continue;
            }
            let (Some(repo), Some(commit)) = (l.source.strip_prefix("github:"), &l.commit) else {
                return Err(fail(Code::Unresolved, format!("{alias} cannot be downloaded from {}", clean(&l.source))).hint("svm bundle import <file>"));
            };
            let path = if l.path.is_empty() { "." } else { &l.path };
            let args = ImportArgs {
                source: Some(format!("github:{repo}")),
                path: Some(path.into()),
                rref: Some(commit.clone()),
                alias: Some(alias.clone()),
                ok: a.clone(),
                ..Default::default()
            };
            let mut src = import::read(ctx, &args)?;
            let mut derivative = false;
            if digest(&src.tree) != l.base_digest {
                // The lock may describe an instructions-only derivative of this commit.
                let (t, _) = skill::instructions_only(&src.tree, &src.executable);
                if digest(&t) != l.base_digest {
                    return Err(fail(Code::Conflict, format!("{alias}: the downloaded files do not match the lock")));
                }
                derivative = true;
            }
            src.rref = Some(commit.clone());
            let declared = skill::parse(&String::from_utf8_lossy(&src.tree["SKILL.md"])).ok().and_then(|m| m.version());
            let auto = l.version.strip_prefix('r').is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()));
            let label = (!auto && declared.as_deref() != Some(&l.version)).then(|| l.version.clone());
            import::run(ctx, &ImportArgs { instructions_only: derivative, label, ..args }, src)?;
        }
    }
    let mut out = vec![];
    for (alias, l) in &p.lock.skills {
        let r = resolve::render_locked(s, alias, l)?;
        s.put(&r.output)?;
        out.push(json!({"skill": alias, "version": l.version, "output_digest": l.output_digest}));
    }
    p.register(s)?;
    let t: String = p.lock.skills.iter().map(|(a, l)| format!("verified {a}@{}  {}\n", l.version, short(&l.output_digest))).collect();
    Ok(Out {
        text: format!("{t}Every locked input is available and reproduces the same output."),
        data: json!({"verified": out}),
        project: Some(p.summary()),
        next: Some("svm plan".into()),
        ..Default::default()
    })
}

fn current_rev(s: &Store, k: &Skill, p: Option<&Project>, v: Option<&str>) -> Res<Revision> {
    if v.is_some() {
        return s.revision(k, v);
    }
    let all = s.revisions(&k.id)?;
    if let Some(l) = p.and_then(|p| p.lock.skills.get(&k.alias)) {
        if let Some(r) = all.iter().find(|r| r.digest == l.base_digest && r.version() == l.version) {
            return Ok(r.clone());
        }
    }
    all.last().cloned().ok_or_else(|| fail(Code::Unresolved, format!("{} has no saved revision", k.alias)))
}

// ---- drafts

fn draft_base(s: &Store, d: &Draft) -> Res<Tree> {
    let base = s.get(&s.revision_by_id(&d.revision_id)?.digest)?;
    if d.scope == "user" {
        return Ok(base);
    }
    match &d.user_edit {
        None => Ok(base),
        Some(u) => {
            let e = s.edit(u)?.ok_or_else(|| fail(Code::Unresolved, "the personal edit behind this draft is missing"))?;
            resolve::apply_edit(&s.get(u)?, &e, &base)
        }
    }
}

fn open_draft(ctx: &Ctx, project: &impl Fn() -> Res<Project>, k: &Skill, sc: &Scope) -> Res<(Draft, Option<Project>)> {
    let p = if sc.project { Some(project()?) } else { None };
    let (scope, pid) = if sc.project { ("project", p.as_ref().map(|p| p.id.as_str())) } else { ("user", None) };
    let d = ctx
        .store
        .draft(&k.id, scope, pid)?
        .ok_or_else(|| fail(Code::Unresolved, format!("{} has no open {scope} draft", k.alias)).hint(format!("svm edit {} --{scope}", k.alias)))?;
    Ok((d, p))
}

fn edit(ctx: &Ctx, project: impl Fn() -> Res<Project>, skill: &str, sc: &Scope) -> Res<Out> {
    let s = &ctx.store;
    let (n, v) = split(skill);
    let k = s.skill(n)?;
    let p = if sc.project { Some(project()?) } else { project().ok() };
    let (scope, pid) = if sc.project { ("project", p.as_ref().map(|p| p.id.clone())) } else { ("user", None) };
    let (d, resumed) = match s.draft(&k.id, scope, pid.as_deref())? {
        Some(d) => (d, true),
        None => {
            let (rev, start, user_edit) = if let (true, Some(p)) = (sc.project, &p) {
                if v.is_some() {
                    return Err(fail(Code::Invalid, "a project edit always builds on the version selected here").hint(format!("svm use {skill} --project")));
                }
                p.require_fresh()?;
                let l = p.lock.skills.get(&k.alias).ok_or_else(|| {
                    fail(Code::Unresolved, format!("{} is not selected here", k.alias)).hint(format!("svm use {}@<version> --project", k.alias))
                })?;
                let user = l.edits.iter().find(|d| Some(*d) != l.project_edit.as_ref()).cloned();
                (current_rev(s, &k, Some(p), None)?, resolve::render_locked(s, &k.alias, l)?.layer, user)
            } else {
                let rev = current_rev(s, &k, p.as_ref(), v)?;
                let base = s.get(&rev.digest)?;
                let start = match resolve::resolve(s, &k, &base, None, None, &k.alias, &Opts::default())? {
                    Outcome::Ready(r) => match (&r.user, r.fresh.first()) {
                        (_, Some((_, _, t))) => t.clone(),
                        (Some(e), None) => s.get(&e.result)?,
                        _ => base,
                    },
                    Outcome::Conflict(_) => {
                        return Err(fail(Code::Conflict, format!("your personal edit conflicts with {}", rev.version())).hint(format!(
                            "svm use {}@{} --project opens a draft with all three versions",
                            k.alias,
                            rev.version()
                        )))
                    }
                };
                (rev, start, None)
            };
            let d = Draft { id: new_id("dr"), skill_id: k.id.clone(), scope: scope.into(), project_id: pid, revision_id: rev.id, user_edit, conflict: false };
            tree::write_dir(&s.work(&d.id).join("files"), &start)?;
            s.add_draft(&d)?;
            (d, false)
        }
    };
    let dir = s.work(&d.id).join("files");
    if ctx.interactive {
        run_editor(&dir.join("SKILL.md"))?;
    }
    let mut o = ok(
        format!("{} {scope} draft of {}: {}", if resumed { "Resumed" } else { "Opened" }, k.alias, dir.display()),
        json!({"skill": k.alias, "scope": scope, "draft": dir, "resumed": resumed, "conflict": d.conflict}),
    );
    o.next = Some(format!("edit the files there, then svm save {} --{scope}", k.alias));
    Ok(o)
}

fn save(ctx: &Ctx, project: impl Fn() -> Res<Project>, skill: &str, sc: &Scope, a: &Approve) -> Res<Out> {
    let s = &ctx.store;
    let k = s.skill(split(skill).0)?;
    let (d, p) = open_draft(ctx, &project, &k, sc)?;
    let base = draft_base(s, &d)?;
    let r = tree::read_dir(&s.work(&d.id).join("files"))?;
    if let Some(f) = tree::has_markers(&r.tree) {
        return Err(
            fail(Code::Conflict, format!("{f} still contains conflict markers")).hint(format!("edit {}", s.work(&d.id).join("files").join(f).display()))
        );
    }
    let v = skill::validate(&r.tree, &r.executable)?;
    if !v.unsupported.is_empty() {
        return Err(fail(Code::Unsupported, format!("this draft cannot be activated: {}", v.unsupported.join("; "))));
    }
    let base_name = skill::parse(&String::from_utf8_lossy(&base["SKILL.md"]))?.name;
    if v.meta.name != base_name {
        return Err(fail(Code::Invalid, "an edit cannot change the skill's name").hint(format!("svm use {}@<version> --as {}", k.alias, v.meta.name)));
    }
    let rev = s.revision_by_id(&d.revision_id)?;
    let locked = p.as_ref().and_then(|p| p.lock.skills.get(&k.alias)).cloned();
    let text = tree::diff(&base, &r.tree);
    let text = if text.is_empty() { "The draft is the same as its base, so this removes the edit.\n".into() } else { text };
    if let (Some(l), false) = (&locked, d.conflict) {
        let user = l.edits.iter().find(|x| Some(*x) != l.project_edit.as_ref());
        if l.base_digest != rev.digest || user != d.user_edit.as_ref() {
            return Err(fail(Code::Conflict, format!("this draft was made for {}, but the project selection has changed since", rev.version())).hint(format!(
                "select {}@{} again to save it, or svm cancel {} --project",
                k.alias,
                rev.version(),
                k.alias
            )));
        }
    }
    ctx.approve(&text, &digest(&r.tree), &a.approve, "save this edit")?;
    let e = if r.tree == base {
        None
    } else {
        let (e, obj) = resolve::make_edit(&k.id, &d.scope, d.project_id.as_deref(), &base, &r.tree, None)?;
        s.put(&base)?;
        resolve::persist(ctx, &[(e.clone(), obj, r.tree.clone())])?;
        Some(e)
    };
    let Some(p) = p else {
        if e.is_none() {
            s.db.execute("DELETE FROM user_heads WHERE skill_id=?1 AND base=?2", [&k.id, &rev.digest])?;
        }
        s.remove_draft(&d.id)?;
        let mut o = ok(
            format!("Saved your personal edit of {}@{}. Locked projects keep their current result.", k.alias, rev.version()),
            json!({"skill": k.alias, "edit": e.map(|e| e.digest)}),
        );
        o.next = Some(if d.conflict { format!("svm use {}@{} --project", k.alias, rev.version()) } else { format!("svm lock --refresh {}", k.alias) });
        return Ok(o);
    };
    let name = resolve::export_name_for(&p, &k.alias, &Opts::default())?;
    let out = resolve::export(&r.tree, &name)?;
    let enabled = locked.is_none_or(|l| l.enabled);
    let c =
        resolve::Choice { sk: &k, rev: &rev, user: d.user_edit.clone(), project: e.map(|e| e.digest), output: &out, export_name: name, enabled, by: "project" };
    let p = resolve::commit(ctx, &p, c)?;
    s.remove_draft(&d.id)?;
    selected(s, p, &k.alias, vec![], String::new())
}

fn capture(ctx: &Ctx, p: Project, skill: &str, agent: Agent) -> Res<Out> {
    let s = &ctx.store;
    let k = s.skill(skill)?;
    p.require_fresh()?;
    let l = p.lock.skills.get(&k.alias).ok_or_else(|| fail(Code::Unresolved, format!("{} is not selected here", k.alias)))?;
    let owned = deploy::deployments(s, &p.id, agent)?;
    let dep = owned.get(&l.export_name).ok_or_else(|| fail(Code::Unresolved, format!("{} has no applied copy", k.alias)))?;
    let mut t = deploy::on_disk(&p.root, agent, &l.export_name)?.ok_or_else(|| fail(Code::Unresolved, "the applied copy is missing"))?;
    if digest(&t) == dep.digest {
        return Ok(ok("The applied copy has no hand-made changes.", json!({"skill": k.alias})));
    }
    if dep.digest != l.output_digest {
        return Err(fail(
            Code::Conflict,
            format!("the applied copy is {}, but {} is selected; its changes belong to the applied version", dep.version, l.version),
        )
        .hint(format!("svm use {}@{} --project selects the applied version for every agent", k.alias, dep.version)));
    }
    if s.draft(&k.id, "project", Some(&p.id))?.is_some() {
        return Err(fail(Code::Conflict, "a project draft is already open").hint(format!("svm save {0} --project, or svm cancel {0} --project", k.alias)));
    }
    let layer = resolve::render_locked(s, &k.alias, l)?.layer;
    let original = skill::parse(&String::from_utf8_lossy(&layer["SKILL.md"]))?.name;
    let text = t.get("SKILL.md").map(|b| String::from_utf8_lossy(b).into_owned()).ok_or_else(|| fail(Code::Invalid, "the applied copy has no SKILL.md"))?;
    t.insert("SKILL.md".into(), skill::set_name(&text, &original)?.into_bytes());
    let user_edit = l.edits.iter().find(|d| Some(*d) != l.project_edit.as_ref()).cloned();
    let d = Draft {
        id: new_id("dr"),
        skill_id: k.id.clone(),
        scope: "project".into(),
        project_id: Some(p.id.clone()),
        revision_id: current_rev(s, &k, Some(&p), None)?.id,
        user_edit,
        conflict: false,
    };
    let dir = s.work(&d.id).join("files");
    tree::write_dir(&dir, &t)?;
    s.add_draft(&d)?;
    let mut o = ok(format!("Copied the changes into a project draft: {}\n{}", dir.display(), tree::diff(&layer, &t)), json!({"skill": k.alias, "draft": dir}));
    o.next = Some(format!("svm save {} --project", k.alias));
    Ok(o)
}

fn update(ctx: &Ctx, p: Project, skill: &str, preview: bool, a: Approve) -> Res<Out> {
    let s = &ctx.store;
    let k = s.skill(skill)?;
    p.require_fresh()?;
    let cur = current_rev(s, &k, Some(&p), None)?;
    let c = import::refetch(ctx, &k, &cur)?;
    let new = &c.src.tree;
    if digest(new) == cur.digest {
        return Ok(ok(format!("{} is up to date at {}.", k.alias, cur.version()), json!({"skill": k.alias, "changed": false})));
    }
    let r = resolve::preview(ctx, &p, &k, new, &Opts::default())?;
    let old = s.get(&cur.digest)?;
    let mut text = format!("Update {} from {}\n\nSource changes\n{}", k.alias, cur.version(), c.text(Some(&old)));
    let (result, conflict) = match &r {
        Outcome::Ready(r) => {
            let before = resolve::locked_output(ctx, &p, &k.alias);
            text.push_str(&format!("\nEffect on this project, with your edits\n{}", tree::diff(&before, &r.output)));
            (digest(&r.output), false)
        }
        Outcome::Conflict(c) => {
            text.push_str(&format!("\n{}", resolve::conflict_text(c)));
            (digest(&c.merged), true)
        }
    };
    text.push_str("\nMerging cannot detect instructions that contradict each other. Read the result before approving.\n");
    let id = tree::sha(format!("{}{result}", digest(new)).as_bytes());
    if preview {
        let mut o =
            ok(text.clone(), json!({"skill": k.alias, "changed": true, "conflict": conflict, "approve": &id[..16], "commit": c.src.commit, "preview": text}));
        o.warnings = c.warnings;
        o.next = Some(format!("svm update {} --approve {}", k.alias, &id[..16]));
        return Ok(o);
    }
    ctx.approve(&text, &id, &a.approve, if conflict { "save this source and open a draft to resolve the conflict" } else { "save and select this update" })?;
    let mut notes = vec![];
    let mut label = c.meta.version().filter(|v| skill::valid_label(v));
    if let Some(l) = &label {
        if s.revisions(&k.id)?.iter().any(|r| r.label.as_ref() == Some(l) && r.digest != digest(new)) {
            notes.push(format!("the publisher reused the label {l} for different content; this version gets a local number"));
            label = None;
        }
    }
    let (rev, _) = s.add_revision(&k, new, label.as_deref().map(|l| (l, "publisher")), c.src.commit.as_deref(), c.src.rref.as_deref(), &c.origin())?;
    // The combined result was approved above; bind the selection to exactly that output.
    let o = Opts { approve: Some(result), ..Default::default() };
    let by = p.lock.skills.get(&k.alias).map_or("project", |_| "project");
    let (p, n, diff) = resolve::select(ctx, &p, &k, &rev, by, &o)?;
    notes.extend(n);
    selected(s, p, &k.alias, notes, diff)
}

// ---- applying

fn apply(s: &Store, p: &Project, id: &str) -> Res<Out> {
    let (r, pl) = deploy::apply(s, p, id)?;
    Ok(match r {
        Applied::NoChange => {
            Out { text: "Already applied. No changes.".into(), data: json!({"changed": false}), project: Some(p.summary()), ..Default::default() }
        }
        Applied::Generation(n, op) => Out {
            text: format!(
                "{} as generation {n} and verified on disk.\n{}{}Start a new {} task to use the new instructions.",
                if pl.rollback.is_some() { "Rolled back" } else { "Applied" },
                pl.actions.iter().map(|a| format!("{:<17} {}\n", a.action, a.path)).collect::<String>(),
                pl.rollback.as_ref().map(deploy::rollback_text).unwrap_or_default(),
                pl.agent.title()
            ),
            data: json!({"changed": true, "generation": n, "operation_id": op, "plan": pl.data()}),
            warnings: pl.warnings.clone(),
            next: Some(format!("svm observe --agent {}   (checks that {} lists it)", pl.agent.key(), pl.agent.title())),
            project: Some(p.summary()),
        },
    })
}

fn reviewed_plan(ctx: &Ctx, p: &Project, o: PlanOpts, preview: bool, a: &Approve, what: &str) -> Res<Out> {
    let s = &ctx.store;
    let pl = deploy::plan(s, p, &o)?;
    if !pl.blocked.is_empty() {
        return Err(fail(Code::Conflict, format!("this is blocked:\n  {}", pl.blocked.join("\n  "))));
    }
    if preview {
        return Ok(Out {
            text: format!("Plan    {}\n\n{}", pl.id, pl.text()),
            data: pl.data(),
            warnings: pl.warnings.clone(),
            next: Some(format!("repeat without --preview and with --approve {}", pl.id)),
            project: Some(p.summary()),
        });
    }
    ctx.approve(&pl.text(), &pl.id, &a.approve, what)?;
    deploy::save_plan(s, p, &pl, &o)?;
    apply(s, p, &pl.id)
}

// ---- checks and maintenance

fn doctor(s: &Store, p: Option<Project>, only: Option<String>) -> Res<Out> {
    let only = only.map(|a| Agent::parse(&a)).transpose()?;
    let mut lines: Vec<(bool, String)> = vec![];
    let mut objects = 0;
    let mut bad = vec![];
    for e in fs::read_dir(s.home.join("objects"))? {
        let n = e?.file_name().to_string_lossy().into_owned();
        if tree::is_digest(&n) {
            objects += 1;
            if s.get(&n).is_err() {
                bad.push(short(&n).to_owned());
            }
        }
    }
    lines.push((bad.is_empty(), format!("catalog: {objects} stored objects, {} corrupted {}", bad.len(), bad.join(" "))));
    let mut next = None;
    // Versions whose files are gone: they are listed, but cannot be selected or restored.
    let mut lost = vec![];
    for k in s.skills()? {
        for r in s.revisions(&k.id)?.into_iter().filter(|r| !s.home.join("objects").join(&r.digest).is_dir()) {
            lost.push(format!("{}@{}", k.alias, r.version()));
        }
    }
    if lost.is_empty() {
        lines.push((true, "catalog: the files of every saved version are present".into()));
    } else {
        lines.push((false, format!("catalog: files are missing for {}", lost.join(", "))));
    }
    if !lost.is_empty() || !bad.is_empty() {
        next = Some("import those versions again, or use a folder made by svm backup".to_owned());
    }
    for a in agent::ALL.into_iter().filter(|a| only.is_none_or(|o| o == *a)) {
        match observe::binary(a, &s.config()?) {
            Ok(b) => lines.push((true, format!("{}: {}", a.key(), b.display()))),
            Err(e) => lines.push((only.is_none(), format!("{}: {}", a.key(), e.msg))),
        }
        let (fine, what) = plugin::installed(a);
        lines.push((fine, format!("{}: management plugin {what}", a.key())));
        if !fine && next.is_none() {
            next = Some("svm plugin export --out <new folder>, then install it again".into());
        }
    }
    if let Some(p) = &p {
        let ids = deploy::pending_ids(s, &p.id)?;
        let pend = !ids.is_empty();
        lines.push((
            !pend,
            if pend { format!("project: an interrupted change needs svm recover ({})", ids.join(", ")) } else { "project: no interrupted change".into() },
        ));
        if pend {
            next = Some("svm recover".into());
        }
        let used = only.map_or_else(|| deploy::used_agents(s, &p.id), |a| Ok(vec![a]))?;
        if used.is_empty() {
            lines.push((true, "project: nothing applied for any agent".into()));
        }
        for a in used {
            let k = a.key();
            match deploy::plan(s, p, &PlanOpts { agent: a, ..Default::default() }) {
                Ok(pl) => {
                    let n = pl.changes().count();
                    lines.push((pl.blocked.is_empty() && n == 0, format!("{k}: {n} pending change(s), {} blocked", pl.blocked.len())));
                    lines.extend(pl.blocked.iter().chain(&pl.warnings).map(|b| (false, format!("{k}: {b}"))));
                    if next.is_none() && n + pl.blocked.len() > 0 {
                        next = Some(format!("svm plan --agent {k}"));
                    }
                }
                Err(e) => {
                    lines.push((false, format!("{k}: {}", e.msg)));
                    next = next.or(e.hint);
                }
            }
        }
    } else {
        lines.push((true, "project: none here".into()));
    }
    let text = lines.iter().map(|(ok, l)| format!("{} {l}\n", if *ok { "ok   " } else { "check" })).collect::<String>();
    Ok(Out {
        text,
        data: json!({"checks": lines.iter().map(|(ok, l)| json!({"ok": ok, "detail": l})).collect::<Vec<_>>()}),
        next,
        project: p.as_ref().map(Project::summary),
        ..Default::default()
    })
}

fn observe(s: &Store, p: Project, a: Agent) -> Res<Out> {
    let bin = observe::binary(a, &s.config()?)?;
    let scratch = s.home.join("work").join(new_id("observe"));
    fs::create_dir_all(&scratch)?;
    let r = observe::observe(a, &bin, &p.root, &scratch);
    let _ = fs::remove_dir_all(&scratch);
    let seen = r?;
    p.register(s)?;
    let (mut t, mut d) = (format!("{}\n", clean(&seen.client)), vec![]);
    let owned = deploy::deployments(s, &p.id, a)?;
    if owned.is_empty() {
        return Err(fail(Code::Unresolved, format!("nothing is applied for {} here", a.title())).hint(format!("svm plan --agent {}", a.key())));
    }
    for dep in owned.into_values() {
        let path = p.root.join(a.skills()).join(&dep.name).join("SKILL.md");
        // Claude Code reports names without paths, so its other copies come from the known folders instead.
        let ours = seen.skills.iter().any(|(n, f)| *n == dep.name && f.as_ref().is_none_or(|f| *f == path));
        let same = match a {
            Agent::Codex => seen.skills.iter().filter(|x| x.0 == dep.name).count(),
            Agent::Claude => 1 + a.duplicates(&p.root, &dep.name).len(),
        } as i64;
        let copies = if ours { same.max(1) } else { 0 };
        if let Some(disk) = deploy::on_disk(&p.root, a, &dep.name)? {
            s.db.execute(
                "INSERT OR REPLACE INTO observations VALUES(?1,?2,?3,?4,?5,?6,?7)",
                rusqlite::params![p.id, a.adapter(), dep.name, digest(&disk), seen.client, copies, s.now()?],
            )?;
        }
        let state = match copies {
            0 => "not listed".into(),
            1 => "listed".into(),
            n => format!("listed, and {} other skill(s) share this name", n - 1),
        };
        t.push_str(&format!("{:<28} {state}\n", dep.name));
        if let Some(o) = a.overridden_by(&p.root, &dep.name) {
            t.push_str(&format!("{:<28} but the skill {} is used instead\n", "", o.display()));
        }
        s.record(&Event {
            id: new_id("ev"),
            op: "observe",
            skill: &dep.alias,
            version: &dep.version,
            project_id: &p.id,
            project: &p.alias,
            agent: Some(a),
            evidence: "client skill list",
        })?;
        d.push(json!({"name": dep.name, "listed": ours, "copies": copies, "overridden_by": a.overridden_by(&p.root, &dep.name)}));
    }
    t.push_str(&format!(
        "This shows what a new {} process lists. It does not show that a task used the skill.\nYour own settings were not loaded, so a skill disabled there still appears.",
        a.title()
    ));
    Ok(Out { text: t, data: json!({"agent": a, "client": seen.client, "skills": d}), project: Some(p.summary()), ..Default::default() })
}

/// Project ID for an ID, a folder, or a folder name that only one registered project has.
fn registered(s: &Store, key: &str) -> Res<String> {
    let mut q = s.db.prepare("SELECT id,root,alias FROM projects ORDER BY root")?;
    let all: Vec<(String, String, String)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let path = std::path::absolute(key).map(|p| p.canonicalize().unwrap_or(p).to_string_lossy().into_owned()).ok();
    if let Some(p) = all.iter().find(|p| p.0 == key).or_else(|| all.iter().find(|p| key.contains('/') && Some(&p.1) == path.as_ref())) {
        return Ok(p.0.clone());
    }
    let m: Vec<_> = all.iter().filter(|p| p.2 == key).collect();
    match m.as_slice() {
        [one] => Ok(one.0.clone()),
        [] => Err(fail(Code::Unresolved, format!("no registered project named \"{}\"", clean(key))).hint("svm projects")),
        many => {
            let l: Vec<_> = many.iter().map(|p| format!("  {}  {}", p.0, clean(&p.1))).collect();
            Err(fail(Code::Unresolved, format!("\"{}\" names several projects:\n{}", clean(key), l.join("\n")))
                .data(json!({"candidates": many.iter().map(|p| json!({"id": p.0, "root": p.1})).collect::<Vec<_>>()}))
                .hint("svm activity show --project <the ID in the first column>"))
        }
    }
}

fn activity(s: &Store, c: ActivityCmd) -> Res<Out> {
    Ok(match c {
        ActivityCmd::Enable => {
            s.set_config("activity", true.into())?;
            ok(
                "Recording selections, applies, rollbacks and observations on this machine. Prompts and file contents are never recorded.",
                json!({"recording": true}),
            )
        }
        ActivityCmd::Disable => {
            s.set_config("activity", false.into())?;
            ok("Recording is off. Existing events are kept until you clear them.", json!({"recording": false}))
        }
        ActivityCmd::Show { project, skill, since } => {
            if since.as_ref().is_some_and(|x| x.len() < 10 || !x.bytes().all(|b| b.is_ascii_digit() || b"-:TZ".contains(&b))) {
                return Err(fail(Code::Invalid, "--since needs a date such as 2026-12-01"));
            }
            let project = project.map(|p| registered(s, &p)).transpose()?;
            let v = status::activity(s, project.as_deref(), skill.as_deref(), since.as_deref())?;
            let mut t = String::new();
            for e in v["events"].as_array().unwrap() {
                let f = |k: &str| clean(e[k].as_str().unwrap_or("-"));
                t.push_str(&format!(
                    "{}  {:<10} {}@{}  {}  {}  {}  ({})\n",
                    f("at"),
                    f("operation"),
                    f("skill"),
                    f("version"),
                    f("agent"),
                    f("project"),
                    if e["project_id"].is_null() { "(project unknown)".into() } else { f("project_id") },
                    f("evidence")
                ));
            }
            for (k, n) in v["counts"].as_object().unwrap() {
                t.push_str(&format!("{k}: {n}\n"));
            }
            t.push_str(&format!("invocations: unknown\nrecording: {}\n", if v["recording"] == true { "on" } else { "off" }));
            ok(t, v)
        }
        ActivityCmd::Export { file } => {
            let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&file)?;
            let v = status::activity(s, None, None, None)?;
            f.write_all(&serde_json::to_vec_pretty(&v)?)?;
            ok(format!("Wrote {}.", file.display()), json!({"file": file}))
        }
        ActivityCmd::Clear => {
            let n = s.db.execute("DELETE FROM events", [])?;
            ok(format!("Deleted {n} event(s). Selections, locks and rollback history are unchanged."), json!({"deleted": n}))
        }
    })
}

fn backup(s: &Store, dir: &Path) -> Res<Out> {
    if fs::symlink_metadata(dir).is_ok() {
        return Err(fail(Code::Conflict, format!("{} already exists", dir.display())));
    }
    if deploy::any_pending(s)? {
        return Err(fail(Code::RecoveryRequired, "an interrupted change must be settled first").hint("svm recover"));
    }
    // Built under another name, so a folder with the requested name is always complete.
    let mut tmp = dir.as_os_str().to_owned();
    tmp.push(format!(".partial-{}", new_id("bk")));
    let tmp = Path::new(&tmp);
    let r = (|| {
        fs::create_dir_all(tmp)?;
        // Catalog first: objects are immutable, so everything it refers to is already on disk.
        copy_db(&s.db, &tmp.join("catalog.sqlite"))?;
        copy(&s.home.join("objects"), &tmp.join("objects"))?;
        copy(&s.home.join("work"), &tmp.join("work"))?;
        if s.home.join("config.toml").exists() {
            fs::copy(s.home.join("config.toml"), tmp.join("config.toml"))?;
        }
        Ok(fs::rename(tmp, dir)?)
    })();
    if let Err(e) = r {
        let _ = fs::remove_dir_all(tmp);
        return Err(e);
    }
    Ok(ok(format!("Backed up the catalog to {0}.\nTo check it: SVM_HOME=\"{0}\" svm doctor", dir.canonicalize()?.display()), json!({"path": dir})))
}

fn copy(from: &Path, to: &Path) -> Res<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let t = e.file_type()?;
        if t.is_dir() {
            copy(&e.path(), &to.join(e.file_name()))?;
        } else if t.is_file() {
            crate::fault::space()?;
            fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}
