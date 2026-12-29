//! Acceptance tests. Every test uses its own catalog, home and projects in a temporary folder.
use crate::{AGENT, BASE};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct T {
    dir: tempfile::TempDir,
}

impl T {
    fn new() -> T {
        let t = T { dir: tempfile::tempdir().unwrap() };
        for d in ["home", "a", "b", "c", "src"] {
            fs::create_dir(t.p(d)).unwrap();
        }
        t
    }
    fn p(&self, s: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(s)
    }
    fn cmd(&self, cwd: &str, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_svm"));
        c.args(args)
            .current_dir(self.p(cwd))
            .env_clear()
            .env("HOME", self.p("home"))
            .env("SVM_HOME", self.p("svm"))
            .env("SVM_AGENT", AGENT)
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null());
        c
    }
    /// Exit code and JSON result.
    fn run(&self, cwd: &str, args: &[&str]) -> (i32, Value) {
        let mut a = args.to_vec();
        a.push("--json");
        out(self.cmd(cwd, &a))
    }
    fn ok(&self, cwd: &str, args: &[&str]) -> Value {
        let (c, v) = self.run(cwd, args);
        assert_eq!(c, 0, "{args:?}: {v:#}");
        v
    }
    fn err(&self, cwd: &str, args: &[&str], code: i32) -> Value {
        let (c, v) = self.run(cwd, args);
        assert_eq!(c, code, "{args:?}: {v:#}");
        v
    }
    /// Run, read the digest from the review, and approve exactly that.
    fn approve(&self, cwd: &str, args: &[&str]) -> Value {
        let v = self.err(cwd, args, 4);
        let id = v["data"]["approve"].as_str().unwrap().to_owned();
        let mut a = args.to_vec();
        a.extend(["--approve", &id]);
        self.ok(cwd, &a)
    }
    fn skill(&self, dir: &str, name: &str, body: &str) -> String {
        let d = self.p("src").join(dir);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("SKILL.md"), format!("---\nname: {name}\ndescription: Demo skill.\n---\n{body}")).unwrap();
        d.to_string_lossy().into_owned()
    }
    /// Catalog "demo" with labels v1 and v2.
    fn two_versions(&self) {
        let d = self.skill("demo", "demo", BODY);
        self.approve("a", &["import", &d, "--label", "v1"]);
        self.skill("demo", "demo", &BODY.replace("line 9", "line nine"));
        self.approve("a", &["import", &d, "--label", "v2"]);
    }
    fn init(&self, ps: &[&str]) {
        for p in ps {
            self.ok(p, &["init"]);
        }
    }
    fn apply(&self, cwd: &str) -> Value {
        let id = self.ok(cwd, &["plan"])["data"]["plan_id"].as_str().unwrap().to_owned();
        self.ok(cwd, &["apply", "--plan", &id])
    }
    fn exported(&self, cwd: &str, name: &str) -> Option<String> {
        fs::read_to_string(self.p(cwd).join(BASE).join("skills").join(name).join("SKILL.md")).ok()
    }
    fn status(&self, cwd: &str, skill: &str) -> Value {
        self.ok(cwd, &["current", skill])["data"]["skills"][0].clone()
    }
    fn draft(&self, cwd: &str, skill: &str, scope: &str, f: impl Fn(String) -> String) {
        let d = self.ok(cwd, &["edit", skill, scope])["data"]["draft"].as_str().unwrap().to_owned();
        let p = Path::new(&d).join("SKILL.md");
        fs::write(&p, f(fs::read_to_string(&p).unwrap())).unwrap();
    }
}

const BODY: &str = "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\nline 7\nline 8\nline 9\n";

