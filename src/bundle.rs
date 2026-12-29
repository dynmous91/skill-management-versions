//! A portable file holding every input a lock needs, for a teammate or a clean machine.
use crate::error::*;
use crate::project::*;
use crate::skill;
use crate::store::*;
use crate::tree::{self, short, Tree};
use crate::Ctx;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema: u32,
    skills: Vec<Skill>,
    revisions: Vec<Revision>,
    edits: Vec<Edit>,
    objects: BTreeMap<String, BTreeMap<String, String>>,
}

fn text(t: &Tree) -> Res<BTreeMap<String, String>> {
    t.iter().map(|(p, b)| Ok((p.clone(), String::from_utf8(b.clone()).map_err(|_| fail(Code::Invalid, format!("{p} is not UTF-8")))?))).collect()
}

pub fn export(ctx: &Ctx, p: &Project, out: &Path, personal: bool) -> Res<String> {
    p.require_fresh()?;
    let s = &ctx.store;
    let mut b = Bundle { schema: 1, skills: vec![], revisions: vec![], edits: vec![], objects: BTreeMap::new() };
    for (alias, l) in &p.lock.skills {
        let sk = s.skill(alias)?;
        let mut rev = s
            .revisions(&sk.id)?
            .into_iter()
            .find(|r| r.digest == l.base_digest && r.version() == l.version)
            .ok_or_else(|| fail(Code::Unresolved, format!("{alias}@{} is not in the catalog", l.version)))?;
        for d in &l.edits {
            let e = s.edit(d)?.ok_or_else(|| fail(Code::Unresolved, format!("missing edit {}", short(d))))?;
            if e.scope == "user" && !personal {
                return Err(fail(Code::ReviewRequired, format!("{alias} includes your personal edit, which is private by default"))
                    .hint("add --include-personal to share it, or reselect with svm use <skill>@<version> --no-user-edits"));
            }
            for o in [&e.digest, &e.base, &e.result] {
                b.objects.insert(o.clone(), text(&s.get(o)?)?);
            }
            // Edit chains and project identity stay local.
            b.edits.push(Edit { parent: None, project_id: None, ..e });
        }
        b.objects.insert(rev.digest.clone(), text(&s.get(&rev.digest)?)?);
        rev.origin = json!({"kind": sk.source_kind, "author": rev.origin["author"], "license": rev.origin["license"],
            "derivative": rev.origin["derivative"], "omitted": rev.origin["omitted"], "via": "bundle"});
        let private = !["github", "https"].contains(&sk.source_kind.as_str());
        b.skills.push(Skill {
            locator: if private { format!("bundle:{}", sk.id) } else { sk.locator.clone() },
            subpath: if private { String::new() } else { sk.subpath.clone() },
            source_kind: if private { "bundle".into() } else { sk.source_kind.clone() },
            ..sk
        });
        b.revisions.push(rev);
    }
    if out.exists() {
        return Err(fail(Code::Conflict, format!("{} already exists", out.display())));
    }
    std::fs::write(out, serde_json::to_vec_pretty(&b)?)?;
    Ok(format!("Wrote {} with {} skill(s) and {} edit(s). It contains their full text.\n", out.display(), b.skills.len(), b.edits.len()))
}

