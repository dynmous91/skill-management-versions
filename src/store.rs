//! Private catalog: SQLite metadata plus immutable, content-addressed objects.
use crate::error::*;
use crate::tree::{self, Tree};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Each entry upgrades the schema by one version. Never edit an entry that has been used.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE skills(id TEXT PRIMARY KEY, alias TEXT UNIQUE NOT NULL, upstream_name TEXT NOT NULL,
       title TEXT NOT NULL, category TEXT NOT NULL DEFAULT '', tags TEXT NOT NULL DEFAULT '[]',
       source_kind TEXT NOT NULL, locator TEXT NOT NULL, subpath TEXT NOT NULL DEFAULT '', created TEXT NOT NULL);
     CREATE TABLE revisions(id TEXT PRIMARY KEY, skill_id TEXT NOT NULL REFERENCES skills(id), seq INTEGER NOT NULL,
       label TEXT, label_kind TEXT, commit_sha TEXT, requested_ref TEXT, digest TEXT NOT NULL,
       origin TEXT NOT NULL, created TEXT NOT NULL, UNIQUE(skill_id, seq));
     CREATE TABLE edits(digest TEXT PRIMARY KEY, skill_id TEXT NOT NULL REFERENCES skills(id), scope TEXT NOT NULL,
       project_id TEXT, base TEXT NOT NULL, result TEXT NOT NULL, parent TEXT, created TEXT NOT NULL);
     CREATE TABLE user_heads(skill_id TEXT NOT NULL, base TEXT NOT NULL, edit TEXT NOT NULL, seq INTEGER NOT NULL,
       PRIMARY KEY(skill_id, base));
     CREATE TABLE defaults(skill_id TEXT PRIMARY KEY, revision_id TEXT NOT NULL);
     CREATE TABLE projects(id TEXT PRIMARY KEY, root TEXT UNIQUE NOT NULL, alias TEXT NOT NULL);
     CREATE TABLE drafts(id TEXT PRIMARY KEY, skill_id TEXT NOT NULL, scope TEXT NOT NULL, project_id TEXT,
       revision_id TEXT NOT NULL, user_edit TEXT, conflict INTEGER NOT NULL, created TEXT NOT NULL);
     CREATE TABLE plans(id TEXT PRIMARY KEY, project_id TEXT NOT NULL, options TEXT NOT NULL, created TEXT NOT NULL,
       generation INTEGER);
     CREATE TABLE deployments(project_id TEXT NOT NULL, adapter TEXT NOT NULL, name TEXT NOT NULL, digest TEXT NOT NULL,
       alias TEXT NOT NULL, version TEXT NOT NULL, generation INTEGER NOT NULL, PRIMARY KEY(project_id, adapter, name));
     CREATE TABLE generations(project_id TEXT NOT NULL, n INTEGER NOT NULL, kind TEXT NOT NULL, manifest TEXT NOT NULL,
       lock TEXT NOT NULL, plan_id TEXT NOT NULL, created TEXT NOT NULL, PRIMARY KEY(project_id, n));
     CREATE TABLE selection_history(id INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT NOT NULL,
       manifest TEXT NOT NULL, lock TEXT NOT NULL, created TEXT NOT NULL);",
    "CREATE TABLE events(id TEXT PRIMARY KEY, at TEXT NOT NULL, operation TEXT NOT NULL, skill TEXT, version TEXT,
       project TEXT, result TEXT NOT NULL, evidence TEXT NOT NULL);
     CREATE TABLE observations(project_id TEXT NOT NULL, name TEXT NOT NULL, digest TEXT NOT NULL, client TEXT NOT NULL,
       copies INTEGER NOT NULL, at TEXT NOT NULL, PRIMARY KEY(project_id, name));",
    // Several agents per project. Everything recorded earlier was written for Codex.
    "ALTER TABLE generations ADD COLUMN adapter TEXT NOT NULL DEFAULT 'codex-1';
     DROP TABLE observations;
     CREATE TABLE observations(project_id TEXT NOT NULL, adapter TEXT NOT NULL, name TEXT NOT NULL, digest TEXT NOT NULL,
       client TEXT NOT NULL, copies INTEGER NOT NULL, at TEXT NOT NULL, PRIMARY KEY(project_id, adapter, name));",
    // Activity belongs to a project, not to a folder name. Older events are attributed only when the generation they
    // describe is still on record for that project, with the same kind and time. The rest stay without an owner.
    "ALTER TABLE events ADD COLUMN project_id TEXT;
     ALTER TABLE events ADD COLUMN agent TEXT;
     CREATE INDEX events_by_project ON events(project_id, at);
     UPDATE events SET (project_id, agent) = (
       SELECT g.project_id, CASE g.adapter WHEN 'codex-1' THEN 'codex' WHEN 'claude-1' THEN 'claude' END
       FROM generations g JOIN projects p ON p.id = g.project_id
       WHERE events.id = g.project_id || '-' || g.n || '-' || substr(events.id, length(g.project_id || '-' || g.n) + 2)
         AND g.kind = events.operation AND abs(strftime('%s', events.at) - strftime('%s', g.created)) <= 5);",
    "CREATE TABLE diagnostics(id INTEGER PRIMARY KEY AUTOINCREMENT, operation_id TEXT NOT NULL, at TEXT NOT NULL,
       operation TEXT NOT NULL, stage TEXT NOT NULL, project_id TEXT NOT NULL, agent TEXT, skill TEXT, version TEXT,
       plan_id TEXT, duration_ms INTEGER, status TEXT NOT NULL, error TEXT);
     CREATE INDEX diagnostics_by_operation ON diagnostics(operation_id);",
];