fn out(mut c: Command) -> (i32, Value) {
    let o = c.output().unwrap();
    let s = String::from_utf8_lossy(&o.stdout);
    (o.status.code().unwrap_or(-1), serde_json::from_str(&s).unwrap_or_else(|_| Value::String(format!("{s}{}", String::from_utf8_lossy(&o.stderr)))))
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(d: &Path, m: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            if e.file_type().unwrap().is_dir() {
                walk(&e.path(), m)
            } else {
                m.insert(e.path(), fs::read(e.path()).unwrap_or_default());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(root, &mut m);
    m
}

// ---- R01 import

#[test]
fn note_is_reviewed_cancelled_then_saved() {
    let t = T::new();
    let body = "- [ ] tag\r\n- [ ] ship\n";
    let f = t.p("src/Release Checklist.txt");
    fs::write(&f, body).unwrap();
    let f = f.to_str().unwrap();
    t.err("a", &["import", f], 4); // description is missing
    let args = ["import", f, "--description", "Use before a release."];
    t.err("a", &args, 4);
    assert_eq!(t.ok("a", &["list"])["data"]["skills"], serde_json::json!([]));
    t.approve("a", &args);
    let r = t.ok("a", &["render", "release-checklist"]);
    assert!(r["data"]["instructions"].as_str().unwrap().ends_with(body));
    assert_eq!(fs::read_to_string(t.p("src/Release Checklist.txt")).unwrap(), body);
    // Approval is bound to the reviewed bytes.
    fs::write(t.p("src/x.txt"), "one").unwrap();
    let x = t.p("src/x.txt");
    let a = ["import", x.to_str().unwrap(), "--description", "d"];
    let id = t.err("a", &a, 4)["data"]["approve"].as_str().unwrap().to_owned();
    fs::write(&x, "two").unwrap();
    t.err("a", &["import", x.to_str().unwrap(), "--description", "d", "--approve", &id], 5);
}

#[test]
fn stdin_and_create() {
    let t = T::new();
    let mut id = String::new();
    for want in [4, 0] {
        let mut a = vec!["import", "--stdin", "--name", "ai-note", "--description", "Written by an AI.", "--json"];
        if want == 0 {
            a.extend(["--approve", &id]);
        }
        let mut c = t.cmd("a", &a).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(b"Be brief.").unwrap();
        let o = c.wait_with_output().unwrap();
        assert_eq!(o.status.code(), Some(want));
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        id = v["data"]["approve"].as_str().unwrap_or("").to_owned();
    }
    fs::write(t.p("src/b.md"), "Body").unwrap();
    t.approve("a", &["create", "--name", "made", "--description", "d", "--body", t.p("src/b.md").to_str().unwrap()]);
    assert_eq!(t.ok("a", &["list"])["data"]["skills"].as_array().unwrap().len(), 2);
}

#[test]
fn unsafe_packages_are_refused_and_derivative_is_explicit() {
    let t = T::new();
    let d = t.skill("s", "s", "Run it.\n");
    let marker = t.p("ran");
    fs::create_dir(format!("{d}/scripts")).unwrap();
    fs::write(format!("{d}/scripts/go.sh"), format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
    let v = t.err("a", &["import", &d], 7);
    assert!(v["data"]["unsupported"][0].as_str().unwrap().contains("scripts/go.sh"));
    let v = t.approve("a", &["import", &d, "--instructions-only"]);
    assert_eq!(v["data"]["omitted"][0], "scripts/go.sh");
    assert!(!marker.exists());

    let l = t.skill("l", "l", "x");
    std::os::unix::fs::symlink("/etc/passwd", format!("{l}/notes.md")).unwrap();
    t.err("a", &["import", &l], 2);
    let tool = t.p("src/tool.md");
    fs::write(&tool, "---\nname: tool\ndescription: d\nallowed-tools: Bash\n---\n").unwrap();
    t.err("a", &["import", tool.to_str().unwrap()], 7);
    fs::write(&tool, "---\nname: Bad Name\ndescription: d\n---\n").unwrap();
    t.err("a", &["import", tool.to_str().unwrap()], 2);
    fs::write(&tool, vec![0u8; 2 * 1024 * 1024]).unwrap();
    t.err("a", &["import", tool.to_str().unwrap()], 2);
    let big = t.p("src/x.pdf");
    fs::write(&big, "x").unwrap();
    t.err("a", &["import", big.to_str().unwrap()], 7);
}

#[test]
fn scan_changes_nothing() {
    let t = T::new();
    t.skill("one", "one", "x");
    t.skill("deep/two", "two", "x");
    t.skill("bad", "Bad", "x");
    let before = snapshot(&t.p("src"));
    let v = t.ok("a", &["scan", "--from", t.p("src").to_str().unwrap()]);
    assert_eq!(v["data"]["candidates"].as_array().unwrap().len(), 3);
    assert_eq!(snapshot(&t.p("src")), before);
    assert_eq!(t.ok("a", &["list"])["data"]["skills"], serde_json::json!([]));
}

// ---- R02 organize

#[test]
fn labels_do_not_change_content_and_same_names_stay_distinct() {
    let t = T::new();
    let (x, y) = (t.skill("x", "backend", "one"), t.skill("y", "backend", "two"));
    t.approve("a", &["import", &x]);
    t.err("a", &["import", &y], 5);
    t.approve("a", &["import", &y, "--alias", "backend-b"]);
    let before = t.ok("a", &["info", "backend"]);
    t.ok("a", &["label", "backend", "--title", "Backend Review", "--category", "Engineering", "--tags", "api, review"]);
    let after = t.ok("a", &["info", "backend"]);
    assert_eq!(before["data"]["revision"], after["data"]["revision"]);
    assert_eq!(before["data"]["skill"]["id"], after["data"]["skill"]["id"]);
    for f in [["--category", "engineering"], ["--tag", "api"], ["--search", "review"]] {
        let v = t.ok("a", &["list", f[0], f[1]]);
        assert_eq!(v["data"]["skills"].as_array().unwrap().len(), 1, "{f:?}");
    }
    assert!(t.ok("a", &["list", "--tag", "none"])["next"].is_string());
    // Each exports under its own alias, so both can be used together.
    t.init(&["a"]);
    t.ok("a", &["use", "backend", "--project"]);
    t.ok("a", &["use", "backend-b", "--project"]);
    t.err("a", &["use", "backend-b", "--as", "backend"], 5);
    t.apply("a");
    assert!(t.exported("a", "backend").unwrap().ends_with("one"));
    assert!(t.exported("a", "backend-b").unwrap().contains("name: backend-b\n"));
}

// ---- R03 versions

#[test]
fn versions_are_immutable_and_deduplicated() {
    let t = T::new();
    t.two_versions();
    let d = t.skill("demo", "demo", "different");
    t.err("a", &["import", &d, "--label", "v1"], 5);
    t.err("a", &["import", &d, "--label", "r7"], 2);
    t.skill("demo", "demo", BODY);
    let n = fs::read_dir(t.p("svm/objects")).unwrap().count();
    assert_eq!(t.ok("a", &["import", &d])["data"]["new"], false);
    assert_eq!(fs::read_dir(t.p("svm/objects")).unwrap().count(), n);
    t.skill("demo", "demo", "unlabeled");
    assert_eq!(t.approve("a", &["import", &d])["data"]["revision"]["version"], "r3");
    let v = t.ok("a", &["diff", "demo@v1", "v2"]);
    assert!(v["data"]["diff"].as_str().unwrap().contains("+line nine"));
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    let first = t.status("a", "demo")["selected"].clone();
    t.ok("a", &["use", "demo@v2"]);
    t.ok("a", &["undo"]);
    assert_eq!(t.status("a", "demo")["selected"], first);
}

// ---- R04 projects

#[test]
fn projects_resolve_independently() {
    let t = T::new();
    t.two_versions();
    t.init(&["a", "b", "c"]);
    t.ok("a", &["use", "demo@v1"]);
    t.ok("b", &["use", "demo@v2"]);
    let (a, b) = (snapshot(&t.p("a")), snapshot(&t.p("b")));
    t.ok("c", &["global", "demo@v2"]);
    t.ok("c", &["lock"]);
    assert_eq!(t.status("c", "demo")["selected"]["rule"], "global default, locked");
    t.ok("c", &["global", "demo@v1"]);
    assert_eq!(t.status("c", "demo")["selected"]["version"], "v2", "a locked default stays stable");
    t.ok("c", &["lock", "--refresh"]);
    assert_eq!(t.status("c", "demo")["selected"]["version"], "v1");
    assert_eq!(snapshot(&t.p("b")), b);
    t.ok("b", &["disable", "demo"]);
    t.ok("b", &["global", "demo@v2"]);
    t.ok("b", &["lock", "--refresh"]);
    assert_eq!(t.status("b", "demo")["selected"]["enabled"], false);
    assert_eq!(snapshot(&t.p("a")), a);
    assert_eq!(t.status("a", "demo")["selected"]["version"], "v1");
}

#[test]
fn stale_or_tampered_locks_are_reported() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    let m = t.p("a/skills.toml");
    let text = fs::read_to_string(&m).unwrap();
    fs::write(&m, format!("# my note\n{}", text.replace("v1", "v2"))).unwrap();
    assert_eq!(t.err("a", &["plan"], 3)["next"], "svm lock");
    t.err("a", &["restore", "--frozen"], 3);
    t.ok("a", &["lock"]);
    assert!(fs::read_to_string(&m).unwrap().starts_with("# my note"));
    assert_eq!(t.status("a", "demo")["selected"]["version"], "v2");
    let l = t.p("a/skills.lock");
    let good = fs::read_to_string(&l).unwrap();
    fs::write(&l, good.replace("export_name = \"demo\"", "export_name = \"../../x\"")).unwrap();
    t.err("a", &["plan"], 2);
    let digest = good.lines().find(|l| l.starts_with("base_digest")).unwrap();
    fs::write(&l, good.replace(digest, &format!("base_digest = \"{}\"", "0".repeat(64)))).unwrap();
    assert!(t.err("a", &["restore", "--frozen", "--offline"], 3)["message"].as_str().unwrap().contains("missing input"));
}

#[test]
fn nested_projects_need_a_choice() {
    let t = T::new();
    fs::create_dir_all(t.p("a/.git")).unwrap();
    fs::create_dir_all(t.p("a/sub/deep")).unwrap();
    t.init(&["a"]);
    t.ok("a/sub/deep", &["current"]);
    t.init(&["a/sub"]);
    t.err("a/sub/deep", &["current"], 3);
    t.ok("a/sub/deep", &["current", "--root", t.p("a").to_str().unwrap()]);
}

// ---- R06 editing

#[test]
fn edits_are_layered_and_conflicts_wait() {
    let t = T::new();
    t.two_versions();
    t.init(&["a", "b"]);
    for p in ["a", "b"] {
        t.ok(p, &["use", "demo@v1"]);
    }
    t.draft("a", "demo", "--user", |s| s.replace("line 1\n", "line 1\nlog everything\n"));
    assert_eq!(t.ok("a", &["edit", "demo", "--user"])["data"]["resumed"], true);
    t.approve("a", &["save", "demo", "--user"]);
    assert_eq!(t.status("a", "demo")["edits"], serde_json::json!([]), "locks stay stable");
    for p in ["a", "b"] {
        t.ok(p, &["lock", "--refresh", "demo"]);
    }
    t.draft("b", "demo", "--project", |s| s.replace("line 9\n", "line 9 with local inference\n"));
    t.approve("b", &["save", "demo", "--project"]);
    let render = |p: &str| t.ok(p, &["render", "demo"])["data"]["instructions"].as_str().unwrap().to_owned();
    assert!(render("a").contains("log everything") && !render("a").contains("local inference"));
    assert!(render("b").contains("log everything") && render("b").contains("local inference"));

    // v2 changes the same line as b's rule, but not the personal one.
    let locks = snapshot(&t.p("b"));
    t.ok("b", &["render", "demo@v1", "--once"]);
    t.err("b", &["render", "demo@v2", "--once"], 5);
    assert_eq!(snapshot(&t.p("b")), locks);
    t.approve("a", &["use", "demo@v2"]);
    assert!(render("a").contains("log everything") && render("a").contains("line nine"));
    let v = t.err("b", &["use", "demo@v2"], 5);
    let dir = PathBuf::from(v["data"]["draft"].as_str().unwrap());
    for k in ["base", "local", "incoming"] {
        assert!(Path::new(v["data"][k].as_str().unwrap()).join("SKILL.md").exists());
    }
    assert_eq!(snapshot(&t.p("b")), locks, "the working selection is kept");
    t.err("b", &["save", "demo", "--project"], 5); // markers remain
    t.ok("b", &["cancel", "demo", "--project"]);
    assert!(!dir.exists());
    let v = t.err("b", &["use", "demo@v2"], 5);
    let f = PathBuf::from(v["data"]["draft"].as_str().unwrap()).join("SKILL.md");
    let s = fs::read_to_string(&f).unwrap();
    let (head, rest) = s.split_once("<<<<<<<").unwrap();
    let tail = rest.split_once(">>>>>>>").unwrap().1.split_once('\n').unwrap().1;
    fs::write(&f, format!("{head}line nine with local inference\n{tail}")).unwrap();
    t.approve("b", &["save", "demo", "--project"]);
    assert!(render("b").contains("line nine with local inference") && render("b").contains("log everything"));
    // Going back uses the edits saved for v1.
    t.ok("b", &["use", "demo@v1"]);
    assert!(render("b").contains("line 9 with local inference"));
}

#[test]
fn a_changed_draft_invalidates_its_approval() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.draft("a", "demo", "--project", |s| s + "one\n");
    let id = t.err("a", &["save", "demo", "--project"], 4)["data"]["approve"].as_str().unwrap().to_owned();
    t.draft("a", "demo", "--project", |s| s + "two\n");
    t.err("a", &["save", "demo", "--project", "--approve", &id], 5);
    assert_eq!(t.status("a", "demo")["edits"], serde_json::json!([]));
}

// ---- R07 apply

#[test]
fn apply_rollback_disable_and_uninstall() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    let foreign = t.p(&format!("a/{BASE}/skills/mine"));
    fs::create_dir_all(&foreign).unwrap();
    fs::write(foreign.join("SKILL.md"), "mine").unwrap();
    t.ok("a", &["use", "demo@v1"]);
    let id = t.ok("a", &["plan"])["data"]["plan_id"].as_str().unwrap().to_owned();
    assert!(t.exported("a", "demo").is_none(), "a plan writes nothing");
    t.ok("a", &["apply", "--plan", &id]);
    assert_eq!(t.ok("a", &["apply", "--plan", &id])["data"]["changed"], false);
    let v1 = t.exported("a", "demo").unwrap();
    t.ok("a", &["use", "demo@v2"]);
    let s = t.status("a", "demo");
    assert_eq!((s["selected"]["version"].as_str(), s["agents"][0]["applied"]["version"].as_str()), (Some("v2"), Some("v1")));
    assert_eq!(s["agents"][0]["pending"], "apply v2");
    let old = t.ok("a", &["plan"])["data"]["plan_id"].as_str().unwrap().to_owned();
    t.ok("a", &["use", "demo@v1"]);
    t.err("a", &["apply", "--plan", &old], 5); // stale plan
    t.ok("a", &["use", "demo@v2"]);
    t.apply("a");
    assert_ne!(t.exported("a", "demo").unwrap(), v1);
    t.ok("a", &["rollback", "--preview"]);
    let id = t.err("a", &["rollback"], 4)["data"]["approve"].as_str().unwrap().to_owned();
    t.ok("a", &["rollback", "--approve", &id]);
    assert_eq!(t.exported("a", "demo").unwrap(), v1);
    let s = t.status("a", "demo");
    assert_eq!((s["selected"]["version"].as_str(), s["agents"][0]["pending"].as_str()), (Some("v2"), Some("apply v2")), "a rollback keeps the selection");
    t.ok("a", &["disable", "demo"]);
    t.apply("a");
    assert!(t.exported("a", "demo").is_none());
    t.ok("a", &["enable", "demo"]);
    t.apply("a");
    let id = t.err("a", &["uninstall"], 4)["data"]["approve"].as_str().unwrap().to_owned();
    t.ok("a", &["uninstall", "--approve", &id]);
    assert!(t.exported("a", "demo").is_none());
    assert_eq!(fs::read_to_string(foreign.join("SKILL.md")).unwrap(), "mine");
    assert!(!t.p(&format!("a/{BASE}/.svm-txn")).exists());
}