pub fn import(ctx: &Ctx, file: &Path, approve: &Option<String>) -> Res<String> {
    let meta = std::fs::metadata(file)?;
    if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
        return Err(fail(Code::Invalid, "bundle is not a regular file or is too large"));
    }
    let raw = std::fs::read(file)?;
    let b: Bundle = serde_json::from_slice(&raw)?;
    if b.schema != 1 {
        return Err(fail(Code::Unsupported, "unsupported bundle schema"));
    }
    let mut objects = BTreeMap::new();
    for (d, files) in &b.objects {
        let t: Tree = files.iter().map(|(p, s)| (p.clone(), s.clone().into_bytes())).collect();
        tree::check_tree(&t)?;
        if tree::digest(&t) != *d {
            return Err(fail(Code::Invalid, format!("bundle content does not match its digest {}", short(d))));
        }
        objects.insert(d.clone(), t);
    }
    let obj = |d: &str| objects.get(d).ok_or_else(|| fail(Code::Invalid, format!("bundle is missing {}", short(d))));
    let mut text = String::new();
    let known = ctx.store.skills()?;
    let mut ids = BTreeMap::new(); // bundle skill id -> local skill
    for sk in &b.skills {
        skill::check_name(&sk.alias)?;
        let origin_ok = match sk.source_kind.as_str() {
            "github" => crate::remote::parse_repo(&sk.locator).is_ok(),
            "https" => url::Url::parse(&sk.locator).is_ok_and(|u| crate::remote::check_url(&u).is_ok()),
            "bundle" => true,
            _ => false,
        };
        if !origin_ok || !sk.id.starts_with("sk_") || !(sk.subpath.is_empty() || tree::check_path(&sk.subpath).is_ok()) {
            return Err(fail(Code::Invalid, format!("invalid origin for {}", sk.alias)));
        }
        let same = known.iter().find(|k| k.id == sk.id || (k.source_kind == sk.source_kind && k.locator == sk.locator && k.subpath == sk.subpath));
        if same.is_none() && known.iter().any(|k| k.alias == sk.alias) {
            return Err(fail(Code::Conflict, format!("a different skill already uses the alias {}", sk.alias)));
        }
        if same.is_some_and(|k| k.alias != sk.alias) {
            return Err(fail(Code::Conflict, format!("{} is already cataloged here as {}", sk.alias, same.unwrap().alias)));
        }
        ids.insert(sk.id.clone(), same.cloned().unwrap_or_else(|| sk.clone()));
        text.push_str(&format!("Skill {}   source {} (as supplied)\n", sk.alias, tree::clean(&sk.portable_source())));
    }
    for r in &b.revisions {
        let v = skill::validate(obj(&r.digest)?, &[])?;
        if !v.unsupported.is_empty() {
            return Err(fail(Code::Unsupported, v.unsupported.join("; ")));
        }
        if !ids.contains_key(&r.skill_id) || r.label.as_ref().is_some_and(|l| !skill::valid_label(l)) {
            return Err(fail(Code::Invalid, "bundle revision is malformed"));
        }
        text.push_str(&tree::diff(&Tree::new(), obj(&r.digest)?));
        for w in v.warnings {
            text.push_str(&format!("Warning: {w}\n"));
        }
    }
    for e in &b.edits {
        let (base, result) = (obj(&e.base)?, obj(&e.result)?);
        if !ids.contains_key(&e.skill_id)
            || !["user", "project"].contains(&e.scope.as_str())
            || crate::resolve::apply_edit(obj(&e.digest)?, e, base)? != *result
        {
            return Err(fail(Code::Invalid, "bundle edit is malformed"));
        }
        text.push_str(&format!("{} edit {}\n{}", e.scope, short(&e.digest), tree::diff(base, result)));
    }
    ctx.approve(&text, &tree::sha(&raw), approve, "import this bundle")?;
    for t in objects.values() {
        ctx.store.put(t)?;
    }
    for sk in ids.values() {
        if !known.iter().any(|k| k.id == sk.id) {
            ctx.store.add_skill(sk)?;
        }
    }
    for r in &b.revisions {
        let kind = r.label_kind.as_deref().unwrap_or("user");
        // Version names must match the lock, so an unlabeled "r3" is kept as a supplied label.
        let v = r.version();
        let label = (v.as_str(), if r.label.is_some() { kind } else { "user" });
        ctx.store.add_revision(&ids[&r.skill_id], obj(&r.digest)?, Some(label), r.commit.as_deref(), r.requested_ref.as_deref(), &r.origin)?;
    }
    for e in &b.edits {
        ctx.store.add_edit(&Edit { skill_id: ids[&e.skill_id].id.clone(), ..e.clone() })?;
    }
    Ok(format!("Imported {} skill(s). Nothing was selected or applied.\n", b.skills.len()))
}
