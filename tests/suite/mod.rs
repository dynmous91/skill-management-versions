//! Acceptance tests. Every test uses its own catalog, home and projects in a temporary folder.
use crate::{AGENT, BASE};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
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

/// Ambiguous names stop a plan unless exactly the copies found were accepted. Nothing foreign is ever touched.
#[test]
fn duplicate_names_block_activation() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    let plan = |x: &[&str]| t.ok("a", &[&["plan"], x].concat())["data"].clone();
    let blocked = |v: &Value| v["blocked"].as_array().unwrap().len();
    let id = |v: &Value| v["plan_id"].as_str().unwrap().to_owned();
    let copy = |dir: &str, body: &str| {
        let d = t.p("home").join(BASE).join("skills").join(dir);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("SKILL.md"), format!("---\nname: demo\ndescription: d\n---\n{body}")).unwrap();
        d
    };
    assert_eq!(t.ok("a", &["conflicts"])["data"]["conflicts"], serde_json::json!([]));
    let clean = plan(&[]);
    assert_eq!((blocked(&clean), &clean["conflicts"]), (0, &serde_json::json!([])));

    // A copy that appears after the review stops the apply. The folder name does not matter, only the skill name.
    let other = copy("renamed", "one");
    let home = snapshot(&t.p("home"));
    t.err("a", &["apply", "--plan", &id(&clean)], 5);
    assert!(t.exported("a", "demo").is_none());
    let v = plan(&[]);
    assert_eq!((blocked(&v), v["conflicts"][0]["path"].as_str()), (1, other.to_str()));
    assert!(v["blocked"][0].as_str().unwrap().contains("--as <name>"));
    t.err("a", &["apply", "--plan", &id(&v)], 5);
    let c = t.ok("a", &["conflicts", "--agent", AGENT])["data"]["conflicts"].clone();
    assert_eq!((c[0]["kind"].as_str(), c[0]["agent"].as_str()), (Some("separate_copy"), Some(AGENT)));

    // Accepting is limited to this name and these copies.
    assert_eq!(blocked(&plan(&["--allow-conflict", "other"])), 1);
    let ok = plan(&["--allow-conflict", "demo"]);
    assert_eq!((blocked(&ok), ok["conflicts"][0]["allowed"].as_bool()), (0, Some(true)));
    copy("renamed", "changed after the review");
    t.err("a", &["apply", "--plan", &id(&ok)], 5);
    copy("renamed", "one");
    let second = copy("second", "two");
    t.err("a", &["apply", "--plan", &id(&ok)], 5);
    assert!(t.exported("a", "demo").is_none());
    fs::remove_dir_all(second).unwrap();
    t.ok("a", &["apply", "--plan", &id(&ok)]);
    assert!(t.exported("a", "demo").is_some());
    let s = t.status("a", "demo")["agents"][0]["observed"]["overridden_by"].clone();
    assert_eq!(s.is_string(), AGENT == "claude", "a personal skill replaces the project's only in Claude Code");

    // The earlier acceptance does not carry over to the next change, including a rollback.
    assert_eq!(blocked(&plan(&[])), 0, "files already in place are only reported");
    t.ok("a", &["use", "demo@v2"]);
    assert_eq!(blocked(&plan(&[])), 1);
    let id2 = id(&plan(&["--allow-conflict", "demo"]));
    t.ok("a", &["apply", "--plan", &id2]);
    t.err("a", &["rollback"], 5);
    t.approve("a", &["rollback", "--allow-conflict", "demo"]);
    // Another export name resolves it, and the managed copy under the old name can be removed.
    t.ok("a", &["use", "demo@v1", "--as", "team-demo"]);
    let v = plan(&[]);
    assert_eq!((blocked(&v), &v["conflicts"]), (0, &serde_json::json!([])));
    t.apply("a");
    assert!(t.exported("a", "demo").is_none() && t.exported("a", "team-demo").is_some());
    // Removing works even while the name is ambiguous.
    t.ok("a", &["use", "demo@v1", "--as", "demo"]);
    let id3 = id(&plan(&["--allow-conflict", "demo"]));
    t.ok("a", &["apply", "--plan", &id3]);
    t.approve("a", &["uninstall"]);
    assert!(t.exported("a", "demo").is_none());

    // An unmanaged folder at the target is a different problem and can never be accepted.
    let mine = t.p(&format!("a/{BASE}/skills/demo"));
    fs::create_dir_all(&mine).unwrap();
    fs::write(mine.join("SKILL.md"), "mine").unwrap();
    let v = plan(&["--allow-conflict", "demo", "--replace-drift", "demo"]);
    assert!(v["blocked"][0].as_str().unwrap().contains("not managed by svm"));
    t.err("a", &["apply", "--plan", &id(&v)], 5);
    assert!(t.ok("a", &["conflicts"])["data"]["conflicts"].to_string().contains("unmanaged_target"));
    assert_eq!(t.exported("a", "demo").unwrap(), "mine");
    assert_eq!(snapshot(&t.p("home")), home);
}