#[test]
fn foreign_folders_links_and_hand_edits_are_protected() {
    let t = T::new();
    t.two_versions();
    t.init(&["a", "b", "c"]);
    for p in ["a", "b", "c"] {
        t.ok(p, &["use", "demo@v1"]);
    }
    // Unmanaged folder
    fs::create_dir_all(t.p(&format!("a/{BASE}/skills/demo"))).unwrap();
    fs::write(t.p(&format!("a/{BASE}/skills/demo/SKILL.md")), "mine").unwrap();
    let v = t.ok("a", &["plan"]);
    assert_eq!(v["data"]["blocked"].as_array().unwrap().len(), 1);
    t.err("a", &["apply", "--plan", v["data"]["plan_id"].as_str().unwrap()], 5);
    assert_eq!(t.exported("a", "demo").unwrap(), "mine");
    // Link that leads out of the project
    fs::create_dir(t.p("outside")).unwrap();
    std::os::unix::fs::symlink(t.p("outside"), t.p(&format!("b/{BASE}"))).unwrap();
    t.err("b", &["plan"], 5);
    assert_eq!(fs::read_dir(t.p("outside")).unwrap().count(), 0);
    // Hand edit: blocked, captured, then recorded without rewriting
    t.apply("c");
    let f = t.p(&format!("c/{BASE}/skills/demo/SKILL.md"));
    let edited = t.exported("c", "demo").unwrap() + "by hand\n";
    fs::write(&f, &edited).unwrap();
    assert_eq!(t.status("c", "demo")["agents"][0]["applied"]["state"], "changed by hand");
    assert_eq!(t.ok("c", &["plan"])["data"]["blocked"].as_array().unwrap().len(), 1);
    t.ok("c", &["capture", "demo", "--project"]);
    t.approve("c", &["save", "demo", "--project"]);
    t.apply("c");
    assert_eq!(t.exported("c", "demo").unwrap(), edited);
    assert_eq!(t.status("c", "demo")["agents"][0]["pending"], "nothing");
    // Explicit replacement keeps a backup
    fs::write(&f, "scrap").unwrap();
    let id = t.ok("c", &["plan", "--replace-drift", "demo"])["data"]["plan_id"].as_str().unwrap().to_owned();
    t.ok("c", &["apply", "--plan", &id]);
    assert_eq!(t.exported("c", "demo").unwrap(), edited);
    assert!(snapshot(&t.p("svm/backups")).values().any(|b| b == b"scrap"));
}

