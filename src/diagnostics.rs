//! What happened to operations that did not finish normally, so a failure can be followed through to its recovery.
//!
//! This is not a usage history. An operation that succeeds leaves nothing here, rows are limited in age and number,
//! and only identifiers, codes and times are kept: never messages, paths, addresses or skill text.
use crate::agent::Agent;
use crate::error::*;
use crate::store::*;
use rusqlite::params;
use serde_json::{json, Value};
use std::time::Duration;

pub const KEEP_DAYS: i64 = 30;
pub const KEEP_ROWS: i64 = 500;

#[derive(Default)]
pub struct Op {
    pub id: String,
    /// "skill.apply", "skill.rollback", "skill.uninstall" or "selection.write".
    pub operation: String,
    pub project_id: String,
    pub agent: Option<Agent>,
    pub plan_id: Option<String>,
    /// Skill and version.
    pub skills: Vec<(String, String)>,
    /// Outcome of the automatic recovery after a failure, when there was one.
    pub recovered: Option<&'static str>,
}

/// "completed" and "restored" were checked on disk. The other states only say that something was tried.
pub fn verified(status: &str) -> bool {
    ["completed", "restored"].contains(&status)
}

/// Best effort: a diagnostic that cannot be saved must not hide or change the real outcome.
pub fn note(s: &Store, op: &Op, stage: &str, status: &str, error: Option<Code>, took: Option<Duration>, at: Option<&str>) {
    let _ = (|| -> Res<()> {
        let at = at.map_or_else(|| s.now(), |a| Ok(a.to_owned()))?;
        let tx = s.db.unchecked_transaction()?;
        let one = [(None, None)];
        let skills: Vec<_> = op.skills.iter().map(|(a, v)| (Some(a), Some(v))).collect();
        for (skill, version) in if skills.is_empty() { &one[..] } else { &skills } {
            tx.execute(
                "INSERT INTO diagnostics(operation_id,at,operation,stage,project_id,agent,skill,version,plan_id,duration_ms,status,error)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![
                    op.id,
                    at,
                    op.operation,
                    stage,
                    op.project_id,
                    op.agent.map(Agent::key),
                    skill,
                    version,
                    op.plan_id,
                    took.map(|t| t.as_millis() as i64),
                    status,
                    error.map(Code::name)
                ],
            )?;
        }
        tx.execute(
            "DELETE FROM diagnostics WHERE at < strftime('%Y-%m-%dT%H:%M:%SZ','now',?1) OR id <= (SELECT MAX(id) FROM diagnostics) - ?2",
            params![format!("-{KEEP_DAYS} days"), KEEP_ROWS],
        )?;
        tx.commit()?;
        Ok(())
    })();
}

/// The review that came before an operation, once per operation.
pub fn note_plan(s: &Store, op: &Op) {
    let Some(plan) = &op.plan_id else { return };
    let known: bool = s.db.query_row("SELECT EXISTS(SELECT 1 FROM diagnostics WHERE operation_id=?1)", [&op.id], |r| r.get(0)).unwrap_or(true);
    let at: Option<String> = s.db.query_row("SELECT created FROM plans WHERE id=?1", [plan], |r| r.get(0)).ok();
    if let (false, Some(at)) = (known, at) {
        note(s, op, "plan", "reviewed", None, None, Some(&at));
    }
}

pub fn list(s: &Store, operation: Option<&str>) -> Res<Vec<Value>> {
    let mut q = s.db.prepare(
        "SELECT operation_id,at,operation,stage,project_id,agent,skill,version,plan_id,duration_ms,status,error FROM diagnostics
         WHERE ?1 IS NULL OR operation_id=?1 ORDER BY id",
    )?;
    let v = q
        .query_map([operation], |r| {
            let status: String = r.get(10)?;
            Ok(json!({"operation_id": r.get::<_, String>(0)?, "timestamp": r.get::<_, String>(1)?, "operation": r.get::<_, String>(2)?,
                "stage": r.get::<_, String>(3)?, "project_id": r.get::<_, String>(4)?, "agent": r.get::<_, Option<String>>(5)?,
                "skill_id": r.get::<_, Option<String>>(6)?, "version": r.get::<_, Option<String>>(7)?, "plan_id": r.get::<_, Option<String>>(8)?,
                "duration_ms": r.get::<_, Option<i64>>(9)?, "verified": verified(&status), "status": status, "error": r.get::<_, Option<String>>(11)?}))
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}