/// Copies in the repository's parent folders are found, and nested ones where the agent looks for them.
#[test]
fn duplicates_are_found_where_the_agent_looks() {
    let t = T::new();
    t.two_versions();
    fs::create_dir_all(t.p("a/.git")).unwrap();
    fs::create_dir_all(t.p("a/sub")).unwrap();
    t.init(&["a/sub"]);
    t.ok("a/sub", &["use", "demo@v1"]);
    let found = || t.ok("a/sub", &["conflicts", "--agent", AGENT])["data"]["conflicts"].as_array().unwrap().len();
    let put = |p: String| {
        fs::create_dir_all(t.p(&p)).unwrap();
        fs::copy(t.p("src/demo/SKILL.md"), t.p(&p).join("SKILL.md")).unwrap();
    };
    put(format!("a/{BASE}/skills/demo"));
    assert_eq!(found(), 1);
    put(format!("home/{BASE}/skills/group/demo"));
    assert_eq!(found(), if AGENT == "codex" { 2 } else { 1 });
    // A link back to the project's own copy is not another skill.
    t.ok("a/sub", &["use", "demo@v1", "--as", "own"]);
    t.apply("a/sub");
    std::os::unix::fs::symlink(t.p(&format!("a/sub/{BASE}/skills/own")), t.p(&format!("home/{BASE}/skills/own"))).unwrap();
    assert_eq!(found(), 0);
}

// ---- R10 recovery