#[test]
fn duplicate_names_are_reported() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    let d = t.p(&format!("home/{BASE}/skills/demo"));
    fs::create_dir_all(&d).unwrap();
    fs::copy(t.p("src/demo/SKILL.md"), d.join("SKILL.md")).unwrap();
    let w = t.ok("a", &["plan"])["warnings"].to_string();
    if AGENT == "claude" {
        assert!(w.contains("instead of this project's"), "{w}");
        t.apply("a");
        assert!(t.status("a", "demo")["agents"][0]["observed"]["overridden_by"].is_string());
        // A different export name avoids the personal skill.
        t.ok("a", &["use", "demo@v1", "--as", "team-demo"]);
        assert_eq!(t.ok("a", &["plan"])["warnings"], serde_json::json!([]));
    } else {
        assert!(w.contains("cannot tell them apart"), "{w}");
    }
}

// ---- R10 recovery

/// Stop the process at every persistent write, then recover offline.
#[test]
fn every_interruption_recovers() {
    let mut points = 0;
    for chunk in (1..=60).collect::<Vec<usize>>().chunks(6) {
        let hits: Vec<bool> = std::thread::scope(|s| {
            let h: Vec<_> = chunk.iter().map(|n| s.spawn(move || interrupted(*n))).collect();
            h.into_iter().map(|h| h.join().unwrap()).collect()
        });
        points += hits.iter().filter(|h| **h).count();
        if hits.contains(&false) {
            assert!(points >= 12, "only {points} interruption points were reached");
            return;
        }
    }
    panic!("the operation never completed");
}

/// Rolling back from {demo v2, other} to {demo v1} covers a replace and a removal. The selection must never move.
fn interrupted(n: usize) -> bool {
    let t = T::new();
    t.two_versions();
    let o = t.skill("other", "other", "other");
    t.approve("a", &["import", &o]);
    t.init(&["a"]);
    fs::create_dir_all(t.p(&format!("a/{BASE}/skills/mine"))).unwrap();
    fs::write(t.p(&format!("a/{BASE}/skills/mine/SKILL.md")), "mine").unwrap();
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    let old = snapshot(&t.p("a"));
    t.ok("a", &["use", "demo@v2"]);
    t.ok("a", &["use", "other"]);
    t.apply("a");
    let new = snapshot(&t.p("a"));
    let id = t.err("a", &["rollback"], 4)["data"]["approve"].as_str().unwrap().to_owned();
    let skills = |m: &BTreeMap<PathBuf, Vec<u8>>| {
        m.iter().filter(|(p, _)| p.to_string_lossy().contains(&format!("/{BASE}/"))).map(|(p, b)| (p.clone(), b.clone())).collect::<BTreeMap<_, _>>()
    };
    let mut c = t.cmd("a", &["rollback", "--approve", &id, "--json"]);
    c.env("SVM_FAULT_AT", n.to_string());
    let (code, _) = out(c);
    if code == 0 {
        assert_eq!(skills(&snapshot(&t.p("a"))), skills(&old));
        return false;
    }
    assert_eq!(code, 99);
    // Nothing else may write until this is settled.
    if fs::read_dir(t.p("svm/transactions")).unwrap().flatten().any(|e| e.path().join("journal.json").exists()) {
        t.err("a", &["use", "demo@v2"], 8);
    }
    t.ok("a", &["recover"]);
    let now = snapshot(&t.p("a"));
    assert!(skills(&now) == skills(&old) || skills(&now) == skills(&new), "point {n}: mixed generation {:?}", now.keys());
    for f in ["a/skills.toml", "a/skills.lock"] {
        let p = t.p(f);
        assert!(now[&p] == new[&p], "point {n}: {f} moved during an agent rollback");
    }
    t.ok("a", &["current"]);
    t.apply("a");
    t.ok("a", &["restore", "--frozen", "--offline"]);
    assert_eq!(t.ok("a", &["recover"])["data"]["recovered"], serde_json::json!([]));
    true
}

