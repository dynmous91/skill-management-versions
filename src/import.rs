//! Reads a source into memory, shows what it contains and saves it only after review.
use crate::error::*;
use crate::store::*;
use crate::tree::{self, clean, digest, Tree};
use crate::{remote, skill, Ctx, ImportArgs, Out};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

pub struct Source {
    pub tree: Tree,
    pub executable: Vec<String>,
    pub skipped: Vec<String>,
    pub kind: &'static str,
    pub locator: String,
    pub subpath: String,
    pub commit: Option<String>,
    pub rref: Option<String>,
    /// Name and description given for a plain note, kept so an update can be normalized the same way.
    pub note: Option<(String, String)>,
    pub final_url: Option<String>,
}

fn ask(ctx: &Ctx, what: &str, default: Option<&str>) -> Res<String> {
    if !ctx.interactive {
        return Err(fail(Code::ReviewRequired, format!("a {what} is needed")).hint(format!("add --{what} <text>")));
    }
    use std::io::Write;
    print!("{what}{}: ", default.map_or(String::new(), |d| format!(" [{d}]")));
    std::io::stdout().flush()?;
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    let s = s.trim();
    Ok(if s.is_empty() { default.unwrap_or("").to_owned() } else { s.to_owned() })
}

type Note = Option<(String, String)>;

/// Text that already is a skill is kept as it is; anything else needs a name and description.
fn normalize(ctx: &Ctx, text: String, stem: Option<&str>, a: &ImportArgs) -> Res<(Tree, Note)> {
    if skill::has_frontmatter(&text) {
        skill::parse(&text)?;
        if a.name.is_some() || a.description.is_some() {
            return Err(fail(Code::Invalid, "this text already declares its name and description").hint("use --alias to choose a local name"));
        }
        return Ok((Tree::from([("SKILL.md".into(), text.into_bytes())]), None));
    }
    let proposed = stem.map(skill::name_from_file).filter(|n| skill::valid_name(n));
    let name = match &a.name {
        Some(n) => n.clone(),
        None if ctx.interactive => ask(ctx, "name", proposed.as_deref())?,
        None => proposed.ok_or_else(|| fail(Code::ReviewRequired, "a name is needed").hint("add --name <name>"))?,
    };
    skill::check_name(&name)?;
    let d = match &a.description {
        Some(d) => d.clone(),
        None => ask(ctx, "description", None)?,
    };
    Ok((skill::from_note(&name, &d, &text)?, Some((name, d))))
}

fn utf8(b: Vec<u8>) -> Res<String> {
    String::from_utf8(b).map_err(|_| fail(Code::Invalid, "the input is not UTF-8 text"))
}