/// Stop the process at every persistent write, then recover offline.
#[test]
fn every_interruption_recovers() {
    let mut points = 0;
    for chunk in (1..=60).collect::<Vec<usize>>().chunks(10) {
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
    // Recovery can itself be stopped, and is then simply repeated.
    let mut c = t.cmd("a", &["recover", "--json"]);
    c.env("SVM_FAULT_AT", (n % 4 + 1).to_string());
    assert!([0, 99].contains(&out(c).0));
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

/// The disk fills up at each write in turn and stays full until the command ends. Every command must leave the old state,
/// the new state, or a pending change that svm recover settles once there is space again.
#[test]
fn a_full_disk_never_leaves_a_mixed_state() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    fs::create_dir_all(t.p(&format!("a/{BASE}/skills/mine"))).unwrap();
    fs::write(t.p(&format!("a/{BASE}/skills/mine/SKILL.md")), "mine").unwrap();
    for v in ["demo@v1", "demo@v2"] {
        t.ok("a", &["use", v]);
        t.apply("a");
    }
    let intent = || (fs::read(t.p("a/skills.toml")).unwrap(), fs::read(t.p("a/skills.lock")).unwrap());
    let full = |args: &[&str], n: usize| {
        let mut c = t.cmd("a", &[args, &["--json"]].concat());
        c.env("SVM_FULL_AT", n.to_string());
        out(c)
    };
    for what in ["apply", "rollback", "use", "undo"] {
        let (mut failures, mut pending) = (0, 0);
        for n in 1..40 {
            // Start from v2 selected and applied, or v1 applied when there must be something to apply.
            t.ok("a", &["use", "demo@v2"]);
            t.apply("a");
            if what == "apply" {
                t.ok("a", &["use", "demo@v1"]);
            }
            let id = match what {
                "apply" => t.ok("a", &["plan"])["data"]["plan_id"].clone(),
                "rollback" => {
                    // Make the generation before the current one v1.
                    t.ok("a", &["use", "demo@v1"]);
                    t.apply("a");
                    t.ok("a", &["use", "demo@v2"]);
                    t.apply("a");
                    t.err("a", &["rollback"], 4)["data"]["approve"].clone()
                }
                _ => Value::Null,
            };
            let id = id.as_str().unwrap_or("");
            let (files, chosen) = (t.exported("a", "demo").unwrap(), intent());
            let (code, v) = match what {
                "apply" => full(&["apply", "--plan", id], n),
                "rollback" => full(&["rollback", "--approve", id], n),
                "use" => full(&["use", "demo@v1"], n),
                _ => full(&["undo"], n),
            };
            if code != 0 {
                failures += 1;
                assert!(code == 6 || code == 8, "{what} {n}: {v}");
                assert!(v["next"].as_str().unwrap().contains("disk space"), "{what} {n}: {v}");
                let waiting = t.p("svm/transactions").read_dir().unwrap().count();
                assert_eq!(waiting > 0, code == 8, "{what} {n}: a pending change is always announced: {v}");
                if code == 8 {
                    pending += 1;
                    t.ok("a", &["recover"]);
                } else {
                    assert_eq!((t.exported("a", "demo").unwrap(), intent()), (files.clone(), chosen.clone()), "{what} {n}");
                }
            }
            if what == "apply" || what == "rollback" {
                assert_eq!(intent(), chosen, "{what} {n}: the selection never moves");
            } else {
                assert_eq!(t.exported("a", "demo").unwrap(), files, "{what} {n}: applied files never move");
            }
            assert_eq!(t.exported("a", "mine").unwrap(), "mine");
            t.ok("a", &["restore", "--frozen"]);
            assert!(t.ok("a", &["doctor"])["data"].to_string().contains("every saved version are present"));
            if code == 0 {
                break;
            }
            assert!(n < 39, "{what} never completed");
        }
        assert!(failures >= 2 && pending >= 1, "{what}: {failures} failures, {pending} pending");
    }
}

/// An older catalog, as left by the previous release.
fn downgrade(t: &T) {
    let db = rusqlite::Connection::open(t.p("svm/catalog.sqlite")).unwrap();
    db.execute_batch(
        "DROP TABLE diagnostics; DROP INDEX events_by_project; ALTER TABLE events DROP COLUMN project_id;
         ALTER TABLE events DROP COLUMN agent; PRAGMA user_version=3;",
    )
    .unwrap();
}

#[test]
fn an_interrupted_upgrade_keeps_the_old_catalog() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    let version = |p: &Path| -> i64 { rusqlite::Connection::open(p).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap() };
    let current = version(&t.p("svm/catalog.sqlite"));
    for (key, code) in [("SVM_FAULT_AT", 99), ("SVM_FULL_AT", 6)] {
        for n in 1..10 {
            downgrade(&t);
            fs::remove_dir_all(t.p("svm/backups")).unwrap();
            let mut c = t.cmd("a", &["current", "--json"]);
            c.env(key, n.to_string());
            let (got, v) = out(c);
            if got == 0 {
                assert!(n > 2);
                break;
            }
            assert_eq!(got, code, "{v}");
            assert_eq!(version(&t.p("svm/catalog.sqlite")), 3, "{key} {n}: the upgrade is all or nothing");
            // The copy saved first opens as a catalog of its own and upgrades. A failed copy leaves no file behind.
            let copies: Vec<_> = fs::read_dir(t.p("svm/backups")).unwrap().flatten().map(|e| e.path()).collect();
            assert_eq!(copies.len(), usize::from(!(key == "SVM_FULL_AT" && n == 1)), "{key} {n}");
            for b in copies {
                assert_eq!(version(&b), 3);
                let home = t.p("old");
                fs::create_dir(&home).unwrap();
                fs::copy(&b, home.join("catalog.sqlite")).unwrap();
                fs::rename(t.p("svm/objects"), home.join("objects")).unwrap();
                let mut c = t.cmd("a", &["restore", "--frozen", "--json"]);
                c.env("SVM_HOME", &home);
                assert_eq!(out(c).0, 0);
                fs::rename(home.join("objects"), t.p("svm/objects")).unwrap();
                fs::remove_dir_all(home).unwrap();
            }
            // Simply running a command again completes the upgrade.
            t.ok("a", &["restore", "--frozen"]);
            assert_eq!(version(&t.p("svm/catalog.sqlite")), current);
        }
    }
    t.approve("a", &["uninstall"]);
}