/// The same for a selection change on its own.
#[test]
fn an_interrupted_undo_recovers() {
    for n in 1..30 {
        let t = T::new();
        t.two_versions();
        t.init(&["a"]);
        t.ok("a", &["use", "demo@v1"]);
        let old = snapshot(&t.p("a"));
        t.ok("a", &["use", "demo@v2"]);
        let new = snapshot(&t.p("a"));
        let mut c = t.cmd("a", &["undo", "--json"]);
        c.env("SVM_FAULT_AT", n.to_string());
        let code = out(c).0;
        t.ok("a", &["recover"]);
        let now = snapshot(&t.p("a"));
        if code == 0 {
            assert!(n > 4 && now == old);
            return;
        }
        assert!(now == old || now == new, "point {n}");
        t.ok("a", &["restore", "--frozen"]);
    }
    panic!("undo never completed");
}

#[test]
fn recovery_stops_on_outside_changes() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    t.ok("a", &["use", "demo@v2"]);
    let id = t.ok("a", &["plan"])["data"]["plan_id"].as_str().unwrap().to_owned();
    // Find the point just after the old folder was moved away.
    for n in 1..30 {
        let mut c = t.cmd("a", &["apply", "--plan", &id, "--json"]);
        c.env("SVM_FAULT_AT", n.to_string());
        assert_eq!(out(c).0, 99);
        if t.exported("a", "demo").is_none() {
            break;
        }
        t.ok("a", &["recover"]);
    }
    fs::create_dir_all(t.p(&format!("a/{BASE}/skills/demo"))).unwrap();
    fs::write(t.p(&format!("a/{BASE}/skills/demo/SKILL.md")), "someone else").unwrap();
    t.err("a", &["recover"], 8);
    assert_eq!(t.exported("a", "demo").unwrap(), "someone else");
    fs::remove_dir_all(t.p(&format!("a/{BASE}/skills/demo"))).unwrap();
    t.ok("a", &["recover"]);
    assert!(t.exported("a", "demo").unwrap().contains("line 9"));
}

#[test]
fn write_failure_restores_and_second_writer_waits() {
    use std::os::unix::fs::PermissionsExt;
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    let v1 = t.exported("a", "demo");
    t.ok("a", &["use", "demo@v2"]);
    let id = t.ok("a", &["plan"])["data"]["plan_id"].as_str().unwrap().to_owned();
    let dir = t.p(&format!("a/{BASE}/skills"));
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let v = t.err("a", &["apply", "--plan", &id], 6);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(v["message"].as_str().unwrap().contains("previous files were restored"));
    assert_eq!(t.exported("a", "demo"), v1);
    let lock = fs::read_dir(t.p("svm/locks")).unwrap().next().unwrap().unwrap().path();
    let f = fs::OpenOptions::new().write(true).open(lock).unwrap();
    f.lock().unwrap();
    t.err("a", &["apply", "--plan", &id], 5);
    drop(f);
    t.ok("a", &["apply", "--plan", &id]);
}

#[test]
fn clean_restore_bundle_and_backup() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.draft("a", "demo", "--project", |s| s + "team rule\n");
    t.approve("a", &["save", "demo", "--project"]);
    t.apply("a");
    let want = t.exported("a", "demo");
    let file = t.p("team.json");
    t.ok("a", &["bundle", "export", file.to_str().unwrap()]);
    let text = fs::read_to_string(&file).unwrap();
    assert!(!text.contains(t.p("").to_str().unwrap()), "no local paths are shared");
    for f in ["skills.toml", "skills.lock"] {
        assert!(!fs::read_to_string(t.p("a").join(f)).unwrap().contains(t.p("").to_str().unwrap()));
        fs::copy(t.p("a").join(f), t.p("b").join(f)).unwrap();
        fs::copy(t.p("a").join(f), t.p("c").join(f)).unwrap();
    }
    // Same machine, clean folder
    t.ok("b", &["restore", "--frozen", "--offline"]);
    t.apply("b");
    assert_eq!(t.exported("b", "demo"), want);
    // Another machine: missing inputs fail, then the bundle supplies them
    let other = |args: &[&str]| {
        let mut a = args.to_vec();
        a.push("--json");
        let mut c = t.cmd("c", &a);
        c.env("SVM_HOME", t.p("svm2"));
        out(c)
    };
    assert_eq!(other(&["restore", "--frozen"]).0, 3);
    let (c, v) = other(&["bundle", "import", file.to_str().unwrap()]);
    assert_eq!(c, 4);
    let id = v["data"]["approve"].as_str().unwrap().to_owned();
    assert_eq!(other(&["bundle", "import", file.to_str().unwrap(), "--approve", &id]).0, 0);
    assert_eq!(other(&["restore", "--frozen"]).0, 0);
    let (_, v) = other(&["plan"]);
    assert_eq!(other(&["apply", "--plan", v["data"]["plan_id"].as_str().unwrap()]).0, 0);
    assert_eq!(t.exported("c", "demo"), want);
    // Tampered bundle
    fs::write(&file, text.replace("team rule", "evil rule")).unwrap();
    let mut c = t.cmd("c", &["bundle", "import", file.to_str().unwrap(), "--json"]);
    c.env("SVM_HOME", t.p("svm3"));
    assert_eq!(out(c).0, 2);
    // Backup opens as a working catalog
    t.ok("a", &["backup", t.p("bk").to_str().unwrap()]);
    let mut c = t.cmd("a", &["restore", "--frozen", "--json"]);
    c.env("SVM_HOME", t.p("bk"));
    assert_eq!(out(c).0, 0);
}

#[test]
fn moved_project_keeps_ownership() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    let old = t.p("a");
    fs::rename(&old, t.p("moved")).unwrap();
    t.ok("moved", &["init", "--moved-from", old.to_str().unwrap()]);
    let v = t.ok("moved", &["plan"]);
    assert_eq!(v["data"]["actions"][0]["action"], "unchanged");
}

// ---- R05 remote sources, served from a local fixture

type Files = BTreeMap<String, (u16, String, Vec<u8>)>;