/// Copy a catalog and make sure the copy opens before giving it its final name.
pub fn copy_db(db: &Connection, to: &Path) -> Res<()> {
    let tmp = to.with_extension("partial");
    let r = (|| -> Res<()> {
        crate::fault::space()?;
        db.execute("VACUUM INTO ?1", [tmp.to_string_lossy()])?;
        let version = |c: &Connection| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
        let copy = Connection::open_with_flags(&tmp, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let check: String = copy.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if check != "ok" || version(&copy)? != version(db)? {
            return Err(fail(Code::Io, "the copy of the catalog failed verification"));
        }
        fs::File::open(&tmp)?.sync_all()?;
        Ok(fs::rename(&tmp, to)?)
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

/// One optional activity record.
pub struct Event<'a> {
    /// Derived from the operation where possible, so one action is counted once.
    pub id: String,
    pub op: &'a str,
    pub skill: &'a str,
    pub version: &'a str,
    pub project_id: &'a str,
    /// Folder name, for display only. Different projects can share it.
    pub project: &'a str,
    pub agent: Option<crate::agent::Agent>,
    pub evidence: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub id: String,
    pub alias: String,
    pub upstream_name: String,
    pub title: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source_kind: String,
    pub locator: String,
    pub subpath: String,
}

impl Skill {
    /// Origin that is safe to put in shared files: local paths stay private.
    pub fn portable_source(&self) -> String {
        match self.source_kind.as_str() {
            "github" => format!("github:{}", self.locator),
            "https" => self.locator.clone(),
            _ => "local".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Revision {
    pub id: String,
    pub skill_id: String,
    pub seq: i64,
    pub label: Option<String>,
    /// "publisher" when declared by the package or its tag, "user" when supplied at import.
    pub label_kind: Option<String>,
    pub commit: Option<String>,
    pub requested_ref: Option<String>,
    pub digest: String,
    pub origin: Value,
    pub created: String,
}

impl Revision {
    pub fn version(&self) -> String {
        self.label.clone().unwrap_or_else(|| format!("r{}", self.seq))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edit {
    pub digest: String,
    pub skill_id: String,
    pub scope: String,
    pub project_id: Option<String>,
    pub base: String,
    pub result: String,
    pub parent: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Draft {
    pub id: String,
    pub skill_id: String,
    pub scope: String,
    pub project_id: Option<String>,
    pub revision_id: String,
    pub user_edit: Option<String>,
    pub conflict: bool,
}

pub struct Store {
    pub home: PathBuf,
    pub db: Connection,
}

pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", &Uuid::new_v4().simple().to_string()[..12])
}

const SKILL: &str = "id,alias,upstream_name,title,category,tags,source_kind,locator,subpath";
const REV: &str = "id,skill_id,seq,label,label_kind,commit_sha,requested_ref,digest,origin,created";
const EDIT: &str = "digest,skill_id,scope,project_id,base,result,parent";

fn skill_row(r: &Row) -> rusqlite::Result<Skill> {
    Ok(Skill {
        id: r.get(0)?,
        alias: r.get(1)?,
        upstream_name: r.get(2)?,
        title: r.get(3)?,
        category: r.get(4)?,
        tags: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
        source_kind: r.get(6)?,
        locator: r.get(7)?,
        subpath: r.get(8)?,
    })
}
fn rev_row(r: &Row) -> rusqlite::Result<Revision> {
    Ok(Revision {
        id: r.get(0)?,
        skill_id: r.get(1)?,
        seq: r.get(2)?,
        label: r.get(3)?,
        label_kind: r.get(4)?,
        commit: r.get(5)?,
        requested_ref: r.get(6)?,
        digest: r.get(7)?,
        origin: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
        created: r.get(9)?,
    })
}
fn edit_row(r: &Row) -> rusqlite::Result<Edit> {
    Ok(Edit { digest: r.get(0)?, skill_id: r.get(1)?, scope: r.get(2)?, project_id: r.get(3)?, base: r.get(4)?, result: r.get(5)?, parent: r.get(6)? })
}
fn draft_row(r: &Row) -> rusqlite::Result<Draft> {
    Ok(Draft { id: r.get(0)?, skill_id: r.get(1)?, scope: r.get(2)?, project_id: r.get(3)?, revision_id: r.get(4)?, user_edit: r.get(5)?, conflict: r.get(6)? })
}

impl Store {
    pub fn open(home: &Path) -> Res<Store> {
        use std::os::unix::fs::PermissionsExt;
        if !home.exists() {
            fs::create_dir_all(home)?;
            fs::set_permissions(home, fs::Permissions::from_mode(0o700))?;
        }
        let home = home.canonicalize()?;
        for d in ["objects", "work", "transactions", "backups", "locks"] {
            fs::create_dir_all(home.join(d))?;
        }
        let path = home.join("catalog.sqlite");
        let mut db = Connection::open(&path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let v: usize = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        Self::check_version(v)?;
        if v < MIGRATIONS.len() {
            if v > 0 {
                let to = home.join("backups").join(format!("catalog-schema{v}-{}.sqlite", Uuid::new_v4().simple()));
                copy_db(&db, &to)?;
                crate::fault::point();
            }
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            // Another process may have migrated while this one waited for the write lock.
            let v: usize = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            for m in MIGRATIONS.iter().skip(v) {
                crate::fault::space()?;
                tx.execute_batch(m)?;
                crate::fault::point();
            }
            tx.pragma_update(None, "user_version", MIGRATIONS.len())?;
            tx.commit()?;
        }
        db.execute_batch("PRAGMA foreign_keys=ON")?;
        Ok(Store { home, db })
    }

    /// Open without any ability to write. Used by the agent-facing server.
    pub fn open_read_only(home: &Path) -> Res<Store> {
        let path = home.join("catalog.sqlite");
        if !path.is_file() {
            return Err(fail(Code::Unresolved, "no SVM catalog exists yet").hint("svm init"));
        }
        let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let v: usize = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        Self::check_version(v)?;
        if v < MIGRATIONS.len() {
            return Err(fail(Code::Unsupported, "catalog needs an upgrade").hint("svm list"));
        }
        Ok(Store { home: home.canonicalize()?, db })
    }

    fn check_version(v: usize) -> Res<()> {
        if v > MIGRATIONS.len() {
            return Err(
                fail(Code::Unsupported, format!("catalog schema {v} is newer than this svm supports")).hint("use the svm version that last wrote this catalog")
            );
        }
        Ok(())
    }

    pub fn now(&self) -> Res<String> {
        Ok(self.db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')", [], |r| r.get(0))?)
    }

    // ---- objects

    fn object(&self, d: &str) -> PathBuf {
        self.home.join("objects").join(d)
    }

    pub fn put(&self, t: &Tree) -> Res<String> {
        let d = tree::digest(t);
        let to = self.object(&d);
        if to.exists() {
            self.get(&d)?;
            return Ok(d);
        }
        let tmp = self.home.join("objects").join(format!(".tmp-{}", Uuid::new_v4().simple()));
        let r = tree::write_dir(&tmp, t).and_then(|_| match fs::rename(&tmp, &to) {
            Err(_) if to.exists() => Ok(()), // another process stored the same bytes first
            r => Ok(r?),
        });
        let _ = fs::remove_dir_all(&tmp);
        r?;
        Ok(d)
    }

    pub fn get(&self, d: &str) -> Res<Tree> {
        if !tree::is_digest(d) {
            return Err(fail(Code::Invalid, "malformed digest"));
        }
        let p = self.object(d);
        if !p.is_dir() {
            return Err(fail(Code::Unresolved, format!("missing input {}", tree::short(d)))
                .data(json!({"missing": d}))
                .hint("svm restore --fetch, or import a bundle that contains it"));
        }
        let t = tree::read_dir(&p)?.tree;
        if tree::digest(&t) != d {
            return Err(fail(Code::Io, format!("stored object {} is corrupted", tree::short(d)))
                .hint("restore the catalog from a backup, or remove that object and import it again"));
        }
        Ok(t)
    }

    // ---- skills and revisions

    pub fn skills(&self) -> Res<Vec<Skill>> {
        let mut q = self.db.prepare(&format!("SELECT {SKILL} FROM skills ORDER BY alias"))?;
        let v = q.query_map([], skill_row)?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    pub fn skill_by_id(&self, id: &str) -> Res<Skill> {
        Ok(self.db.query_row(&format!("SELECT {SKILL} FROM skills WHERE id=?1"), [id], skill_row)?)
    }

    /// Look up by alias, then ID, then an unambiguous upstream name or title.
    pub fn skill(&self, key: &str) -> Res<Skill> {
        let all = self.skills()?;
        if let Some(s) = all.iter().find(|s| s.alias == key || s.id == key) {
            return Ok(s.clone());
        }
        let m: Vec<_> = all.iter().filter(|s| s.upstream_name == key || s.title.eq_ignore_ascii_case(key)).collect();
        match m.as_slice() {
            [s] => Ok((*s).clone()),
            [] => Err(fail(Code::Unresolved, format!("no skill named \"{}\"", tree::clean(key))).hint("svm list")),
            many => {
                let l: Vec<_> = many.iter().map(|s| format!("  {}  {}  {}", s.alias, s.id, s.portable_source())).collect();
                Err(fail(Code::Unresolved, format!("\"{}\" matches several skills:\n{}", tree::clean(key), l.join("\n")))
                    .hint("use the alias in the first column"))
            }
        }
    }

    pub fn add_skill(&self, s: &Skill) -> Res<()> {
        let now = self.now()?;
        self.db.execute(
            "INSERT INTO skills VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![s.id, s.alias, s.upstream_name, s.title, s.category, serde_json::to_string(&s.tags)?, s.source_kind, s.locator, s.subpath, now],
        )?;
        Ok(())
    }

    pub fn revisions(&self, skill_id: &str) -> Res<Vec<Revision>> {
        let mut q = self.db.prepare_cached(&format!("SELECT {REV} FROM revisions WHERE skill_id=?1 ORDER BY seq"))?;
        let v = q.query_map([skill_id], rev_row)?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    pub fn revision_by_id(&self, id: &str) -> Res<Revision> {
        Ok(self.db.query_row(&format!("SELECT {REV} FROM revisions WHERE id=?1"), [id], rev_row)?)
    }

    pub fn is_approved_base(&self, digest: &str) -> Res<bool> {
        Ok(self.db.query_row("SELECT EXISTS(SELECT 1 FROM revisions WHERE digest=?1)", [digest], |r| r.get(0))?)
    }

    pub fn revision(&self, s: &Skill, version: Option<&str>) -> Res<Revision> {
        let all = self.revisions(&s.id)?;
        let hint = format!("svm versions {}", s.alias);
        let Some(v) = version else {
            return match all.as_slice() {
                [one] => Ok(one.clone()),
                [] => Err(fail(Code::Unresolved, format!("{} has no saved revision", s.alias))),
                _ => Err(fail(Code::Unresolved, format!("{} has several revisions; name one as {}@<version>", s.alias, s.alias)).hint(hint)),
            };
        };
        if let Some(r) = all.iter().find(|r| r.label.as_deref() == Some(v)) {
            return Ok(r.clone());
        }
        if let Some(r) = all.iter().find(|r| format!("r{}", r.seq) == v || r.id == v) {
            return Ok(r.clone());
        }
        let m: Vec<_> = all.iter().filter(|r| v.len() >= 7 && (r.digest.starts_with(v) || r.commit.as_ref().is_some_and(|c| c.starts_with(v)))).collect();
        match m.as_slice() {
            [r] => Ok((*r).clone()),
            [] => Err(fail(Code::Unresolved, format!("{} has no revision \"{}\"", s.alias, tree::clean(v))).hint(hint)),
            _ => Err(fail(Code::Unresolved, format!("\"{}\" matches several revisions", tree::clean(v))).hint(hint)),
        }
    }

    /// Save an approved revision. Returns it and whether it is new.
    #[allow(clippy::too_many_arguments)]
    pub fn add_revision(
        &self,
        s: &Skill,
        t: &Tree,
        label: Option<(&str, &str)>,
        commit: Option<&str>,
        rref: Option<&str>,
        origin: &Value,
    ) -> Res<(Revision, bool)> {
        let d = tree::digest(t);
        let all = self.revisions(&s.id)?;
        if let Some((l, _)) = label {
            if let Some(r) = all.iter().find(|r| r.label.as_deref() == Some(l)) {
                if r.digest != d {
                    return Err(fail(Code::Conflict, format!("{}@{l} already exists with different content", s.alias))
                        .hint("history was not changed; import with --label <another-label>"));
                }
                return Ok((r.clone(), false));
            }
        }
        // Without a new label, the same bytes from the same commit are the same revision.
        if label.is_none() {
            if let Some(r) = all.iter().find(|r| r.digest == d && (commit.is_none() || r.commit.as_deref() == commit)) {
                return Ok((r.clone(), false));
            }
        }
        self.put(t)?;
        let r = Revision {
            id: new_id("rv"),
            skill_id: s.id.clone(),
            seq: all.last().map_or(1, |r| r.seq + 1),
            label: label.map(|l| l.0.to_owned()),
            label_kind: label.map(|l| l.1.to_owned()),
            commit: commit.map(str::to_owned),
            requested_ref: rref.map(str::to_owned),
            digest: d,
            origin: origin.clone(),
            created: self.now()?,
        };
        self.db.execute(
            "INSERT INTO revisions VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![r.id, r.skill_id, r.seq, r.label, r.label_kind, r.commit, r.requested_ref, r.digest, r.origin.to_string(), r.created],
        )?;
        Ok((r, true))
    }

    pub fn default_for(&self, skill_id: &str) -> Res<Option<Revision>> {
        let id: Option<String> = self.db.query_row("SELECT revision_id FROM defaults WHERE skill_id=?1", [skill_id], |r| r.get(0)).optional()?;
        id.map(|i| self.revision_by_id(&i)).transpose()
    }

    // ---- edits

    pub fn edit(&self, d: &str) -> Res<Option<Edit>> {
        Ok(self.db.query_row(&format!("SELECT {EDIT} FROM edits WHERE digest=?1"), [d], edit_row).optional()?)
    }

    pub fn add_edit(&self, e: &Edit) -> Res<()> {
        let now = self.now()?;
        self.db.execute(
            "INSERT OR IGNORE INTO edits VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![e.digest, e.skill_id, e.scope, e.project_id, e.base, e.result, e.parent, now],
        )?;
        Ok(())
    }

    pub fn user_head(&self, skill_id: &str, base: &str) -> Res<Option<Edit>> {
        let d: Option<String> = self.db.query_row("SELECT edit FROM user_heads WHERE skill_id=?1 AND base=?2", [skill_id, base], |r| r.get(0)).optional()?;
        d.map_or(Ok(None), |d| self.edit(&d))
    }

    pub fn latest_user_head(&self, skill_id: &str) -> Res<Option<Edit>> {
        let d: Option<String> =
            self.db.query_row("SELECT edit FROM user_heads WHERE skill_id=?1 ORDER BY seq DESC LIMIT 1", [skill_id], |r| r.get(0)).optional()?;
        d.map_or(Ok(None), |d| self.edit(&d))
    }

    pub fn set_user_head(&self, e: &Edit) -> Res<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO user_heads VALUES(?1,?2,?3,(SELECT COALESCE(MAX(seq),0)+1 FROM user_heads))",
            params![e.skill_id, e.base, e.digest],
        )?;
        Ok(())
    }

    /// Latest edit this project made on exactly these base bytes.
    pub fn project_edit_on(&self, skill_id: &str, project_id: &str, base: &str) -> Res<Option<Edit>> {
        Ok(self
            .db
            .query_row(
                &format!("SELECT {EDIT} FROM edits WHERE skill_id=?1 AND project_id=?2 AND base=?3 AND scope='project' ORDER BY rowid DESC LIMIT 1"),
                [skill_id, project_id, base],
                edit_row,
            )
            .optional()?)
    }

    // ---- drafts

    pub fn draft(&self, skill_id: &str, scope: &str, project_id: Option<&str>) -> Res<Option<Draft>> {
        Ok(self
            .db
            .query_row(
                "SELECT id,skill_id,scope,project_id,revision_id,user_edit,conflict FROM drafts WHERE skill_id=?1 AND scope=?2 AND project_id IS ?3",
                params![skill_id, scope, project_id],
                draft_row,
            )
            .optional()?)
    }

    pub fn add_draft(&self, d: &Draft) -> Res<()> {
        let now = self.now()?;
        self.db.execute(
            "INSERT INTO drafts VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![d.id, d.skill_id, d.scope, d.project_id, d.revision_id, d.user_edit, d.conflict, now],
        )?;
        Ok(())
    }

    pub fn remove_draft(&self, id: &str) -> Res<()> {
        self.db.execute("DELETE FROM drafts WHERE id=?1", [id])?;
        let p = self.work(id);
        if p.exists() {
            fs::remove_dir_all(p)?;
        }
        Ok(())
    }

    pub fn work(&self, id: &str) -> PathBuf {
        self.home.join("work").join(id)
    }

    // ---- settings and optional activity

    pub fn config(&self) -> Res<Value> {
        let p = self.home.join("config.toml");
        if !p.exists() {
            return Ok(json!({}));
        }
        toml::from_str(&fs::read_to_string(&p)?).map_err(|e| fail(Code::Invalid, format!("config.toml: {}", e.message())))
    }

    pub fn set_config(&self, key: &str, v: Value) -> Res<()> {
        let mut c = self.config()?;
        c[key] = v;
        tree::write_atomic(&self.home.join("config.toml"), toml::to_string(&c).unwrap().as_bytes())
    }

    pub fn recording(&self) -> bool {
        self.config().ok().and_then(|c| c["activity"].as_bool()).unwrap_or(false)
    }

    pub fn record(&self, e: &Event) -> Res<()> {
        if self.recording() {
            let now = self.now()?;
            self.db.execute(
                "INSERT OR IGNORE INTO events(id,at,operation,skill,version,project,result,evidence,project_id,agent) VALUES(?1,?2,?3,?4,?5,?6,'success',?7,?8,?9)",
                params![e.id, now, e.op, e.skill, e.version, e.project, e.evidence, e.project_id, e.agent.map(|a| a.key())],
            )?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn create_at_version(home: &Path, v: usize) {
        fs::create_dir_all(home).unwrap();
        let db = Connection::open(home.join("catalog.sqlite")).unwrap();
        for m in &MIGRATIONS[..v] {
            db.execute_batch(m).unwrap();
        }
        db.pragma_update(None, "user_version", v).unwrap();
        db.execute("INSERT INTO skills VALUES('sk_1','a','a','A','','[]','local','/x','','t')", []).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_the_previous_schema_and_keeps_a_backup() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("h");
        Store::create_at_version(&home, 2);
        Connection::open(home.join("catalog.sqlite")).unwrap().execute("INSERT INTO generations VALUES('p',1,'apply','','','','')", []).unwrap();
        assert!(Store::open_read_only(&home).is_err());
        let s = Store::open(&home).unwrap();
        assert_eq!(s.skill("a").unwrap().id, "sk_1");
        let a: String = s.db.query_row("SELECT adapter FROM generations", [], |r| r.get(0)).unwrap();
        assert_eq!(a, "codex-1");
        assert_eq!(fs::read_dir(home.join("backups")).unwrap().count(), 1);
        assert!(Store::open_read_only(&home).is_ok());
    }

    #[test]
    fn older_events_get_an_owner_only_when_it_is_provable() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("h");
        Store::create_at_version(&home, 3);
        let (a, b) = ("pj_aaaaaaaaaaaaaaaa", "pj_bbbbbbbbbbbbbbbb");
        let db = Connection::open(home.join("catalog.sqlite")).unwrap();
        db.execute_batch(&format!(
            "INSERT INTO projects VALUES('{a}','/x/backend','backend');
             INSERT INTO generations VALUES('{a}',1,'apply','','','','2026-01-01T00:00:00Z','claude-1');
             INSERT INTO generations VALUES('{a}',2,'apply','','','','2026-01-02T00:00:00Z','codex-1');
             INSERT INTO generations VALUES('{b}',1,'apply','','','','2026-01-01T00:00:00Z','codex-1');
             INSERT INTO events VALUES('{a}-1-demo','2026-01-01T00:00:01Z','apply','demo','v1','backend','success','');
             INSERT INTO events VALUES('{a}-2-demo','2025-06-01T00:00:00Z','apply','demo','v1','backend','success','');
             INSERT INTO events VALUES('{b}-1-demo','2026-01-01T00:00:00Z','apply','demo','v1','backend','success','');
             INSERT INTO events VALUES('ev_1','2026-01-01T00:00:00Z','select','demo','v1','backend','success','');"
        ))
        .unwrap();
        drop(db);
        let s = Store::open(&home).unwrap();
        let rows: Vec<(String, Option<String>, Option<String>)> =
            s.db.prepare("SELECT id,project_id,agent FROM events ORDER BY rowid")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
        // Kept in full; a reused path, an unregistered project and a bare selection prove nothing.
        assert_eq!(rows.len(), 4);
        assert_eq!((rows[0].1.as_deref(), rows[0].2.as_deref()), (Some(a), Some("claude")));
        assert!(rows[1..].iter().all(|r| r.1.is_none() && r.2.is_none()), "{rows:?}");
    }

    #[test]
    fn refuses_a_newer_schema() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        s.db.pragma_update(None, "user_version", 99).unwrap();
        drop(s);
        assert_eq!(Store::open(d.path()).err().unwrap().code, Code::Unsupported);
    }

    #[test]
    fn detects_a_corrupted_object() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        let id = s.put(&Tree::from([("SKILL.md".into(), b"x".to_vec())])).unwrap();
        fs::write(s.home.join("objects").join(&id).join("SKILL.md"), "y").unwrap();
        assert_eq!(s.get(&id).unwrap_err().code, Code::Io);
    }
}