#[test]
fn damaged_data_is_reported_and_left_alone() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    t.ok("a", &["backup", t.p("bk").to_str().unwrap()]);
    // A missing and a changed object
    let digest = t.ok("a", &["info", "demo@v2"])["data"]["revision"]["digest"].as_str().unwrap().to_owned();
    fs::remove_dir_all(t.p("svm/objects").join(&digest)).unwrap();
    let d = t.ok("a", &["doctor"]);
    assert!(d["data"].to_string().contains("files are missing for demo@v2") && d["next"].is_string(), "{d}");
    let digest = t.ok("a", &["info", "demo@v1"])["data"]["revision"]["digest"].as_str().unwrap().to_owned();
    fs::write(t.p("svm/objects").join(&digest).join("SKILL.md"), "changed").unwrap();
    assert!(t.ok("a", &["doctor"])["data"].to_string().contains("1 corrupted"));
    t.err("a", &["render", "demo@v1"], 6);
    // A damaged catalog file is never replaced or repaired silently.
    fs::write(t.p("svm/catalog.sqlite"), "not a database, but long enough to be read as one".repeat(40)).unwrap();
    let before = snapshot(&t.p("svm"));
    for args in [["current"], ["doctor"], ["recover"]] {
        assert!(t.err("a", &args, 6)["next"].as_str().unwrap().contains("svm backup"));
    }
    assert_eq!(snapshot(&t.p("svm")), before);
    // The backup has every approved object, and reproduces the project from its two files.
    let mut c = t.cmd("a", &["doctor", "--json"]);
    c.env("SVM_HOME", t.p("bk"));
    assert!(out(c).1["data"].to_string().contains("0 corrupted"));
    for f in ["skills.toml", "skills.lock"] {
        fs::copy(t.p("a").join(f), t.p("b").join(f)).unwrap();
    }
    let bk = |args: &[&str]| {
        let mut c = t.cmd("b", &[args, &["--json"]].concat());
        c.env("SVM_HOME", t.p("bk"));
        out(c)
    };
    assert_eq!(bk(&["restore", "--frozen", "--offline"]).0, 0);
    let id = bk(&["plan"]).1["data"]["plan_id"].as_str().unwrap().to_owned();
    assert_eq!(bk(&["apply", "--plan", &id]).0, 0);
    let files = |p: &str| {
        let root = t.p(p);
        snapshot(&root).into_iter().map(|(f, b)| (f.strip_prefix(&root).unwrap().to_owned(), b)).collect::<BTreeMap<_, _>>()
    };
    assert_eq!(files("a"), files("b"));
}

#[test]
fn a_backup_is_complete_or_absent() {
    let t = T::new();
    t.two_versions();
    let to = t.p("bk");
    for n in 1..30 {
        let mut c = t.cmd("a", &["backup", to.to_str().unwrap(), "--json"]);
        c.env("SVM_FULL_AT", n.to_string());
        if out(c).0 == 0 {
            assert!(n > 2);
            let objects = |h: &str| snapshot(&t.p(h).join("objects")).into_values().collect::<Vec<_>>();
            assert_eq!(objects("svm"), objects("bk"));
            return;
        }
        assert!(!to.exists());
        assert!(!fs::read_dir(t.p("")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains("partial")));
    }
    panic!("the backup never completed");
}