pub fn read(ctx: &Ctx, a: &ImportArgs) -> Res<Source> {
    let mut s = Source {
        tree: Tree::new(),
        executable: vec![],
        skipped: vec![],
        kind: "local",
        locator: String::new(),
        subpath: String::new(),
        commit: None,
        rref: None,
        note: None,
        final_url: None,
    };
    if a.stdin {
        if a.source.is_some() {
            return Err(fail(Code::Invalid, "give either a source or --stdin"));
        }
        let mut b = vec![];
        std::io::stdin().take(tree::MAX_FILE + 1).read_to_end(&mut b)?;
        if b.len() as u64 > tree::MAX_FILE {
            return Err(fail(Code::Invalid, "the input is too large"));
        }
        (s.tree, s.note) = normalize(ctx, utf8(b)?, None, a)?;
        s.kind = "text";
        s.locator = format!("text:{}", uuid::Uuid::new_v4().simple());
        return Ok(s);
    }
    let src = a
        .source
        .as_deref()
        .ok_or_else(|| fail(Code::Invalid, "nothing to import").hint("give a file, folder, github:<owner>/<repo>, https:// address, or --stdin"))?;
    if let Some(repo) = src.strip_prefix("github:") {
        let rref = a.rref.clone().unwrap_or_else(|| "HEAD".into());
        let (f, path) = remote::github(repo, a.path.as_deref(), &rref)?;
        (s.tree, s.executable, s.commit) = (f.tree, f.executable, f.commit);
        s.kind = "github";
        s.locator = repo.to_lowercase();
        s.subpath = path;
        s.rref = Some(rref);
        return Ok(s);
    }
    if a.path.is_some() || a.rref.is_some() {
        return Err(fail(Code::Invalid, "--path and --ref only apply to github: sources"));
    }
    if src.contains("://") {
        let mut u = url::Url::parse(src).map_err(|_| fail(Code::Invalid, "not a valid address"))?;
        u.set_fragment(None);
        remote::check_url(&u)?;
        let (text, final_url) = remote::text(u.as_str())?;
        let stem = u.path_segments().and_then(|mut p| p.next_back()).map(|f| f.rsplit_once('.').map_or(f, |x| x.0).to_owned());
        (s.tree, s.note) = normalize(ctx, text, stem.as_deref(), a)?;
        s.kind = "https";
        s.locator = u.to_string();
        s.final_url = Some(final_url);
        return Ok(s);
    }
    let p = Path::new(src);
    let meta = std::fs::symlink_metadata(p).map_err(|e| fail(Code::Invalid, format!("{}: {e}", clean(src))))?;
    if meta.is_symlink() {
        return Err(fail(Code::Invalid, format!("{} is a symbolic link", clean(src))).hint("give the real path"));
    }
    s.locator = p.canonicalize()?.to_string_lossy().into_owned();
    if meta.is_dir() {
        if a.name.is_some() || a.description.is_some() {
            return Err(fail(Code::Invalid, "--name and --description only apply to plain notes").hint("use --alias to choose a local name"));
        }
        let r = tree::read_dir(p)?;
        (s.tree, s.executable, s.skipped) = (r.tree, r.executable, r.skipped);
    } else {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if !["md", "markdown", "txt", ""].contains(&ext.as_str()) {
            return Err(
                fail(Code::Unsupported, format!("unsupported file type .{}", clean(&ext))).hint("import UTF-8 text, Markdown, or a folder containing SKILL.md")
            );
        }
        let text = utf8(tree::read_bounded(p)?)?;
        (s.tree, s.note) = normalize(ctx, text, p.file_stem().and_then(|f| f.to_str()), a)?;
    }
    Ok(s)
}

/// Checked and ready for review.
pub struct Candidate {
    pub src: Source,
    pub omitted: Vec<String>,
    pub meta: skill::Meta,
    pub warnings: Vec<String>,
}

pub fn prepare(mut src: Source, instructions_only: bool) -> Res<Candidate> {
    let mut omitted = vec![];
    if instructions_only {
        (src.tree, omitted) = skill::instructions_only(&src.tree, &src.executable);
        src.executable.clear();
    }
    let r = skill::validate(&src.tree, &src.executable)?;
    if !r.unsupported.is_empty() {
        let l: Vec<_> = r.unsupported.iter().map(|u| format!("  {}", clean(u))).collect();
        return Err(fail(Code::Unsupported, format!("this package cannot be activated intact:\n{}", l.join("\n")))
            .preview(inventory_text(&src.tree))
            .data(json!({"unsupported": r.unsupported, "inventory": tree::inventory(&src.tree)}))
            .hint("nothing was saved or run; --instructions-only reviews a derivative without these parts"));
    }
    Ok(Candidate { src, omitted, meta: r.meta, warnings: r.warnings })
}

fn inventory_text(t: &Tree) -> String {
    let mut s = String::from("Files\n");
    for (p, b) in t {
        s.push_str(&format!("  {:>8} bytes  {}  {}\n", b.len(), tree::short(&tree::sha(b)), clean(p)));
    }
    s
}

impl Candidate {
    pub fn origin(&self) -> Value {
        json!({"kind": self.src.kind, "locator": self.src.locator, "path": self.src.subpath, "final_url": self.src.final_url,
            "note": self.src.note, "derivative": !self.omitted.is_empty(), "omitted": self.omitted,
            "author": self.meta.author(), "license": self.meta.license})
    }

