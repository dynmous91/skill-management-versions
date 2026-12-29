# SVM

A local version manager for agent skills. Pin a skill version per project, add your own rules on top, review every change before your agent can see it, and undo it offline. It writes skills for Codex and Claude Code.

Status: 1.1.0-rc.1, a release candidate for macOS that is awaiting review. It works with Codex and Claude Code. Changes are in [CHANGELOG.md](CHANGELOG.md), test evidence and open points in [docs/stabilization-evidence.md](docs/stabilization-evidence.md), client behavior in [docs/compatibility.md](docs/compatibility.md), and the original proposal in [ideas/](ideas/).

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
| Same name elsewhere | Lists both; you cannot tell them apart | A personal or organization-wide skill replaces the project's |
| Commands in the skill text | Treated as text | `` !`command` `` runs while loading, so SVM refuses to apply it |

### Rollback and undo

- `svm rollback --agent <agent>` puts back that agent's files only. The selection and the other agent stay as they are, so the next apply for this agent installs the selected version again. The preview says so.
- `svm undo` changes the shared selection only. No applied file changes until the next apply.

### Name conflicts

A plan is blocked when the agent would also find another skill with the same name. `svm conflicts` lists such names. The usual fix is another export name: `svm use <skill>@<version> --as <name>`. To accept the copies that the plan lists, add `--allow-conflict <name>` to `plan` or `rollback`. That covers only this plan: if a copy is added or changed before you apply, it is refused. A folder that SVM did not create is never overwritten, and a managed copy can always be removed.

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
| Return to the previous selection | `svm undo` |
| Put one agent's files back | `svm rollback --agent <agent>` |
| Find ambiguous names | `svm conflicts` |
| Follow a failure to its recovery | `svm diagnostics --operation <id>` |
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
- `svm doctor` checks the catalog, the current project, the agents and the plugin.
- `svm backup <new-folder>` copies the catalog. The folder appears only once it is complete. To restore, point `SVM_HOME` at the copy or move it to `~/.svm`.
- If the disk is full, nothing is half changed. Either the old state is kept, or SVM asks for `svm recover` after you free some space.

### Upgrade and downgrade

Install the new version over the old one. The first command upgrades the catalog in one step and saves the old database as `~/.svm/backups/catalog-schema<n>-<id>.sqlite`. The plugin does not upgrade the catalog; it asks you to run `svm list`. Export the plugin again after an upgrade.

An older `svm` refuses a newer catalog. To go back, make a new folder with that saved database as `catalog.sqlite` and a copy of `~/.svm/objects`, then point `SVM_HOME` at it. Everything done since the upgrade is missing there, so files applied later show up as changed by hand.

### Remove

Run `svm uninstall --agent <agent>` in each project listed by `svm projects`, remove the plugin, run `cargo uninstall svm`, then delete `~/.svm`.

## Privacy

- Everything stays on this machine. Nothing is sent anywhere except the downloads you ask for.
- Activity history is off until you run `svm activity enable`. It holds skill names, versions, times, the agent and the project, never prompts or skill text. It stays until `svm activity clear`; `svm activity export <file>` writes it out.
- History belongs to a project's identity, not its folder name. When two projects share a name, use the ID from `svm projects`. Older events whose project cannot be proven are kept, but appear only in the unfiltered list.
- Failed and interrupted operations are recorded even without the history, because recovery needs them. Successful ones are not. These entries hold IDs, codes and times, no messages or paths, and are deleted after 30 days or 500 rows. `svm diagnostics --clear` deletes them now.
- Clearing either one keeps backups, locks and rollback history.

## Limits

- Scripts, hooks, tool requests and binary files are refused. `--instructions-only` saves a reviewed copy without them.
- Only public GitHub repositories and HTTPS text are read. GitHub limits anonymous requests.
- SVM captures no skill invocations, so usage is always shown as unknown.
- Review shows you the text. It cannot tell you whether instructions are safe or contradict each other.
- Files are replaced one folder at a time, so avoid applying while an agent is working in the project.

## Develop

```bash
python3 scripts/check.py
```

This runs everything and writes `target/check-report.md`: format, lint, version consistency, unit tests, the acceptance suite for each agent with network access denied, real-socket transport tests, a full disk volume, the release build and timing. `--jobs unit,lint` runs a part. `--live` also asks the installed agents, with empty profiles, no account and no model. `scripts/ask_agents.py` is separate because it asks real models through your signed-in accounts.

`cargo test` works too. Tests use temporary folders. The switches `SVM_FAULT_AT`, `SVM_FULL_AT`, `SVM_TEST_BASE` and `SVM_TEST_FIXTURES` exist only in debug builds; the release job checks that.
