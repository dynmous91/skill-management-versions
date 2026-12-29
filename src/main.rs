mod agent;
mod bundle;
mod commands;
mod deploy;
mod diagnostics;
mod error;
mod fault;
mod import;
mod mcp;
mod observe;
mod plugin;
mod project;
mod remote;
mod resolve;
mod skill;
mod status;
mod store;
mod tree;

use clap::{Args, Parser, Subcommand};
use error::*;
use serde_json::{json, Value};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use store::*;

pub struct Ctx {
    pub store: Store,
    pub json: bool,
    pub interactive: bool,
}

impl Ctx {
    /// Ask for a decision bound to exact content. `given` is a digest the reviewer already approved.
    pub fn approve(&self, preview: &str, digest: &str, given: &Option<String>, what: &str) -> Res<()> {
        let id = &digest[..16];
        if let Some(g) = given {
            if g.len() >= 12 && digest.starts_with(g.as_str()) {
                return Ok(());
            }
            return Err(fail(Code::Conflict, format!("the reviewed content was {}, but this is {id}; nothing was changed", tree::clean(g)))
                .preview(preview)
                .hint("review the content above and approve it again"));
        }
        if self.interactive {
            print!("{preview}\n{what}? [{id}] y/N ");
            std::io::stdout().flush()?;
            let mut a = String::new();
            std::io::stdin().read_line(&mut a)?;
            if ["y", "yes"].contains(&a.trim().to_lowercase().as_str()) {
                return Ok(());
            }
            return Err(fail(Code::ReviewRequired, "cancelled; nothing was changed"));
        }
        Err(fail(Code::ReviewRequired, format!("review needed to {what}"))
            .preview(preview)
            .data(json!({"approve": id, "preview": preview}))
            .hint(format!("repeat the command with --approve {id}")))
    }
}

pub fn rev_json(r: &Revision) -> Value {
    json!({"version": r.version(), "local_revision": format!("r{}", r.seq), "label": r.label, "label_source": r.label_kind,
        "commit": r.commit, "ref": r.requested_ref, "digest": r.digest, "created": r.created, "id": r.id})
}

#[derive(Default)]
pub struct Out {
    pub text: String,
    pub data: Value,
    pub warnings: Vec<String>,
    pub next: Option<String>,
    pub project: Option<Value>,
}

/// Local version manager for agent skills.
#[derive(Parser)]
#[command(name = "svm", version, about)]
pub struct Cli {
    /// Print one JSON result instead of text
    #[arg(long, global = true)]
    json: bool,
    /// Project folder (default: the nearest folder with skills.toml in this repository)
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Args, Clone, Default)]
pub struct Approve {
    /// Approve exactly the content with this digest, as printed by the preview
    #[arg(long, value_name = "DIGEST")]
    pub approve: Option<String>,
}

#[derive(Args, Clone)]
#[group(required = true, multiple = false)]
pub struct Scope {
    /// Your own edit, used in every project that selects this version
    #[arg(long)]
    pub user: bool,
    /// An edit for the current project only
    #[arg(long)]
    pub project: bool,
}

#[derive(Args, Clone, Default)]
pub struct ImportArgs {
    /// Local file or folder, github:<owner>/<repo>, or https:// text address
    pub source: Option<String>,
    /// Read text from standard input
    #[arg(long)]
    pub stdin: bool,
    /// Folder inside the repository
    #[arg(long)]
    pub path: Option<String>,
    /// Branch, tag or commit
    #[arg(long = "ref")]
    pub rref: Option<String>,
    /// Name for a plain note
    #[arg(long)]
    pub name: Option<String>,
    /// Description for a plain note: what it does and when to use it
    #[arg(long)]
    pub description: Option<String>,
    /// Local name in your catalog (default: the skill's name)
    #[arg(long)]
    pub alias: Option<String>,
    /// Add as another version of a cataloged skill
    #[arg(long, value_name = "SKILL")]
    pub into: Option<String>,
    /// Version label to record
    #[arg(long)]
    pub label: Option<String>,
    /// Save a derivative without scripts, tool requests and unsupported files
    #[arg(long)]
    pub instructions_only: bool,
    #[command(flatten)]
    pub ok: Approve,
}