    pub fn text(&self, against: Option<&Tree>) -> String {
        let s = &self.src;
        let mut o =
            format!("Name          {}\nDescription   {}\nSource        {} {}\n", self.meta.name, clean(&self.meta.description), s.kind, clean(&s.locator));
        if s.kind == "github" {
            o.push_str(&format!(
                "Folder        {}\nCommit        {} (from {})\n",
                if s.subpath.is_empty() { "." } else { &s.subpath },
                s.commit.as_deref().unwrap_or(""),
                s.rref.as_deref().unwrap_or("")
            ));
        }
        for (k, v) in [("Author", self.meta.author()), ("License", self.meta.license.clone()), ("Declared", self.meta.version())] {
            if let Some(v) = v {
                o.push_str(&format!("{k:<13} {} (as supplied)\n", clean(&v)));
            }
        }
        o.push_str(&inventory_text(&s.tree));
        for (what, l) in [("Omitted", &self.omitted), ("Skipped", &s.skipped), ("Warning", &self.warnings)] {
            for x in l {
                o.push_str(&format!("{what}: {}\n", clean(x)));
            }
        }
        o.push_str(&tree::diff(against.unwrap_or(&Tree::new()), &s.tree));
        o
    }
}

pub fn run(ctx: &Ctx, a: &ImportArgs, src: Source) -> Res<Out> {
    let c = prepare(src, a.instructions_only)?;
    if let Some(l) = &a.label {
        let local = l.strip_prefix('r').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if !skill::valid_label(l) || local {
            return Err(fail(Code::Invalid, "invalid label").hint("use letters, digits, dots, dashes and underscores; r1, r2 and so on are reserved"));
        }
    }
    let known = ctx.store.skills()?;
    let same = known.iter().find(|k| k.source_kind == c.src.kind && k.locator == c.src.locator && k.subpath == c.src.subpath);
    let existing = match &a.into {
        Some(k) => Some(ctx.store.skill(k)?),
        None => same.cloned(),
    };
    let alias = a.alias.clone().unwrap_or_else(|| c.meta.name.clone());
    skill::check_name(&alias)?;
    if let Some(e) = &existing {
        if a.alias.as_ref().is_some_and(|x| *x != e.alias) {
            return Err(fail(Code::Conflict, format!("this source is already cataloged as {}", e.alias)));
        }
    } else if let Some(k) = known.iter().find(|k| k.alias == alias) {
        return Err(fail(Code::Conflict, format!("another source already uses the alias {alias} ({})", clean(&k.portable_source())))
            .hint(format!("--alias <name> keeps both, or --into {alias} adds this as a version of it")));
    }
    let declared = c.meta.version().filter(|v| skill::valid_label(v));
    let label = a.label.as_deref().map(|l| (l, "user")).or(declared.as_deref().map(|l| (l, "publisher")));
    // Report a label collision before asking anyone to review the content.
    if let (Some(e), Some((l, _))) = (&existing, label) {
        if let Some(r) = ctx.store.revisions(&e.id)?.iter().find(|r| r.label.as_deref() == Some(l)) {
            if r.digest != digest(&c.src.tree) {
                return Err(fail(Code::Conflict, format!("{}@{l} already exists with different content", e.alias))
                    .hint("history was not changed; import with --label <another-label>"));
            }
        }
    }
    let previous = match &existing {
        Some(e) => ctx.store.revisions(&e.id)?.last().map(|r| ctx.store.get(&r.digest)).transpose()?,
        None => None,
    };
    let d = digest(&c.src.tree);
    let already = match &existing {
        Some(e) => ctx.store.revisions(&e.id)?.iter().any(|r| r.digest == d),
        None => false,
    };
    if !already {
        ctx.approve(&c.text(previous.as_ref()), &d, &a.ok.approve, "save this skill")?;
    }
    let sk = match existing {
        Some(e) => e,
        None => {
            let s = Skill {
                id: new_id("sk"),
                alias,
                upstream_name: c.meta.name.clone(),
                title: c.meta.name.clone(),
                category: String::new(),
                tags: vec![],
                source_kind: c.src.kind.into(),
                locator: c.src.locator.clone(),
                subpath: c.src.subpath.clone(),
            };
            ctx.store.put(&c.src.tree)?;
            ctx.store.add_skill(&s)?;
            s
        }
    };
    let (rev, new) = ctx.store.add_revision(&sk, &c.src.tree, label, c.src.commit.as_deref(), c.src.rref.as_deref(), &c.origin())?;
    let v = rev.version();
    Ok(Out {
        text: if new {
            format!("Saved {}@{v}. It is not selected in any project yet.", sk.alias)
        } else {
            format!("{}@{v} is already saved with identical content.", sk.alias)
        },
        data: json!({"skill": sk.alias, "id": sk.id, "new": new, "revision": crate::rev_json(&rev), "omitted": c.omitted}),
        warnings: c.warnings,
        next: Some(format!("svm use {}@{v} --project", sk.alias)),
        project: None,
    })
}

