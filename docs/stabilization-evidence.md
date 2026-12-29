# Stabilization evidence for 1.1.0-rc.1

Recorded 29 December 2026 for the [stabilization backlog](../ideas/SVM-04-Stabilization-Backlog.md). The candidate is the local branch `stabilization-1.1.0`, based on `2e1e70a` (tag `v1.0.0`): `276b3b6` holds SVM-001 alone, and the commit after it holds the rest. It was tested on macOS 26.5.2, arm64, Rust 1.89.0. No task is approved and no release decision is recorded here.

Reproduce everything below with `python3 scripts/check.py`. Named tests are in `tests/suite/mod.rs` and run once for Codex and once for Claude Code.

## Results

| Suite | Result |
|---|---|
| Unit | 15 passed |
| Offline acceptance, all network access denied | 37 passed for Codex, 37 for Claude Code |
| Transport over local sockets | 2 passed. With sockets denied, the suite reports itself as blocked |
| Full disk on a real 12 MB volume | 12 applies: 6 completed, 5 refused with the old files kept, 1 stopped and then recovered |
| Format, lint, version consistency, release build without test switches | Passed |
| Claude Code 2.1.358, empty profile, no account, no model | 2 passed: it listed the applied skill; the plugin installed, registered and was removed |
| Codex 0.180.0-alpha.5.1, same two checks | 2 passed |
| CI workflow | **Not run**. It has never been pushed |

| 100 skills × 5 versions, 50 warm runs, builds measured alternately | v1.0.0 | 1.1.0-rc.1 |
|---|---|---|
| `list` p95 | 4.3 ms | 4.2 ms |
| `current` p95 | 4.5 ms | 4.5 ms |
| Peak memory, `list` / `current` | 5.7 / 5.8 MB | 5.7 / 6.0 MB |
| Disk for 500 versions | 1.2 MB | 1.2 MB |
| First run after seeding, `list` / `current`; not a true cold start | 6.7 / 4.4 ms | 5.9 / 4.5 ms |

## SVM-001 · Rollback by agent

Both agents had v1 and then v2 applied. Each cell shows the applied version, then the pending work.

| Step | v1.0.0: selection, Codex, Claude | Candidate: selection, Codex, Claude |
|---|---|---|
| Baseline | v2 · v2 nothing · v2 nothing | v2 · v2 nothing · v2 nothing |
| Roll back Codex | **v1** · v1 nothing · v2 **apply v1** | v2 · v1 apply v2 · v2 nothing |
| Roll back Claude | v1 · v1 nothing · v1 nothing | v2 · v1 apply v2 · v1 apply v2 |
| Apply Codex | v1 · v1 nothing · v1 nothing | v2 · v2 nothing · v1 apply v2 |

In the candidate, `skills.toml` and `skills.lock` are byte-identical at every step. `rollback_is_isolated_by_agent` covers both orders, retry, missing history and hand edits. `every_interruption_recovers` stops a rollback at every persistent write, and also interrupts the recovery.

## SVM-002 · Activity by project

With `company-a/backend` (one selection) and `company-b/backend` (three), v1.0.0 returned all four events for both. The candidate returns one and three, from the CLI and the plugin; the name `backend` alone is refused with both IDs.

- Schema 3 → 4 adds the project ID, agent and an index. An older event gets an owner only if the generation it describes is still recorded for a registered project with the same kind and time. In a real v1.0.0 catalog, applies were attributed and selections were not.
- Tests: `activity_belongs_to_one_project` (also a move, a reused path, opting out and clearing), `older_events_get_an_owner_only_when_it_is_provable`, `an_interrupted_apply_is_counted_exactly`, `an_interrupted_upgrade_keeps_the_old_catalog`.

## SVM-003 · Duplicate names

Tests: `duplicate_names_block_activation`, `duplicates_are_found_where_the_agent_looks`. They cover a clean plan, a personal copy, a differently named folder, a copy added or changed after the review, a renamed export, an unmanaged target, rollback and removal.

The search follows the clients' documentation: [Claude Code](https://code.claude.com/docs/en/skills) uses the declared name and the folder name, and organization-wide skills win over personal ones; [Codex](https://developers.openai.com/codex/skills.md) does not merge skills with one name. Searching nested Codex folders to a depth of six is a cautious assumption that was not checked against the client. A wrong match can be accepted with `--allow-conflict`.

## SVM-004 · Real clients

Run with Ari's approval on the signed-in accounts, in temporary projects with a made-up skill.

| Check | Codex 0.180.0-alpha.5.1, default model | Claude Code 2.1.358, `claude-opus-5-6` |
|---|---|---|
| Unprompted choice of management tool | Passed, 6 of 6 runs | Passed, 6 of 6 runs |
| Model explains a version mismatch | Passed, 6 of 6 runs | Passed, 6 of 6 runs |
| Existing and fresh session after an update | Tested, see below | Tested, see below |
| Unavailable tool and fallback | Passed, 2 of 2 runs | Passed, 2 of 2 runs |
| Installation and removal | Passed from the command line | Passed from the command line |