#[derive(Args, Clone)]
pub struct UseArgs {
    /// <skill>@<version>
    pub skill: String,
    /// Select in the current project (the default)
    #[arg(long)]
    pub project: bool,
    /// Folder and skill name to export
    #[arg(long = "as", value_name = "NAME")]
    pub export_name: Option<String>,
    /// Leave out your personal edit
    #[arg(long)]
    pub no_user_edits: bool,
    /// Leave out this project's edit
    #[arg(long)]
    pub no_project_edits: bool,
    #[command(flatten)]
    pub ok: Approve,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Create a skill from text you type or a file
    Create {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// File with the instructions (default: read standard input)
        #[arg(long)]
        body: Option<PathBuf>,
        /// Ask for each value
        #[arg(long)]
        interactive: bool,
        #[command(flatten)]
        ok: Approve,
    },
    /// Review and save a skill from a file, folder, repository or address
    Import(ImportArgs),
    /// List skills in a folder or where an agent looks, without importing
    Scan {
        /// codex, claude or a folder
        #[arg(long)]
        from: String,
    },
    /// List cataloged skills
    List {
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        /// Match alias, name, title, category or tag
        #[arg(long)]
        search: Option<String>,
    },
    /// Show one skill, its origin and file list
    Info { skill: String },
    /// Change title, category or tags; never changes instructions
    Label {
        skill: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        category: Option<String>,
        /// Comma separated
        #[arg(long)]
        tags: Option<String>,
    },
    /// List saved versions of a skill
    Versions { skill: String },
    /// Compare two versions, or show drafts, edits or upstream changes
    Diff {
        skill: String,
        /// Second <version> to compare with
        other: Option<String>,
        /// Source compared with the final instructions here
        #[arg(long, conflicts_with_all = ["draft", "upstream"])]
        effective: bool,
        /// Unsaved draft changes
        #[arg(long, conflicts_with = "upstream")]
        draft: bool,
        /// Saved source compared with the latest upstream
        #[arg(long)]
        upstream: bool,
    },
    /// Set the default version for projects that have not chosen one
    Global {
        skill: String,
        #[arg(long)]
        unset: bool,
    },
    /// Start managing skills in a project folder
    Init {
        /// Folder this project was moved from, to keep ownership of its exports
        #[arg(long, value_name = "OLD_DIR")]
        moved_from: Option<PathBuf>,
    },
    /// Select a version for this project
    Use(UseArgs),
    /// Turn a skill on in this project
    Enable {
        skill: String,
        #[arg(long)]
        project: bool,
    },
    /// Turn a skill off in this project
    Disable {
        skill: String,
        #[arg(long)]
        project: bool,
    },
    /// Show what is selected, applied and pending
    Current {
        skill: Option<String>,
        #[arg(long)]
        explain: bool,
    },
    /// Bring skills.lock in line with skills.toml and global defaults
    Lock {
        /// Also adopt newer personal edits and changed global defaults
        #[arg(long)]
        refresh: bool,
        /// Limit --refresh to one skill
        skill: Option<String>,
        #[command(flatten)]
        ok: Approve,
    },
    /// Return to the previous selection, shared by every agent here (repeat to redo)
    ///
    /// Changes skills.toml and skills.lock only. Applied files stay as they are until the next apply.
    /// To put one agent's files back without changing the selection, use svm rollback.
    Undo,
    /// Verify that this project's lock can be reproduced exactly
    Restore {
        /// Required: never change the lock
        #[arg(long)]
        frozen: bool,
        /// Never use the network (the default)
        #[arg(long, conflicts_with = "fetch")]
        offline: bool,
        /// Download missing GitHub sources at their locked commits
        #[arg(long)]
        fetch: bool,
        #[command(flatten)]
        ok: Approve,
    },
    /// Print instructions for one task without changing the project
    Render {
        skill: String,
        /// Accepted for clarity; rendering is always one-time
        #[arg(long)]
        once: bool,
        /// Write the whole skill to a new folder
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Open or resume a draft
    Edit {
        skill: String,
        #[command(flatten)]
        scope: Scope,
    },
    /// Review and save a draft
    Save {
        skill: String,
        #[command(flatten)]
        scope: Scope,
        #[command(flatten)]
        ok: Approve,
    },
    /// Discard a draft
    Cancel {
        skill: String,
        #[command(flatten)]
        scope: Scope,
    },
    /// Turn hand-made changes in an applied skill into a project draft
    Capture {
        skill: String,
        /// codex or claude (default: the only agent used here, or your configured default)
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        project: bool,
    },
    /// See whether the source has changed
    Check {
        skill: String,
        #[arg(long)]
        upstream: bool,
    },
    /// Review the latest source, save it and select it here
    Update {
        skill: String,
        /// Show the result without saving
        #[arg(long)]
        preview: bool,
        #[command(flatten)]
        ok: Approve,
    },
    /// Show exactly what an apply would change
    Plan {
        /// codex or claude (default: the only agent used here, or your configured default)
        #[arg(long)]
        agent: Option<String>,
        /// Back up and replace this export even though it was changed by hand
        #[arg(long, value_name = "NAME")]
        replace_drift: Vec<String>,
        /// Write this export although the agent also finds the other copies listed in the plan
        #[arg(long, value_name = "NAME")]
        allow_conflict: Vec<String>,
    },
    /// Apply a reviewed plan
    Apply {
        #[arg(long)]
        plan: String,
    },
    /// Put one agent's files back to an earlier generation; the selection stays
    ///
    /// Changes only that agent's applied copy. skills.toml, skills.lock and other agents are untouched, so the
    /// next apply for this agent installs the selected version again. To change the selection, use svm undo or svm use.
    Rollback {
        /// codex or claude (default: the only agent used here, or your configured default)
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        project: bool,
        /// Generation number (default: the one before the current)
        #[arg(long)]
        to: Option<i64>,
        #[arg(long)]
        preview: bool,
        #[arg(long, value_name = "NAME")]
        replace_drift: Vec<String>,
        /// Write this export although the agent also finds the other copies listed in the preview
        #[arg(long, value_name = "NAME")]
        allow_conflict: Vec<String>,
        #[command(flatten)]
        ok: Approve,
    },
    /// List names that an agent could confuse with another skill
    Conflicts {
        /// codex or claude (default: both)
        #[arg(long)]
        agent: Option<String>,
    },
    /// List applied generations
    Generations,
    /// Remove this project's managed exports
    Uninstall {
        /// codex or claude (default: the only agent used here, or your configured default)
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        preview: bool,
        #[command(flatten)]
        ok: Approve,
    },
    /// Finish or reverse interrupted changes
    Recover,
    /// Check the catalog, this project and the installed agents
    Doctor {
        /// codex or claude (default: the only agent used here, or your configured default)
        #[arg(long)]
        agent: Option<String>,
    },
    /// Ask a fresh agent process which skills it lists here, and record the answer
    Observe {
        /// codex or claude (default: the only agent used here, or your configured default)
        #[arg(long)]
        agent: Option<String>,
    },
    /// List registered projects and their exports
    Projects,
    /// Follow a failed or interrupted operation to its recovery
    ///
    /// Successful operations are not recorded. Entries hold identifiers, codes and times only, and are deleted after 30
    /// days or 500 rows.
    Diagnostics {
        /// Only this operation, as printed with the error
        #[arg(long, value_name = "ID")]
        operation: Option<String>,
        /// Write the entries as JSON to a new file
        #[arg(long, value_name = "FILE", conflicts_with = "clear")]
        export: Option<PathBuf>,
        /// Delete all entries; backups, locks and rollback history are unaffected
        #[arg(long, conflicts_with = "operation")]
        clear: bool,
    },
    /// Optional local activity history (off by default)
    Activity {
        #[command(subcommand)]
        cmd: ActivityCmd,
    },
    /// Share or receive the exact inputs of a lock
    Bundle {
        #[command(subcommand)]
        cmd: BundleCmd,
    },
    /// Management plugin for Codex and Claude Code
    Plugin {
        #[command(subcommand)]
        cmd: PluginCmd,
    },
    /// Copy the catalog to a new folder
    Backup { dir: PathBuf },
    /// Serve the read-only tools used by the plugin
    Mcp,
}

#[derive(Subcommand)]
pub enum ActivityCmd {
    Enable,
    Disable,
    Show {
        /// Project ID or folder from svm projects, or a folder name that is not shared
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        skill: Option<String>,
        /// UTC time or date, for example 2026-12-01
        #[arg(long)]
        since: Option<String>,
    },
    /// Write events as JSON
    Export {
        file: PathBuf,
    },
    /// Delete recorded events; rollback and locks are unaffected
    Clear,
}

#[derive(Subcommand)]
pub enum BundleCmd {
    Export {
        file: PathBuf,
        #[arg(long)]
        include_personal: bool,
    },
    Import {
        file: PathBuf,
        #[command(flatten)]
        ok: Approve,
    },
}

#[derive(Subcommand)]
pub enum PluginCmd {
    /// Write an installable plugin folder
    Export {
        #[arg(long)]
        out: PathBuf,
    },
}

fn home() -> Res<PathBuf> {
    if let Some(h) = std::env::var_os("SVM_HOME").filter(|h| !h.is_empty()) {
        return Ok(h.into());
    }
    let h = std::env::var_os("HOME").ok_or_else(|| fail(Code::Invalid, "HOME is not set"))?;
    Ok(PathBuf::from(h).join(".svm"))
}

fn main() {
    let cli = Cli::parse();
    let op = std::env::args().skip(1).find(|a| !a.starts_with('-')).unwrap_or_default();
    let json_out = cli.json;
    let r = home().and_then(|h| {
        if matches!(cli.cmd, Cmd::Mcp) {
            return mcp::serve(&h).map(|_| None);
        }
        let interactive = !cli.json && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
        let ctx = Ctx { store: Store::open(&h)?, json: cli.json, interactive };
        commands::run(&ctx, cli.root.as_deref(), cli.cmd).map(Some)
    });
    let code = match r {
        Ok(None) => 0,
        Ok(Some(o)) => {
            if json_out {
                emit(
                    &json!({"schema_version": 1, "operation": op, "result": "success", "project": o.project, "data": o.data,
                    "warnings": o.warnings, "next": o.next})
                    .to_string(),
                );
            } else {
                emit(o.text.trim_end_matches('\n'));
                for w in &o.warnings {
                    eprintln!("warning: {}", tree::clean(w));
                }
                if let Some(n) = &o.next {
                    eprintln!("next: {n}");
                }
            }
            0
        }
        Err(e) => {
            if json_out {
                emit(
                    &json!({"schema_version": 1, "operation": op, "result": e.code.name(), "message": e.msg, "data": e.data, "next": e.hint,
                    "operation_id": e.op})
                    .to_string(),
                );
            } else {
                if let Some(p) = &e.preview {
                    emit(p.trim_end_matches('\n'));
                }
                eprintln!("error: {}", tree::clean(&e.msg));
                if let Some(h) = &e.hint {
                    eprintln!("next: {h}");
                }
                if let Some(o) = &e.op {
                    eprintln!("details: svm diagnostics --operation {o}");
                }
            }
            e.code as i32
        }
    };
    std::process::exit(code);
}

/// Print without panicking when the reader has gone away (for example `svm list | head`).
fn emit(s: &str) {
    if !s.is_empty() {
        let _ = writeln!(std::io::stdout(), "{s}");
    }
}