/// One failed change can be followed to its recovery by its ID, and nothing private is kept on the way.
#[test]
fn diagnostics_trace_a_failure_without_private_content() {
    let t = T::new();
    let private = ["PROMPT-SECRET", "BODY-SECRET", "URL-SECRET", t.p("").to_str().unwrap().trim_end_matches('/').to_owned().leak()];
    let d = t.skill("demo", "demo", "BODY-SECRET one\n2\n3\n4\n5\n");
    t.approve("a", &["import", &d, "--label", "v1"]);
    t.skill("demo", "demo", "BODY-SECRET two\n2\n3\n4\n5\n");
    t.approve("a", &["import", &d, "--label", "v2"]);
    t.err("a", &["import", "https://example.org/x?token=URL-SECRET"], 2);
    t.init(&["a"]);
    t.ok("a", &["activity", "enable"]);
    t.ok("a", &["use", "demo@v1"]);
    t.draft("a", "demo", "--project", |s| s + "PROMPT-SECRET\n");
    t.approve("a", &["save", "demo", "--project"]);
    t.apply("a");
    let show = |id: &str| t.ok("a", &["diagnostics", "--operation", id])["data"]["diagnostics"].as_array().unwrap().clone();
    let all = || t.ok("a", &["diagnostics"])["data"]["diagnostics"].as_array().unwrap().clone();
    assert_eq!(all().len(), 0, "success leaves no trace here");
    let steps = |v: &[Value]| v.iter().map(|e| format!("{} {}", e["stage"].as_str().unwrap(), e["status"].as_str().unwrap())).collect::<Vec<_>>();

    // A crash: the pending change names its operation, before and after recovery.
    t.approve("a", &["use", "demo@v2"]);
    let plan = t.ok("a", &["plan"])["data"]["plan_id"].as_str().unwrap().to_owned();
    let mut op = String::new();
    for n in 1..30 {
        let mut c = t.cmd("a", &["apply", "--plan", &plan, "--json"]);
        c.env("SVM_FAULT_AT", n.to_string());
        out(c);
        if t.exported("a", "demo").is_none() {
            op = fs::read_dir(t.p("svm/transactions")).unwrap().flatten().next().unwrap().file_name().into_string().unwrap();
            break;
        }
        t.ok("a", &["recover"]);
    }
    assert!(t.ok("a", &["doctor"])["data"].to_string().contains(&op));
    // Something else is in the way, so the first recovery stops. The second one works.
    let f = t.p(&format!("a/{BASE}/skills/demo"));
    fs::create_dir_all(&f).unwrap();
    fs::write(f.join("SKILL.md"), "BODY-SECRET three").unwrap();
    assert_eq!(t.err("a", &["recover"], 8)["operation_id"], *op);
    fs::remove_dir_all(&f).unwrap();
    t.ok("a", &["recover"]);
    let v = show(&op);
    assert_eq!(steps(&v), ["plan reviewed", "change interrupted", "recovery stopped", "recovery restored"]);
    for e in &v {
        assert_eq!((e["operation"].as_str(), e["agent"].as_str(), e["version"].as_str()), (Some("skill.apply"), Some(AGENT), Some("v2")));
        assert_eq!((e["plan_id"].as_str(), e["verified"].as_bool()), (Some(&*plan), Some(e["status"] == "restored")));
    }
    // An ordinary failure is printed with its ID and is reversed in the same command.
    let mut c = t.cmd("a", &["apply", "--plan", &plan, "--json"]);
    c.env("SVM_FULL_AT", "2");
    let (code, e) = out(c);
    assert_eq!(code, 6, "{e}");
    assert_eq!(steps(&show(e["operation_id"].as_str().unwrap())), ["plan reviewed", "change failed", "recovery restored"]);
    // A refused plan is a failure without a recovery.
    t.ok("a", &["use", "demo@v1"]);
    let e = t.err("a", &["apply", "--plan", &plan], 5);
    let v = show(e["operation_id"].as_str().unwrap());
    assert_eq!((steps(&v), v[1]["error"].as_str()), (vec!["plan reviewed".to_owned(), "change failed".to_owned()], Some("conflict")));

    let (x, y) = (t.p("diag.json"), t.p("events.json"));
    t.ok("a", &["diagnostics", "--export", x.to_str().unwrap()]);
    t.ok("a", &["activity", "export", y.to_str().unwrap()]);
    for f in [x, y] {
        let text = fs::read_to_string(&f).unwrap();
        assert!(text.contains("demo"));
        for p in private {
            assert!(!text.contains(p), "{p} is in {}", f.display());
        }
    }
    // Clearing the optional history keeps the trace, and clearing the trace keeps recovery and rollback.
    let n = all().len();
    t.ok("a", &["activity", "clear"]);
    assert_eq!(all().len(), n);
    t.ok("a", &["diagnostics", "--clear"]);
    assert_eq!(all().len(), 0);
    t.ok("a", &["restore", "--frozen"]);
    t.ok("a", &["use", "demo@v2", "--no-project-edits"]);
    t.apply("a");
    t.approve("a", &["rollback"]);
}