/// Read a skill's source again, the same way it was first imported.
pub fn refetch(ctx: &Ctx, sk: &Skill, from: &Revision) -> Res<Candidate> {
    let note: Note = serde_json::from_value(from.origin["note"].clone()).unwrap_or(None);
    let source = match sk.source_kind.as_str() {
        "github" => format!("github:{}", sk.locator),
        "https" | "local" => sk.locator.clone(),
        _ => {
            return Err(fail(Code::Unsupported, format!("{} has no upstream source to check", sk.alias)).hint(format!("svm import <file> --into {}", sk.alias)))
        }
    };
    let github = sk.source_kind == "github";
    if sk.source_kind == "local" && !PathBuf::from(&source).exists() {
        return Err(fail(Code::Unresolved, "the original file no longer exists; saved versions are unaffected"));
    }
    let a = ImportArgs {
        source: Some(source),
        path: github.then(|| if sk.subpath.is_empty() { ".".into() } else { sk.subpath.clone() }),
        rref: if github { from.requested_ref.clone() } else { None },
        name: note.as_ref().map(|n| n.0.clone()),
        description: note.map(|n| n.1),
        ..Default::default()
    };
    let s = read(ctx, &a).map_err(|mut e| {
        e.msg = format!("could not read the source: {}; saved versions are unaffected", e.msg);
        e
    })?;
    prepare(s, from.origin["derivative"] == true)
}

pub fn scan(from: &str, cwd: &Path) -> Res<Out> {
    let dirs = if let Ok(a) = crate::agent::Agent::parse(from) {
        let mut d = vec![cwd.join(a.skills())];
        d.extend(a.search_dirs(cwd));
        d
    } else {
        let p = PathBuf::from(from);
        if !p.is_dir() {
            return Err(fail(Code::Invalid, format!("{} is not a folder", clean(from))));
        }
        vec![p]
    };
    let mut found = vec![];
    for d in &dirs {
        find(d, 0, &mut found);
    }
    let mut text = String::new();
    let data: Vec<Value> = found
        .iter()
        .map(|p| {
            let r = tree::read_dir(p).and_then(|r| skill::validate(&r.tree, &r.executable));
            let (name, state) = match &r {
                Ok(v) if v.unsupported.is_empty() => (v.meta.name.clone(), "ready to review".to_owned()),
                Ok(v) => (v.meta.name.clone(), format!("unsupported parts: {}", v.unsupported.len())),
                Err(e) => ("?".into(), format!("invalid: {}", clean(&e.msg))),
            };
            text.push_str(&format!("{name:<32} {state:<24} {}\n", clean(&p.to_string_lossy())));
            json!({"name": name, "path": p, "state": state})
        })
        .collect();
    if data.is_empty() {
        text = "No skills found.".into();
    }
    Ok(Out { text, data: json!({"candidates": data}), next: Some("svm import <path>".into()), ..Default::default() })
}

fn find(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if d.join("SKILL.md").is_file() {
        out.push(d.to_owned());
        return;
    }
    if depth >= 4 || out.len() >= 1000 {
        return;
    }
    let mut v: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().collect();
    v.sort_by_key(|e| e.file_name());
    for e in v {
        // file_type does not follow links, so a scan stays inside the chosen folder
        if e.file_type().is_ok_and(|t| t.is_dir()) && !["node_modules", ".git", "target"].iter().any(|n| e.file_name() == *n) {
            find(&e.path(), depth + 1, out);
        }
    }
}