**Model-selected calls** (`python3 scripts/ask_agents.py codex claude`). v2 was selected and v1 applied. Half the runs used the backlog's exact question, half also named the skill; none named a tool. Every run used the bundled management skill, then called `svm_status` and `svm_preview` by itself. The answers gave v2 as selected by a project pin, v1 as applied, and the one-line difference, matching `svm current --explain` and the plan. No project or catalog file changed. Scripted requests are separate: they are the tests named below.

**A gap this found.** In the first four Claude Code runs, the model said it could not tell a version that was never applied from one that was rolled back. The status now reports each agent's last change. The last two of the six runs per client used that build, and Claude Code then said that v2 had not been applied since it was selected.

**Server missing** (`--case no-server`). Both said the state was unavailable, gave `svm current --explain` and did not guess a version. Claude Code also passed on its client's error, which wrongly suggests that the program is called `stdio`; the real cause was the missing file. `svm doctor` names that cause for an installed plugin.

**Open conversations** (`--case open-session`, one run per client). Asked to greet someone in the project's style, where v1 and v2 use different words, both behaved the same:

| Moment | Version used |
|---|---|
| v1 applied, conversation opened | v1 |
| v2 applied, same conversation | v1, the old instructions |
| v2 applied, new conversation | v2 |
| First apply creates the skills folder, same conversation | v1, found |
| The same, new conversation | v1 |

So start a new task after an update, as `svm apply` says. The v1.0.0 record says that an open Claude Code session noticed a changed version and did not notice a new folder. Neither was seen here, so do not rely on an open conversation either way.

**Limits.** Installing through the desktop interfaces was not tested. Codex cannot load a plugin for one session, so the plugin's server was set for the session and its skill was copied into the project; Claude Code loaded the plugin folder itself. The Codex open-conversation run used the user's own Codex settings. Personal skills could be visible to both. Claude Code starts an installed plugin's server only in a folder the user has trusted; the installation test does not grant that trust, and compares the server's answer with the CLI itself.

`plugin_failures_are_explicit` covers stale observations, denied access, and catalogs that are too old or too new. `plugin_matches_the_cli_and_cannot_write` shows that questions change nothing.

## SVM-005 · Recovery

| Fault | Expected | Observed | How to recover |
|---|---|---|---|
| Disk full from each write on, during apply, rollback, use and undo | Old state, new state, or an announced stop | As expected | Free space, `svm recover` |
| Disk full on a real volume | Same | As expected | Same |
| Disk full during backup | No folder with the requested name | As expected | Repeat |
| Upgrade stopped, or disk full, at each step | Schema 3 intact, saved copy opens | As expected | Run any command again |
| Process stopped at each write of an agent rollback, then during recovery | Complete old or new files, selection unchanged | As expected | `svm recover`, repeatable |
| Catalog file damaged | Clear error, file left alone | As expected | Use a backup |
| Stored version missing or changed | Named by `svm doctor`, never used | As expected | Import again, or use a backup |
| Clean project rebuilt from a backup | Same objects, lock and files | Identical | — |
| Competing writer, stale plan, manual edits | Refused | As expected | Retry after review |

**Not tested: power loss or abrupt shutdown.** No disposable machine was available. File contents are synced, but the folders of stored versions are not, so a version saved just before a power loss could be missing afterwards. `svm doctor` would report it. Timings per fault were not recorded.

## SVM-007 · Diagnostics

`diagnostics_trace_a_failure_without_private_content` follows one apply by its ID: plan reviewed → change interrupted → recovery stopped → recovery restored. It places marker text in a prompt-like edit, a skill body, a URL parameter and a private path, and finds none of it in the exports.

Successful operations are not recorded, and entries are deleted after 30 days or 500 rows. If the disk is so full that the entry cannot be saved, the error still prints the ID, but the entry is missing. `doctor_explains_schema_and_plugin_problems` covers the new checks.

## SVM-008 · Documentation and release

The v1.0.0 build was used to make a catalog. The candidate was then installed with `cargo install`, and upgrade, backup, restore, rollback, downgrade and uninstall were run from the README steps in a temporary folder. All worked. The candidate says 1.1.0-rc.1 in every place that is checked. The frozen tag is unchanged.

Ari accepted decisions D1–D8 as proposed on 29 December 2026. They are recorded in the [roadmap](../ideas/SVM-03-Roadmap.md).

## Open before a release decision

1. Installing the plugin through the desktop interfaces is untested.
2. The CI workflow needs a first run.
3. The final walkthrough and the release decision are the reviewer's.