struct Web {
    base: String,
    files: std::sync::Arc<std::sync::Mutex<Files>>,
}

impl Web {
    fn new() -> Web {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let files = std::sync::Arc::new(std::sync::Mutex::new(Files::new()));
        let f = files.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let mut c = c;
                let (mut buf, mut n) = ([0u8; 4096], 0);
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut buf[n..]) {
                        Ok(0) | Err(_) => break,
                        Ok(k) => n += k,
                    }
                }
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split(' ').nth(1).unwrap_or("").to_owned();
                let (s, h, b) = f.lock().unwrap().get(&path).cloned().unwrap_or((404, String::new(), vec![]));
                let _ = write!(c, "HTTP/1.1 {s} X\r\nContent-Length: {}\r\nConnection: close\r\n{h}\r\n", b.len());
                let _ = c.write_all(&b);
            }
        });
        Web { base, files }
    }
    fn set(&self, path: &str, status: u16, header: &str, body: impl Into<Vec<u8>>) {
        self.files.lock().unwrap().insert(path.into(), (status, header.into(), body.into()));
    }
    fn commit(&self, sha: char, files: &[(&str, &str)]) {
        let sha = sha.to_string().repeat(40);
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()));
        for (p, s) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(s.len() as u64);
            h.set_mode(0o644);
            b.append_data(&mut h, format!("skills-{sha}/{p}"), s.as_bytes()).unwrap();
        }
        self.set("/repos/ex/skills/commits/main", 200, "", sha.clone());
        self.set(&format!("/repos/ex/skills/commits/{sha}"), 200, "", sha.clone());
        self.set(&format!("/ex/skills/tar.gz/{sha}"), 200, "", b.into_inner().unwrap().finish().unwrap());
    }
}

#[test]
fn github_import_update_decline_and_conflict() {
    let t = T::new();
    let w = Web::new();
    let run = |cwd: &str, home: &str, a: &[&str]| {
        let mut a = a.to_vec();
        a.push("--json");
        let mut c = t.cmd(cwd, &a);
        c.env("SVM_TEST_BASE", &w.base).env("SVM_HOME", t.p(home));
        out(c)
    };
    let md = |b: &str| format!("---\nname: backend\ndescription: d\nmetadata:\n  version: \"1.0\"\n---\n{b}");
    let other = "---\nname: other\ndescription: d\n---\nx";
    w.commit('a', &[("skills/backend/SKILL.md", &md(BODY)), ("skills/other/SKILL.md", other)]);
    let (c, v) = run("a", "svm", &["import", "github:ex/skills", "--ref", "main"]);
    assert_eq!((c, v["data"]["candidates"].as_array().unwrap().len()), (3, 2));
    let imp = ["import", "github:ex/skills", "--ref", "main", "--path", "skills/backend"];
    let (_, v) = run("a", "svm", &imp);
    let id = v["data"]["approve"].as_str().unwrap().to_owned();
    let (c, v) = run("a", "svm", &[&imp[..], &["--approve", &id]].concat());
    assert_eq!((c, v["data"]["revision"]["label_source"].as_str()), (0, Some("publisher")));
    t.init(&["a"]);
    t.ok("a", &["use", "backend@1.0"]);
    t.draft("a", "backend", "--project", |s| s.replace("line 1\n", "line 1 local\n"));
    t.approve("a", &["save", "backend", "--project"]);
    let before = snapshot(&t.p("a"));

    // The branch moves; the lock does not. The publisher reused its label.
    w.commit('b', &[("skills/backend/SKILL.md", &md(&BODY.replace("line 9", "line nine"))), ("skills/other/SKILL.md", other)]);
    assert_eq!(run("a", "svm", &["check", "backend"]).1["data"]["changed"], true);
    let (c, v) = run("a", "svm", &["update", "backend", "--preview"]);
    assert_eq!((c, v["data"]["conflict"].as_bool()), (0, Some(false)));
    assert_eq!(snapshot(&t.p("a")), before);
    let id = v["data"]["approve"].as_str().unwrap().to_owned();
    // The source moves again after review, so the old approval no longer counts.
    w.commit('c', &[("skills/backend/SKILL.md", &md(&BODY.replace("line 1\n", "line one\n")))]);
    assert_eq!(run("a", "svm", &["update", "backend", "--approve", &id]).0, 5);
    assert_eq!(snapshot(&t.p("a")), before);
    let (_, v) = run("a", "svm", &["update", "backend", "--preview"]);
    assert_eq!(v["data"]["conflict"], true);
    let c3 = v["data"]["approve"].as_str().unwrap().to_owned();
    assert_eq!(run("a", "svm", &["update", "backend", "--approve", &c3]).0, 5);
    assert_eq!(snapshot(&t.p("a")), before, "a conflict keeps the working copy");
    t.ok("a", &["cancel", "backend", "--project"]);
    // Return to the non-conflicting commit and accept it.
    w.commit('b', &[("skills/backend/SKILL.md", &md(&BODY.replace("line 9", "line nine")))]);
    let (c, v) = run("a", "svm", &["update", "backend", "--approve", &id]);
    assert_eq!(c, 0, "{v:#}");
    let text = t.ok("a", &["render", "backend"])["data"]["instructions"].as_str().unwrap().to_owned();
    assert!(text.contains("line 1 local") && text.contains("line nine"));
    // Source disappears: saved versions still work offline.
    w.files.lock().unwrap().clear();
    assert_eq!(run("a", "svm", &["check", "backend"]).0, 6);
    t.ok("a", &["restore", "--frozen", "--offline"]);

    // A second machine fetches the locked commit, and only when asked.
    t.ok("b", &["init"]);
    t.ok("b", &["use", "backend@1.0", "--no-project-edits"]);
    for f in ["skills.toml", "skills.lock"] {
        fs::copy(t.p("b").join(f), t.p("c").join(f)).unwrap();
    }
    w.commit('a', &[("skills/backend/SKILL.md", &md(BODY))]);
    assert_eq!(run("c", "svm2", &["restore", "--frozen"]).0, 3);
    let (c, v) = run("c", "svm2", &["restore", "--frozen", "--fetch"]);
    assert_eq!(c, 4, "{v:#}");
    let id = v["data"]["approve"].as_str().unwrap().to_owned();
    let (c, v) = run("c", "svm2", &["restore", "--frozen", "--fetch", "--approve", &id]);
    assert_eq!(c, 0, "{v:#}");
}

