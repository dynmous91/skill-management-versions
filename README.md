# SVM

A local version manager for agent skills. Pin a skill version per project, add your own rules on top, review every change before your agent can see it, and undo it offline. It writes skills for Codex and Claude Code.

Status: development build for macOS, tested with Codex and Claude Code, awaiting review. The background is in [ideas/](ideas/); what was tested is in [docs/compatibility.md](docs/compatibility.md).

## Install

Needs Rust 1.89 or newer.

```bash
cargo install --path . --locked
```

This puts `svm` in `~/.cargo/bin`, which must be on your `PATH`. The catalog is created in `~/.svm` on first use. Set `SVM_HOME` to try it somewhere else.

## First skill

```bash
svm import ./release-checklist.txt --description "Use before publishing a release."
```

SVM shows the files and full text, then asks. Outside a terminal it stops and prints the `--approve <digest>` that accepts exactly that content. Then, inside a project:

```bash
svm init
```

```bash
svm use release-checklist@r1 --project
```

```bash
svm plan --agent claude
```

Use `--agent codex` for Codex. `plan` prints the `svm apply --plan <id>` command to run. Start a new task or session afterwards.

## Using both agents

A project has one selection and one lock. Each agent gets its own copy, with its own plan, apply, rollback and uninstall, so you can move one agent first. `svm current --explain` shows both.

You can leave out `--agent` when a project uses only one. To set a default, put `agent = "claude"` in `~/.svm/config.toml`.

| | Codex | Claude Code |
|---|---|---|
| Project folder | `.agents/skills/` | `.claude/skills/` |
| Same name elsewhere | Lists both; you cannot tell them apart | Your personal skill in `~/.claude/skills/` replaces the project's |
| Commands in the skill text | Treated as text | `` !`command` `` runs while loading, so SVM refuses to apply it |

SVM warns about name clashes in `plan`. `svm use <skill>@<version> --as <name>` avoids them.

## Everyday commands

| Goal | Command |
|---|---|
| What is selected, applied and pending? | `svm current --explain` |
| Import one skill from a repository | `svm import github:<owner>/<repo> --path <folder> --ref <branch>` |
| Import a text address or a folder | `svm import https://…` or `svm import ./folder` |
| Organize and find | `svm label <skill> --category Engineering --tags api`, `svm list --tag api` |
| Compare versions | `svm diff <skill>@<a> <b>` |
| Default for new projects | `svm global <skill>@<version>`, then `svm lock` in a project |
| Add a rule for this project | `svm edit <skill> --project`, then `svm save <skill> --project` |
| Add a rule everywhere | the same with `--user`, then `svm lock --refresh <skill>` in each project |
| Try a version for one task | `svm render <skill>@<version> --once` |
| Update from the source | `svm update <skill> --preview` |
| Undo the last selection | `svm undo` |
| Undo the last apply | `svm rollback --agent <agent>` |
| Check that the agent lists it | `svm observe --agent <agent>` |
| Keep a change made by hand | `svm capture <skill> --project` |
| Give a teammate the exact inputs | `svm bundle export team.json` |
| Verify a lock offline | `svm restore --frozen --offline` |

`--json` works on every command except `mcp`. Exit codes: 0 success, 2 invalid input, 3 unresolved selection, 4 review required, 5 conflict, 6 I/O failure, 7 unsupported, 8 recovery required.

## Plugin for Codex and Claude Code

```bash
svm plugin export --out ~/svm-plugin
```

It prints the install and removal commands for both agents. The plugin answers "which version, why, and what would change?" and cannot change anything. Export it again if you move the `svm` binary.

## What it writes

- `skills.toml` and `skills.lock` in the project. Both are safe to commit; they contain no local paths.
- `.agents/skills/<name>/` and `.claude/skills/<name>/`, only through `apply` and `rollback`, and only folders SVM created.
- `~/.svm`: the catalog, saved versions and drafts.

## Recover and remove

- After a crash, run `svm recover`. It finishes the change or restores the previous files. If something else changed them meanwhile, it stops and says where the backup is.
- `svm doctor` checks the catalog and the current project.
- `svm backup <new-folder>` copies the catalog. To restore, point `SVM_HOME` at the copy or move it to `~/.svm`. Catalog upgrades save the old database in `~/.svm/backups` first.
- To remove SVM, run `svm uninstall --agent <agent>` in each project listed by `svm projects`, remove the plugin, run `cargo uninstall svm`, then delete `~/.svm`.

## Limits

- Scripts, hooks, tool requests and binary files are refused. `--instructions-only` saves a reviewed copy without them.
- Only public GitHub repositories and HTTPS text are read. GitHub limits anonymous requests.
- SVM captures no skill invocations, so usage is always shown as unknown.
- Review shows you the text. It cannot tell you whether instructions are safe or contradict each other.
- Files are replaced one folder at a time, so avoid applying while an agent is working in the project.

## Develop

```bash
cargo test
```

The acceptance suite runs once per agent. Tests use temporary folders and a local fixture server. Debug builds contain two test switches, `SVM_FAULT_AT` and `SVM_TEST_BASE`; release builds do not.
