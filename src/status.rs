//! One read-only description of a project, shared by the CLI and the agent plugin.
use crate::agent::Agent;
use crate::deploy;
use crate::error::*;
use crate::project::*;
use crate::store::*;
use crate::tree::{clean, digest, short};
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn edit_info(s: &Store, d: &str) -> Res<Value> {
    let Some(e) = s.edit(d)? else { return Ok(json!({"scope": "unknown", "digest": d, "available": false})) };
    let n: i64 = s.db.query_row(
        "SELECT COUNT(*) FROM edits WHERE skill_id=?1 AND scope=?2 AND project_id IS ?3 AND rowid <= (SELECT rowid FROM edits WHERE digest=?4)",
        rusqlite::params![e.skill_id, e.scope, e.project_id, d],
        |r| r.get(0),
    )?;
    Ok(json!({"scope": e.scope, "digest": d, "revision": n, "available": true}))
}

fn seen(s: &Store, p: &Project, a: Agent, name: &str, on_disk: Option<&str>) -> Res<Value> {
    let row: Option<(String, String, i64, String)> = s
        .db
        .query_row("SELECT digest,client,copies,at FROM observations WHERE project_id=?1 AND adapter=?2 AND name=?3", [p.id.as_str(), a.adapter(), name], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
    let mut v = match row {
        Some((d, client, copies, at)) if Some(d.as_str()) == on_disk => {
            json!({"discovery": if copies > 0 { "observed" } else { "not_found" }, "client": client, "copies": copies, "at": at,
                   "source": "the client's own skill list, fresh process, empty profile"})
        }
        Some((_, _, _, at)) => json!({"discovery": "unverified", "stale_observation_at": at}),
        None => json!({"discovery": "unverified"}),
    };
    v["overridden_by"] = json!(a.overridden_by(&p.root, name).filter(|_| on_disk.is_some()));
    v["invocation"] = "unknown".into(); // SVM captures no invocation signal from any client
    Ok(v)
}

/// What one agent has on disk for a skill, and what the next apply would do.
fn agent_status(s: &Store, p: &Project, a: Agent, alias: &str, version: Option<&str>) -> Res<Value> {
    let lock = p.lock.skills.get(alias);
    let owned = deploy::deployments(s, &p.id, a)?.into_values().find(|d| d.alias == alias);
    let name = lock.map(|l| l.export_name.clone()).or_else(|| owned.as_ref().map(|d| d.name.clone())).unwrap_or_else(|| alias.into());
    let (disk, unreadable) = match deploy::on_disk(&p.root, a, &name) {
        Ok(t) => (t.map(|t| digest(&t)), false),
        Err(_) => (None, true),
    };
    let state = match (&owned, &disk) {
        _ if unreadable => "unreadable",
        (None, None) => "none",
        (None, Some(_)) => "unmanaged",
        (Some(_), None) => "missing",
        (Some(o), Some(d)) if o.digest == *d => "clean",
        _ => "changed by hand",
    };
    let desired = lock.filter(|l| l.enabled).map(|l| l.output_digest.clone());
    let pending = if state == "changed by hand" {
        "files on disk differ from the last apply".into()
    } else if desired.is_some() && state == "unmanaged" {
        "an unmanaged folder occupies the target path".into()
    } else if desired != owned.as_ref().map(|d| d.digest.clone()) || (state == "missing" && desired.is_some()) {
        match (&desired, &owned) {
            (None, Some(d)) => format!("remove {}", d.version),
            _ => {
                let n = lock.map_or(0, |l| l.edits.len());
                format!("apply {}{}", version.unwrap_or_default(), if n > 0 { format!(" plus {n} edit(s)") } else { String::new() })
            }
        }
    } else {
        "nothing".into()
    };
    // Tells a version that was never applied from one that was rolled back.
    let last: Option<(String, String)> =
        s.db.query_row("SELECT kind,created FROM generations WHERE project_id=?1 AND adapter=?2 ORDER BY n DESC LIMIT 1", [p.id.as_str(), a.adapter()], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    Ok(json!({
        "agent": a,
        "last_change": last.map(|(kind, at)| json!({"kind": kind, "at": at})),
        "applied": {"version": owned.as_ref().map(|d| &d.version), "digest": owned.as_ref().map(|d| &d.digest),
            "path": owned.as_ref().map(|d| format!("{}/{}", a.skills(), d.name)), "state": state},
        "next": if pending == "nothing" { String::new() } else { format!("svm plan --agent {}", a.key()) },
        "pending": pending,
        "observed": seen(s, p, a, &name, disk.as_deref())?,
    }))
}

pub fn skill_status(s: &Store, p: &Project, alias: &str) -> Res<Value> {
    let stale: Vec<_> = p.stale().into_iter().filter(|m| m.split(' ').next() == Some(alias)).collect();
    let sk = s.skills()?.into_iter().find(|k| k.alias == alias);
    let default = match &sk {
        Some(k) => s.default_for(&k.id)?,
        None => None,
    };
    let lock = p.lock.skills.get(alias);
    let intent = p.manifest.skills.get(alias);
    let (version, enabled, rule) = match (intent, lock, &default) {
        (Some(m), _, _) => (Some(m.version.clone()), m.enabled, if m.enabled { "project pin" } else { "project disable" }),
        (None, Some(l), _) => (Some(l.version.clone()), l.enabled, "global default, locked"),
        (None, None, Some(d)) => (Some(d.version()), true, "global default, not locked"),
        _ => (None, false, "not selected"),
    };
    let interrupted = s.home.join("transactions").is_dir() && deploy::pending(s, &p.id)?;
    let (blocked_by, next) = if interrupted {
        (Some("an interrupted change needs recovery".to_owned()), "svm recover".to_owned())
    } else if !stale.is_empty() {
        (Some(stale.join("; ")), "svm lock".into())
    } else if lock.is_none() && default.is_some() {
        (Some("global default is not locked in this project".into()), "svm lock".into())
    } else {
        (None, String::new())
    };
    let mut agents = deploy::used_agents(s, &p.id)?;
    if let Some(d) = deploy::default_agent(s)?.filter(|d| !agents.contains(d)) {
        agents.push(d);
        agents.sort();
    }
    let next = if next.is_empty() && agents.is_empty() && enabled { "svm plan --agent codex, or svm plan --agent claude".into() } else { next };
    let agents = agents.into_iter().map(|a| agent_status(s, p, a, alias, version.as_deref())).collect::<Res<Vec<_>>>()?;
    let desired = lock.filter(|l| l.enabled).map(|l| l.output_digest.clone());
    let edits = lock.map_or(Ok(vec![]), |l| l.edits.iter().map(|d| edit_info(s, d)).collect::<Res<Vec<_>>>())?;
    Ok(json!({
        "skill": alias,
        "title": sk.as_ref().map(|k| k.title.clone()),
        "selected": {"version": version, "enabled": enabled, "rule": rule, "locked": lock.is_some() && stale.is_empty(), "digest": desired},
        "origin": {"source": intent.map(|m| m.source.clone()).or_else(|| lock.map(|l| l.source.clone())).or_else(|| sk.as_ref().map(Skill::portable_source)),
                   "path": lock.map(|l| l.path.clone()), "commit": lock.and_then(|l| l.commit.clone())},
        "edits": edits,
        "attention": blocked_by,
        "agents": agents,
        "next": next,
    }))
}

pub fn project_status(s: &Store, p: &Project, only: Option<&str>) -> Res<Value> {
    let mut names: BTreeSet<String> = p.manifest.skills.keys().chain(p.lock.skills.keys()).cloned().collect();
    for k in s.skills()? {
        if s.default_for(&k.id)?.is_some() {
            names.insert(k.alias);
        }
    }
    for a in crate::agent::ALL {
        names.extend(deploy::deployments(s, &p.id, a)?.into_values().map(|d| d.alias));
    }
    if let Some(o) = only {
        // Accept the same spellings the rest of the CLI accepts.
        let o = if names.contains(o) { o.to_owned() } else { s.skill(o)?.alias };
        names.retain(|n| *n == o);
        names.insert(o);
    }
    let v = names.iter().map(|n| skill_status(s, p, n)).collect::<Res<Vec<_>>>()?;
    Ok(json!({"project": p.summary(), "skills": v}))
}

fn t(v: &Value) -> String {
    v.as_str().map(clean).unwrap_or_else(|| "none".into())
}

fn title(a: &Value) -> &'static str {
    a.as_str().and_then(|a| Agent::parse(a).ok()).map_or("?", Agent::title)
}

pub fn text(v: &Value, explain: bool) -> String {
    let mut out = format!("Project       {}  {}\n", t(&v["project"]["alias"]), t(&v["project"]["root"]));
    let skills = v["skills"].as_array().unwrap();
    if skills.is_empty() {
        out.push_str("No skills are selected here.\n");
    }
    for s in skills {
        let sel = &s["selected"];
        let agents = s["agents"].as_array().unwrap();
        if !explain {
            out.push_str(&format!("{:<28} selected {:<12}", t(&s["skill"]), if sel["enabled"] == true { t(&sel["version"]) } else { "disabled".into() }));
            for a in agents {
                out.push_str(&format!(" {}: {} (pending: {})  ", title(&a["agent"]), t(&a["applied"]["version"]), t(&a["pending"])));
            }
            if agents.is_empty() {
                out.push_str(" not applied");
            }
            if s["attention"].is_string() {
                out.push_str(&format!("  {}", t(&s["attention"])));
            }
            out.push('\n');
            continue;
        }
        let edits: Vec<_> = s["edits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| format!("{} revision {}", if e["scope"] == "user" { "personal".into() } else { t(&e["scope"]) }, e["revision"]))
            .collect();
        let mut origin = t(&s["origin"]["source"]);
        for k in ["path", "commit"] {
            if let Some(x) = s["origin"][k].as_str().filter(|x| !x.is_empty()) {
                origin.push_str(&format!("   {}", if k == "commit" { format!("commit {}", short(x)) } else { clean(x) }));
            }
        }
        out.push_str(&format!(
            "\nSkill         {}\nSelected      {}   {}\nOrigin        {origin}\nEdits         {}\n",
            t(&s["skill"]),
            t(&sel["version"]),
            t(&sel["rule"]),
            if edits.is_empty() { "none".into() } else { edits.join("   ") },
        ));
        for a in agents {
            let (app, o) = (&a["applied"], &a["observed"]);
            let mut disc = match o["discovery"].as_str().unwrap() {
                "observed" => format!("listed by {} at {}", t(&o["client"]), t(&o["at"])),
                "not_found" => format!("not listed by {} at {}", t(&o["client"]), t(&o["at"])),
                _ => "discovery unverified".into(),
            };
            if o["copies"].as_i64() > Some(1) {
                disc.push_str(&format!(" ({} skills share this name)", o["copies"]));
            }
            out.push_str(&format!(
                "{:<13} applied {} ({})   pending: {}\n              {disc}   invocation unknown\n",
                title(&a["agent"]),
                t(&app["version"]),
                t(&app["state"]),
                t(&a["pending"])
            ));
            if a["last_change"]["kind"] == "rollback" && a["pending"] != "nothing" {
                out.push_str(&format!("              rolled back at {}; the selection was kept\n", t(&a["last_change"]["at"])));
            }
            if o["overridden_by"].is_string() {
                out.push_str(&format!("              OVERRIDDEN by the skill {}\n", t(&o["overridden_by"])));
            }
            if a["next"] != "" {
                out.push_str(&format!("              next: {}\n", t(&a["next"])));
            }
        }
        if agents.is_empty() {
            out.push_str("Applied       none\n");
        }
        if s["attention"].is_string() {
            out.push_str(&format!("Attention     {}\n", t(&s["attention"])));
        }
        if s["next"] != "" {
            out.push_str(&format!("Next          {}\n", t(&s["next"])));
        }
    }
    out
}

/// `project` is a project ID. Events without a known owner appear only when no project is asked for.
pub fn activity(s: &Store, project: Option<&str>, skill: Option<&str>, since: Option<&str>) -> Res<Value> {
    let mut q = s.db.prepare(
        "SELECT at,operation,skill,version,project,result,evidence,project_id,agent FROM events
         WHERE (?1 IS NULL OR project_id=?1) AND (?2 IS NULL OR skill=?2) AND (?3 IS NULL OR at>=?3) ORDER BY rowid",
    )?;
    let ev: Vec<Value> = q
        .query_map([project, skill, since], |r| {
            Ok(json!({"at": r.get::<_, String>(0)?, "operation": r.get::<_, String>(1)?, "skill": r.get::<_, Option<String>>(2)?,
                "version": r.get::<_, Option<String>>(3)?, "project": r.get::<_, Option<String>>(4)?, "result": r.get::<_, String>(5)?, "evidence": r.get::<_, String>(6)?,
                "project_id": r.get::<_, Option<String>>(7)?, "agent": r.get::<_, Option<String>>(8)?}))
        })?
        .collect::<Result<_, _>>()?;
    let mut counts = std::collections::BTreeMap::<String, i64>::new();
    for e in &ev {
        *counts.entry(e["operation"].as_str().unwrap().into()).or_default() += 1;
    }
    Ok(json!({"recording": s.recording(), "since": since, "events": ev, "counts": counts, "invocations": "unknown",
        "invocation_note": "SVM captures no invocation signal, so none are counted."}))
}