#[test]
fn https_text_and_bad_responses() {
    let t = T::new();
    let w = Web::new();
    let run = |a: &[&str]| {
        let mut a = a.to_vec();
        a.push("--json");
        let mut c = t.cmd("a", &a);
        c.env("SVM_TEST_BASE", &w.base);
        out(c)
    };
    let url = |p: &str| format!("{}{p}", w.base);
    w.set("/review.md", 200, "Content-Type: text/plain\r\n", "Check errors.");
    let a = [&*url("/review.md"), "--description", "Use for reviews."];
    let (c, v) = run(&["import", a[0], a[1], a[2]]);
    assert_eq!(c, 4);
    let id = v["data"]["approve"].as_str().unwrap().to_owned();
    assert_eq!(run(&["import", a[0], a[1], a[2], "--approve", &id]).0, 0);
    w.set("/html", 200, "Content-Type: text/html\r\n", "<html>");
    assert_eq!(run(&["import", &url("/html"), "--description", "d"]).0, 2);
    w.set("/big", 200, "", vec![b'a'; 1024 * 1024 + 10]);
    assert_eq!(run(&["import", &url("/big"), "--description", "d"]).0, 2);
    w.set("/inside", 302, "Location: http://169.254.169.254/latest\r\n", "");
    assert_eq!(run(&["import", &url("/inside"), "--description", "d"]).0, 2);
    w.set("/loop", 302, "Location: /loop\r\n", "");
    assert_eq!(run(&["import", &url("/loop"), "--description", "d"]).0, 6);
    assert_eq!(run(&["import", &url("/none"), "--description", "d"]).0, 6);
    let v = t.err("a", &["import", "https://user:hunter2@example.org/a.md"], 2);
    assert!(!v.to_string().contains("hunter2"));
    assert_eq!(t.ok("a", &["list"])["data"]["skills"].as_array().unwrap().len(), 1);
}

// ---- R08 plugin server

fn mcp(t: &T, calls: &[(&str, Value)]) -> Vec<Value> {
    let mut c = t.cmd("home", &["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut i = c.stdin.take().unwrap();
    for (n, (tool, args)) in calls.iter().enumerate() {
        writeln!(i, "{}", serde_json::json!({"jsonrpc": "2.0", "id": n, "method": "tools/call", "params": {"name": tool, "arguments": args}})).unwrap();
    }
    drop(i);
    let o = c.wait_with_output().unwrap();
    String::from_utf8(o.stdout).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["result"].clone()).collect()
}

#[test]
fn plugin_matches_the_cli_and_cannot_write() {
    let t = T::new();
    let a = t.p("a");
    let root = serde_json::json!({"project_root": a});
    assert_eq!(mcp(&t, &[("svm_status", root.clone())])[0]["structuredContent"]["result"], "unresolved_selection");
    assert!(!t.p("svm").exists(), "a read creates nothing");
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    t.ok("a", &["use", "demo@v2"]);
    let before = (snapshot(&t.p("svm")), snapshot(&a));
    let r = mcp(
        &t,
        &[
            ("svm_status", root.clone()),
            ("svm_preview", root.clone()),
            ("svm_preview", serde_json::json!({"project_root": a, "skill": "demo", "version": "v1"})),
            ("svm_versions", serde_json::json!({"skill": "demo"})),
            ("svm_activity", root.clone()),
            ("svm_status", serde_json::json!({"project_root": t.p("home")})),
            ("svm_status", serde_json::json!({"project_root": "relative"})),
            ("svm_apply", root.clone()),
            ("svm_versions", serde_json::json!({"skill": "demo; touch x"})),
        ],
    );
    assert_eq!((snapshot(&t.p("svm")), snapshot(&a)), before);
    assert_eq!(r[0]["structuredContent"]["data"], t.ok("a", &["current"])["data"]);
    let s = &r[0]["structuredContent"]["data"]["skills"][0];
    assert_eq!(
        (s["selected"]["version"].as_str(), s["agents"][0]["applied"]["version"].as_str(), s["agents"][0]["observed"]["invocation"].as_str()),
        (Some("v2"), Some("v1"), Some("unknown"))
    );
    assert!(r[2]["structuredContent"]["data"]["diff"].as_str().unwrap().contains("+line 9"));
    assert_eq!(r[4]["structuredContent"]["data"]["invocations"], "unknown");
    for x in &r[5..] {
        assert_eq!(x["isError"], true, "{x}");
    }
}

// ---- R09 activity

#[test]
fn activity_is_opt_in_exact_and_clearable() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    assert_eq!(t.ok("a", &["activity", "show"])["data"]["events"], serde_json::json!([]));
    t.ok("a", &["activity", "enable"]);
    t.ok("a", &["use", "demo@v2"]);
    t.ok("a", &["use", "demo@v1"]);
    let id = t.ok("a", &["plan"])["data"]["plan_id"].as_str().unwrap().to_owned();
    t.ok("a", &["apply", "--plan", &id]);
    t.ok("a", &["apply", "--plan", &id]);
    let v = t.ok("a", &["activity", "show"])["data"].clone();
    assert_eq!(v["counts"], serde_json::json!({"select": 2, "apply": 1}));
    assert_eq!(v["invocations"], "unknown");
    let f = t.p("events.json");
    t.ok("a", &["activity", "export", f.to_str().unwrap()]);
    let text = fs::read_to_string(&f).unwrap();
    assert!(!text.contains("line 1") && !text.contains(t.p("").to_str().unwrap()));
    t.ok("a", &["activity", "disable"]);
    t.ok("a", &["use", "demo@v2"]);
    assert_eq!(t.ok("a", &["activity", "show"])["data"]["events"].as_array().unwrap().len(), 3);
    t.ok("a", &["activity", "clear"]);
    assert_eq!(t.ok("a", &["activity", "show"])["data"]["events"], serde_json::json!([]));
    t.ok("a", &["undo"]);
    t.ok("a", &["restore", "--frozen"]);
}

// ---- several agents