#[test]
fn doctor_explains_schema_and_plugin_problems() {
    let t = T::new();
    t.ok("a", &["list"]);
    let profile = t.p("home").join(if AGENT == "claude" { ".claude" } else { ".codex" });
    let line = || t.ok("a", &["doctor", "--agent", AGENT])["data"].to_string();
    assert!(line().contains("plugin is not installed"));
    // As each client records an installed plugin.
    let dir = if AGENT == "claude" { t.p("home/x") } else { profile.join("plugins/cache/svm-local/svm/1.0.0") };
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(profile.join("plugins")).unwrap();
    let list = serde_json::json!({"version": 2, "plugins": {"svm@svm-local": [{"installPath": dir}]}});
    fs::write(profile.join("plugins/installed_plugins.json"), list.to_string()).unwrap();
    let server = |p: &str| fs::write(dir.join(".mcp.json"), serde_json::json!({"mcpServers": {"svm": {"command": p}}}).to_string()).unwrap();
    server("/nowhere/svm");
    assert!(line().contains("no longer exists"));
    server(env!("CARGO_BIN_EXE_svm"));
    assert!(line().contains("plugin is installed"));
    rusqlite::Connection::open(t.p("svm/catalog.sqlite")).unwrap().pragma_update(None, "user_version", 99).unwrap();
    assert!(t.err("a", &["doctor"], 7)["next"].as_str().unwrap().contains("svm version that last wrote"));
}

// ---- R05 remote sources, answered from saved responses without a socket

struct Saved(PathBuf);

impl Saved {
    fn new(t: &T) -> Saved {
        let d = t.p("responses");
        fs::create_dir(&d).unwrap();
        Saved(d)
    }
    fn set(&self, url: &str, head: Value, body: impl AsRef<[u8]>) {
        let name: String = <sha2::Sha256 as sha2::Digest>::digest(url).iter().map(|b| format!("{b:02x}")).collect();
        fs::write(self.0.join(name), [format!("{head}\n").as_bytes(), body.as_ref()].concat()).unwrap();
    }
    /// Publish a commit and point the main branch at it.
    fn commit(&self, sha: char, files: &[(&str, &str)]) {
        let (sha, ok) = (sha.to_string().repeat(40), serde_json::json!({"status": 200}));
        for r in ["main", &sha] {
            self.set(&format!("https://api.github.com/repos/ex/skills/commits/{r}"), ok.clone(), &sha);
        }
        self.set(&format!("https://codeload.github.com/ex/skills/tar.gz/{sha}"), ok, archive(&sha, files));
    }
    fn clear(&self) {
        for e in fs::read_dir(&self.0).unwrap().flatten() {
            fs::remove_file(e.path()).unwrap();
        }
    }
    fn run(&self, t: &T, cwd: &str, home: &str, args: &[&str]) -> (i32, Value) {
        let mut c = t.cmd(cwd, &[args, &["--json"]].concat());
        c.env("SVM_TEST_FIXTURES", &self.0).env("SVM_HOME", t.p(home));
        out(c)
    }
}

fn archive(sha: &str, files: &[(&str, &str)]) -> Vec<u8> {
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()));
    for (p, s) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(s.len() as u64);
        h.set_mode(0o644);
        b.append_data(&mut h, format!("skills-{sha}/{p}"), s.as_bytes()).unwrap();
    }
    b.into_inner().unwrap().finish().unwrap()
}