#[test]
fn agents_are_independent() {
    let t = T::new();
    let other = if AGENT == "claude" { "codex" } else { "claude" };
    let theirs = |n: &str| t.p("a").join(if AGENT == "claude" { ".agents" } else { ".claude" }).join("skills").join(n);
    let apply_other = || {
        let id = t.ok("a", &["plan", "--agent", other])["data"]["plan_id"].as_str().unwrap().to_owned();
        t.ok("a", &["apply", "--plan", &id]);
    };
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    assert!(!theirs("demo").exists());
    apply_other();
    // One lock gives both agents the same bytes.
    assert_eq!(fs::read(theirs("demo").join("SKILL.md")).unwrap(), t.exported("a", "demo").unwrap().into_bytes());
    t.ok("a", &["use", "demo@v2"]);
    t.apply("a");
    let s = t.status("a", "demo");
    let of = |a: &str| s["agents"].as_array().unwrap().iter().find(|x| x["agent"] == a).unwrap().clone();
    assert_eq!((of(AGENT)["pending"].as_str(), of(other)["pending"].as_str()), (Some("nothing"), Some("apply v2")));
    assert_eq!(of(other)["applied"]["version"], "v1");
    // Without a default, two agents in use need a choice.
    let mut c = t.cmd("a", &["plan", "--json"]);
    c.env_remove("SVM_AGENT");
    assert_eq!(out(c).0, 3);
    t.err("a", &["plan", "--agent", "other"], 7);
    // Rollback and uninstall touch one agent's files.
    let before = snapshot(&theirs(""));
    let id = t.err("a", &["rollback"], 4)["data"]["approve"].as_str().unwrap().to_owned();
    t.ok("a", &["rollback", "--approve", &id]);
    assert!(t.exported("a", "demo").unwrap().contains("line 9"));
    let id = t.err("a", &["uninstall"], 4)["data"]["approve"].as_str().unwrap().to_owned();
    t.ok("a", &["uninstall", "--approve", &id]);
    assert!(t.exported("a", "demo").is_none());
    assert_eq!(snapshot(&theirs("")), before);
}

#[test]
fn commands_that_run_on_load_are_refused_for_claude() {
    let t = T::new();
    let d = t.skill("s", "s", "Today is !`date`.\n");
    t.approve("a", &["import", &d]);
    t.init(&["a"]);
    t.ok("a", &["use", "s"]);
    let v = t.ok("a", &["plan"]);
    if AGENT == "claude" {
        assert!(v["data"]["blocked"][0].as_str().unwrap().contains("runs while loading"));
        t.err("a", &["apply", "--plan", v["data"]["plan_id"].as_str().unwrap()], 5);
        assert!(t.exported("a", "s").is_none());
        t.draft("a", "s", "--project", |x| x.replace("!`date`", "the current date"));
        t.approve("a", &["save", "s", "--project"]);
    }
    t.apply("a");
    let h = t.p("src/h.md");
    fs::write(&h, "---\nname: h\ndescription: d\nhooks:\n  Stop: []\n---\nx\n").unwrap();
    t.err("a", &["import", h.to_str().unwrap()], 7);
    t.approve("a", &["import", h.to_str().unwrap(), "--instructions-only"]);
}

/// Rolling back one agent never changes what the project, or the other agent, intends. Checked in both orders.
#[test]
fn rollback_is_isolated_by_agent() {
    let other = if AGENT == "claude" { "codex" } else { "claude" };
    for (first, second) in [(AGENT, other), (other, AGENT)] {
        let t = T::new();
        let apply = |a: &str| {
            let id = t.ok("a", &["plan", "--agent", a])["data"]["plan_id"].as_str().unwrap().to_owned();
            t.ok("a", &["apply", "--plan", &id]);
        };
        let files = || (fs::read(t.p("a/skills.toml")).unwrap(), fs::read(t.p("a/skills.lock")).unwrap());
        // Applied version and pending work for (first, second), plus the shared selection.
        let state = || {
            let s = t.status("a", "demo");
            let of = |a: &str| {
                let x = s["agents"].as_array().unwrap().iter().find(|x| x["agent"] == a).unwrap().clone();
                format!("{} {}", x["applied"]["version"].as_str().unwrap(), x["pending"].as_str().unwrap())
            };
            (of(first), of(second), s["selected"]["version"].as_str().unwrap().to_owned())
        };
        let want = |a: &str, b: &str| (a.to_owned(), b.to_owned(), "v2".to_owned());
        t.two_versions();
        t.init(&["a"]);
        t.ok("a", &["use", "demo@v1"]);
        t.err("a", &["rollback", "--agent", first], 3); // no history yet
        apply(first);
        t.err("a", &["rollback", "--agent", first], 3); // nothing before the first apply
        apply(second);
        t.ok("a", &["use", "demo@v2"]);
        apply(first);
        apply(second);
        assert_eq!(state(), want("v2 nothing", "v2 nothing"));
        let intent = files();
        let plan_of = |a: &str| t.ok("a", &["plan", "--agent", a])["data"].clone();
        let theirs = plan_of(second);

        let v = t.ok("a", &["rollback", "--agent", first, "--preview"])["data"]["rollback"].clone();
        assert_eq!((v["agent"].as_str(), v["selection_changed"].as_bool()), (Some(first), Some(false)));
        assert_eq!((v["restores"][0]["version"].as_str(), v["selected"][0]["version"].as_str()), (Some("v1"), Some("v2")));
        assert_eq!(v["next_apply"], serde_json::json!(["apply demo@v2"]));
        let id = t.err("a", &["rollback", "--agent", first], 4)["data"]["approve"].as_str().unwrap().to_owned();
        let r = t.ok("a", &["rollback", "--agent", first, "--approve", &id]);
        assert_eq!(r["data"]["plan"]["rollback"], v);
        assert_eq!((state(), files() == intent), (want("v1 apply v2", "v2 nothing"), true));
        assert_eq!(plan_of(second), theirs, "the other agent's plan is unchanged");
        // Repeating the same approval must not move anything again.
        t.err("a", &["rollback", "--agent", first, "--approve", &id], 5);
        assert_eq!(state(), want("v1 apply v2", "v2 nothing"));

        t.approve("a", &["rollback", "--agent", second]);
        assert_eq!((state(), files() == intent), (want("v1 apply v2", "v1 apply v2"), true));
        apply(first);
        assert_eq!((state(), files() == intent), (want("v2 nothing", "v1 apply v2"), true));

        // A hand edit blocks the rollback until it is explicitly replaced, and a backup is kept.
        let f = t.p("a").join(if first == "claude" { ".claude" } else { ".agents" }).join("skills/demo/SKILL.md");
        fs::write(&f, "scrap").unwrap();
        t.err("a", &["rollback", "--agent", first], 5);
        assert_eq!(fs::read_to_string(&f).unwrap(), "scrap");
        t.approve("a", &["rollback", "--agent", first, "--replace-drift", "demo"]);
        assert!(snapshot(&t.p("svm/backups")).values().any(|b| b == b"scrap"));
        assert_eq!((state(), files() == intent), (want("v1 apply v2", "v1 apply v2"), true));
        // Changing the shared selection is a separate, explicit step.
        t.ok("a", &["undo"]);
        assert_eq!(t.status("a", "demo")["selected"]["version"], "v1");
        assert!(files() != intent);
    }
}