#[test]
fn github_import_update_decline_and_conflict() {
    let t = T::new();
    let w = Saved::new(&t);
    let run = |cwd: &str, home: &str, a: &[&str]| w.run(&t, cwd, home, a);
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
    w.clear();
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
    let w = Saved::new(&t);
    let run = |a: &[&str]| w.run(&t, "a", "svm", a);
    let url = |p: &str| format!("https://example.org{p}");
    let head = |status: u16, to: &str| serde_json::json!({"status": status, "location": to});
    w.set(&url("/review.md"), serde_json::json!({"status": 200, "type": "text/plain"}), "Check errors.");
    w.set(&url("/old"), head(302, "/review.md"), "");
    let a = ["import", &url("/old"), "--description", "Use for reviews."];
    let (c, v) = run(&a);
    assert_eq!(c, 4);
    let id = v["data"]["approve"].as_str().unwrap().to_owned();
    assert_eq!(run(&[&a[..], &["--approve", &id]].concat()).0, 0);
    let refused = |p: &str, code: i32, why: &str| {
        let (c, v) = run(&["import", &url(p), "--description", "d"]);
        assert!(c == code && v["message"].as_str().unwrap().contains(why), "{p}: {c} {v}");
    };
    w.set(&url("/html"), serde_json::json!({"status": 200, "type": "text/html"}), "<html>");
    refused("/html", 2, "web page");
    w.set(&url("/big"), head(200, ""), vec![b'a'; 1024 * 1024 + 10]);
    refused("/big", 2, "larger than");
    for (p, to, why) in [
        ("/inside", "https://169.254.169.254/latest", "not a public address"),
        ("/inside6", "https://[::1]/x", "not a public address"),
        ("/plain", "http://example.org/review.md", "only https"),
        ("/file", "file:///etc/passwd", "only https"),
        ("/signed", "https://example.org/x?token=abc", "access token"),
    ] {
        w.set(&url(p), head(302, to), "");
        refused(p, 2, why);
    }
    w.set(&url("/loop"), head(302, "/loop"), "");
    refused("/loop", 6, "too many redirects");
    w.set(&url("/down"), head(503, ""), "");
    refused("/down", 6, "status 503");
    refused("/none", 6, "status 404");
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

/// What the plugin says when it cannot answer, or when the answer has changed since it was observed.
#[test]
fn plugin_failures_are_explicit() {
    use std::os::unix::fs::PermissionsExt;
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    t.ok("a", &["use", "demo@v2"]);
    t.apply("a");
    let ask = || mcp(&t, &[("svm_status", serde_json::json!({"project_root": t.p("a")}))])[0].clone();
    // An observation counts only for the exact files it was made on.
    let db = rusqlite::Connection::open(t.p("svm/catalog.sqlite")).unwrap();
    db.execute("INSERT INTO observations SELECT project_id,adapter,name,digest,'Test client',1,'2026-01-01T00:00:00Z' FROM deployments", []).unwrap();
    let seen = |v: &Value| v["structuredContent"]["data"]["skills"][0]["agents"][0].clone();
    assert_eq!(seen(&ask())["observed"]["discovery"], "observed");
    assert_eq!(seen(&ask())["last_change"]["kind"], "apply");
    t.approve("a", &["rollback"]);
    let v = seen(&ask());
    assert_eq!((v["observed"]["discovery"].as_str(), v["observed"]["stale_observation_at"].is_string()), (Some("unverified"), true));
    // After an agent rollback the plugin reports both versions, and what the next apply does.
    assert_eq!((v["applied"]["version"].as_str(), v["pending"].as_str()), (Some("v1"), Some("apply v2")));
    assert_eq!(v["last_change"]["kind"], "rollback");
    assert_eq!(ask()["structuredContent"]["data"]["skills"][0]["selected"]["version"], "v2");
    // Access denied
    let file = t.p("svm/catalog.sqlite");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    let v = ask();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!((v["isError"].as_bool(), v["structuredContent"]["result"].as_str()), (Some(true), Some("io_failure")));
    // A catalog from an older or newer release is refused with a next step, and is not upgraded by a question.
    db.pragma_update(None, "user_version", 99).unwrap();
    assert_eq!(ask()["structuredContent"]["result"], "unsupported");
    downgrade(&t);
    let v = ask();
    assert_eq!((v["isError"].as_bool(), v["structuredContent"]["next"].as_str()), (Some(true), Some("svm list")));
    assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 3);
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

/// Two unrelated projects share a folder name; neither may see the other's history, before or after a move.
#[test]
fn activity_belongs_to_one_project() {
    let t = T::new();
    t.two_versions();
    let (a, b) = ("company-a/backend", "company-b/backend");
    for p in [a, b] {
        fs::create_dir_all(t.p(p)).unwrap();
    }
    t.init(&[a, b]);
    t.ok("a", &["activity", "enable"]);
    t.ok(a, &["use", "demo@v1"]);
    t.apply(a);
    for v in ["demo@v2", "demo@v1", "demo@v2"] {
        t.ok(b, &["use", v]);
    }
    // An event from before identities were recorded.
    let db = rusqlite::Connection::open(t.p("svm/catalog.sqlite")).unwrap();
    db.execute("INSERT INTO events(id,at,operation,skill,version,project,result,evidence) VALUES('old','2026-01-01T00:00:00Z','select','demo','v9','backend','success','')", []).unwrap();
    let ids = || -> BTreeMap<String, String> {
        let v = t.ok("a", &["projects"]);
        v["data"]["projects"].as_array().unwrap().iter().map(|p| (p["root"].as_str().unwrap().to_owned(), p["id"].as_str().unwrap().to_owned())).collect()
    };
    let versions = |v: &Value| v["events"].as_array().unwrap().iter().map(|e| e["version"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    // The same answer from the CLI by ID, the CLI by folder, and the plugin.
    let check = |p: &str, want: &[&str]| {
        let root = t.p(p);
        let root = root.to_str().unwrap();
        let id = ids()[root].clone();
        let by_id = t.ok("a", &["activity", "show", "--project", &id])["data"].clone();
        assert_eq!(versions(&by_id), want, "{p}");
        assert_eq!(t.ok("a", &["activity", "show", "--project", root])["data"], by_id);
        assert_eq!(mcp(&t, &[("svm_activity", serde_json::json!({"project_root": root}))])[0]["structuredContent"]["data"], by_id);
        by_id
    };
    let ev = check(a, &["v1", "v1"]);
    assert_eq!((ev["events"][0]["agent"].as_str(), ev["events"][1]["agent"].as_str()), (None, Some(AGENT)));
    check(b, &["v2", "v1", "v2"]);
    let v = t.err("a", &["activity", "show", "--project", "backend"], 3);
    assert_eq!(v["data"]["candidates"].as_array().unwrap().len(), 2);
    t.err("a", &["activity", "show", "--project", "nothing"], 3);
    assert_eq!(t.ok("a", &["activity", "show"])["data"]["events"].as_array().unwrap().len(), 6, "older events are kept");

    let old = t.p(a);
    fs::create_dir_all(t.p("moved")).unwrap();
    fs::rename(&old, t.p("moved/backend")).unwrap();
    t.ok("moved/backend", &["init", "--moved-from", old.to_str().unwrap()]);
    check("moved/backend", &["v1", "v1"]);
    check(b, &["v2", "v1", "v2"]);
    // A new project at the old path starts with no history, and its first apply is counted.
    fs::create_dir_all(&old).unwrap();
    t.init(&[a]);
    check(a, &[]);
    t.ok(a, &["use", "demo@v2"]);
    t.apply(a);
    check(a, &["v2", "v2"]);
    check("moved/backend", &["v1", "v1"]);

    // Turning history off and clearing it leaves deployment recovery intact.
    t.ok("moved/backend", &["use", "demo@v2"]);
    t.apply("moved/backend");
    t.ok("a", &["activity", "disable"]);
    t.ok("a", &["activity", "clear"]);
    t.approve("moved/backend", &["rollback"]);
    assert!(t.exported("moved/backend", "demo").unwrap().contains("line 9"));
    check("moved/backend", &[]);
}

/// An apply stopped at any point is counted once if it took effect, and not at all if it was reversed.
#[test]
fn an_interrupted_apply_is_counted_exactly() {
    let t = T::new();
    t.two_versions();
    t.init(&["a"]);
    t.ok("a", &["use", "demo@v1"]);
    t.apply("a");
    let (mut counted, mut reversed, mut completed) = (0, 0, 0);
    for n in 1..60 {
        let before = t.exported("a", "demo").unwrap();
        t.ok("a", &["use", if before.contains("line 9") { "demo@v2" } else { "demo@v1" }]);
        let id = t.ok("a", &["plan"])["data"]["plan_id"].as_str().unwrap().to_owned();
        t.ok("a", &["activity", "enable"]);
        let mut c = t.cmd("a", &["apply", "--plan", &id, "--json"]);
        c.env("SVM_FAULT_AT", n.to_string());
        let code = out(c).0;
        t.ok("a", &["recover"]);
        t.ok("a", &["activity", "disable"]);
        if t.exported("a", "demo").unwrap() == before {
            reversed += 1;
        } else {
            counted += 1;
            completed += usize::from(code == 99);
        }
        assert_eq!(t.ok("a", &["activity", "show"])["data"]["events"].as_array().unwrap().len(), counted, "point {n}");
        if code == 0 {
            assert!(reversed > 2 && completed > 2, "{reversed} reversed, {completed} completed by recovery");
            return;
        }
    }
    panic!("the apply never completed");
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
