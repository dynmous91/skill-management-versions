# SVM v1.1.0 | Stabilization and reliability backlog

**Review draft · 29 December 2026 · 0 of 8 tasks approved**  
**Frozen baseline** — Git tag `v1.0.0` at `2e1e70a` in `dynmous91/skill-management-versions`  
**Release recommendation** — Hold v1.1.0 until the isolation issues are fixed and the acceptance evidence has been reviewed.

This document is a handoff to the developer or development agent. The reviewer analyzes the results and recommends a decision. Ari owns scope and release approval. The task IDs are tracking labels in this document. They do not refer to GitHub issue numbers.

## What to do first

Start with **SVM-001**. Demonstrate the existing rollback behavior with two agents in a disposable project. Record the selection, the two exported versions and the planned next change for each agent. Then fix the behavior and repeat the same demonstration. Submit that change for review on its own.

The proposed design keeps one shared project selection and separate deployed copies. A rollback for one agent changes only that copy. Changing the shared selection requires a separate, explicit action. If this product rule changes, revise the acceptance matrix before implementation.

## Progress register

The rows are in recommended execution order. P0 covers incorrect project state or data isolation. P1 covers reliability and verification. P2 covers release documentation. The status describes the 1.1.0-rc.1 candidate. No task is approved, and the checkboxes below are left for the reviewer.

| Task | Priority | Outcome | Depends on | Status | Revision / evidence |
|---|---|---|---|---|---|
| SVM-001 | P0 | Agent rollback preserves shared intent | — | Ready for review | `276b3b6` on branch `stabilization-1.1.0`. [Evidence](../docs/stabilization-evidence.md) |
| SVM-002 | P0 | Activity stays within the correct project | — | Ready for review | The next commit on that branch, like all rows below. Same evidence |
| SVM-003 | P1 | Ambiguous activation is blocked by default | — | Ready for review | As above. Nested Codex search unverified in the client |
| SVM-006 | P1 | Offline, network and client checks run separately | — | Ready for review | As above. CI not run yet |
| SVM-004 | P1 | Real clients explain versions and limitations | 001, 002, 003, 006 | Ready for review | As above. Installation through the desktop apps untested |
| SVM-005 | P1 | Failed writes, migrations and restores are recoverable | 001, 002, 006 | Ready for review | As above. Power loss untested |
| SVM-007 | P1 | Diagnostics explain failures without exposing content | 002, 005 | Ready for review | As above |
| SVM-008 | P2 | Documentation and release metadata match the candidate | 001–007 | Ready for review | As above. D1–D8 accepted on 29 December 2026 |

Move each row through **Open → In progress → Ready for review → Approved**. Use **Changes requested** or **Blocked** when applicable. Record the commit, evidence location and review decision before counting a task as approved. Reopen affected checks if an accepted requirement changes.

## Evidence and limits of this review

The local repository contains a Rust CLI, Codex and Claude Code integrations, and a read-only management plugin. The original M00–M11 roadmap remains the product acceptance record. This backlog follows up on issues found during review. It does not retroactively approve those milestones.

| Evidence | What it establishes | Limit |
|---|---|---|
| `docs/compatibility.md`, lines 3–32 | Named macOS clients discovered skills. Fresh tasks demonstrated version-specific instructions. Programmatic plugin calls matched CLI state. | A model choosing the management tools on its own remains unverified. |
| `docs/compatibility.md`, lines 34–50 | The original run recorded 14 unit tests and 25 acceptance tests per agent. Warm p95 was 4.1 ms for list and 4.5 ms for current. | These are historical baseline results. Disk exhaustion, power loss and a true cold start were untested. |
| Follow-up baseline run in a restricted workspace | The 14 unit tests passed. The Claude suite recorded 23 passes and two failures when the test server could not bind a local socket. | That run stopped before the Codex suite. The socket failure does not establish an importer defect. |
| `ideas/SVM-03-Roadmap.md`, progress register | M01–M10 are ready for review. M11 is in progress. | The final walkthrough and reviewer decisions are still open. |

Source paths below are relative to the repository root at the frozen commit. An experimental rollback edit in a separate workspace has no approval status and is outside this baseline.

---

## SVM-001 · Isolate rollback by agent

**P0 · R03, R04, R07, R10 · M04, M05, M08**

**Finding.** An agent-specific rollback loads an older deployment and writes its manifest and lock back to the shared project. The other agent's files can remain at v2 while its next plan silently requests v1. The existing independence test compares the other agent's files and misses this change in intent.

**Inspect** `src/deploy.rs:329–336, 472–475`, `src/commands.rs:273–293` and `tests/suite/mod.rs:919–955`.

- [ ] Reproduce with both agents deployed at v2 after each previously applied v1.
- [ ] Separate deployment rollback from selection history. Preserve both shared files byte for byte during agent rollback.
- [ ] Show the target agent, restored version, unchanged desired selection and likely next apply in the preview and structured response.
- [ ] Keep a deliberate selection change available through a separate action such as `svm undo`. Explain the difference in CLI help.
- [ ] Test both rollback orders, interruption, retry, missing history and hand-edited exports.

**Acceptance matrix**

| Action in sequence | Codex applied | Claude applied | Shared selection | Pending work |
|---|---|---|---|---|
| Establish baseline | v2 | v2 | v2 | None |
| Roll back Codex | v1 | v2 | v2 | Codex can reapply v2 |
| Roll back Claude | v1 | v1 | v2 | Both can reapply v2 |
| Apply Codex | v2 | v1 | v2 | Claude can reapply v2 |

**Review evidence** — before and after status, both agents' plans, matching manifest and lock digests, and regression results in both orders. A rollback that changes the other agent's pending work fails this check.

## SVM-002 · Isolate activity by project identity

**P0 · R09, R10 · M10, M11**

**Finding.** Events store the folder alias and activity queries filter on that alias. Two unrelated projects named `backend` can return each other's history.

**Inspect** `src/project.rs:177–195`, `src/store.rs:35–38, 496–500`, `src/status.rs:239–255`, `src/mcp.rs:65–69` and the relocation logic in `src/commands.rs`.

- [ ] Add an indexed project ID to events through a versioned migration. Preserve the alias for display.
- [ ] Record project identity on selections, deployments, rollbacks and observations. Include the agent for agent-specific events.
- [ ] Filter CLI and MCP results by ID. Require disambiguation when a supplied alias matches multiple projects.
- [ ] Preserve legacy events without attributing them to a project unless identity is provable. Keep unattributed events out of project-specific results.
- [ ] Transfer event ownership with the registered project during an explicit move. Cover backup, migration failure and restore.

**Acceptance** — create `company-a/backend` and `company-b/backend` in one catalog. Record different versions and activity counts. Each project must return only its own events through both interfaces. Move one project, then repeat. Unattributed legacy rows must never appear in either project by accident.

**Review evidence** — old and new schema versions, migration and restore tests, redacted CLI and MCP output, and proof that opting out and clearing history leave deployment recovery intact.

## SVM-003 · Make duplicate handling explicit

**P1 · R01, R04, R07 · M01, M08**

**Finding.** Two managed outputs targeting one name already conflict. External copies can generate a warning while the deployment continues. A new collision can also appear after plan review.

**Inspect** `src/agent.rs`, `src/deploy.rs:339–345, 415–428` and `duplicate_names_are_reported` in the acceptance suite.

- [ ] Check relevant personal, project and ancestor directories using each client's naming rules.
- [ ] Distinguish an unmanaged target, two managed outputs and a separate discoverable copy. Never authorize overwriting a foreign target.
- [ ] Block ambiguous activation by default and suggest a distinct export name through the existing `--as` option.
- [ ] If overrides are allowed, scope approval to the exact agent, export name and observed conflict. Recheck before apply and invalidate stale approvals.
- [ ] Let users remove a managed copy even when an external name collision exists.

**Acceptance** — test a clean plan, a personal duplicate, a differently named folder with the same Codex skill name, a duplicate added after preview, a renamed export and an unmanaged target. Rejected operations must leave every existing file unchanged.

**Interface idea** — consider `svm conflicts` for inspection. Make strict behavior the default so users do not have to remember an extra flag.

## SVM-006 · Separate offline tests from live dependencies

**P1 · R01, R05, R10 · M06, M11**

**Finding.** The GitHub and HTTPS acceptance scenarios create a loopback listener in `tests/suite/mod.rs`. A restricted runner can fail before it evaluates any import behavior.

- [ ] Provide deterministic, network-free responses for the importer workflow. Keep transport-level tests as a separate suite.
- [ ] Cover a moving Git branch, changed approval, conflicting edit, missing source, redirects, oversized responses and a frozen restore.
- [ ] Keep fixture controls out of release builds. Exercise the production validation and parsing logic in offline tests.
- [ ] Separate unit, offline acceptance, network integration and live-agent jobs. Record skipped and blocked checks explicitly.
- [ ] Add formatting, lint, locked build, test and performance checks to CI. Publish a readable report with commit, OS, toolchain, suite, counts, duration and failure details.

**Acceptance** — with dependencies cached and socket access denied, both agents' offline suites exercise the complete import scenarios. On a network-enabled runner, the distinct transport tests pass independently. Simply skipping the two failing cases does not close this task.

**Performance comparison** — use the same release build workload as the baseline, 100 skills with five versions each and 50 warm runs per command. Report p95 for `list` and `current`, peak memory, disk growth and a separately identified cold start. The existing proposed warm p95 ceiling is 250 ms. Investigate material slowdowns even below that ceiling.

## SVM-004 · Demonstrate real agent integration

**P1 · R07, R08, R09 · M01, M09, M10**

**Finding.** A successful direct tool call verifies the integration path. It leaves open whether a model selects the right tool when the user asks a normal question.

- [ ] Record exact app, model, plugin and CLI versions. Use isolated projects, synthetic skills and approved test accounts.
- [ ] Set v2 as selected and leave v1 deployed. Ask each model “Which version is this project using, why, and what would change if I applied it?” Avoid naming the tool in the prompt.
- [ ] Compare the actual tool call and response against `svm current --explain` and the corresponding plan.
- [ ] Repeat in an existing conversation and a fresh one after changing a skill. Test initial folder creation separately.
- [ ] Test missing binaries, access denial, a disconnected MCP server, stale observations and incompatible output.
- [ ] Install and remove the plugin through supported client interfaces, including the desktop workflow where available.

**Acceptance** — both agents distinguish selected, applied, discovered and unknown states. A missing connection produces an actionable fallback. No management question mutates project state. Record model-selected tool calls separately from scripted requests.

**Usage policy** — keep invocation counts unknown unless an authoritative event identifies a real invocation. A matching model response, file read, discovery event or deployment count is insufficient for general usage statistics.

| Check | Codex | Claude Code | Evidence |
|---|---|---|---|
| Unprompted choice of management tool | Passed, 6 of 6 | Passed, 6 of 6 | [Evidence](../docs/stabilization-evidence.md) |
| Version mismatch explained correctly | Passed, 6 of 6 | Passed, 6 of 6 | As above |
| Existing and fresh session after update | Existing keeps v1, fresh uses v2 | Existing keeps v1, fresh uses v2 | As above |
| Unavailable tool and fallback | Passed, 2 of 2 | Passed, 2 of 2 | As above |
| Installation and removal | Command line passed, desktop pending | Command line passed, desktop pending | As above |

## SVM-005 · Prove recovery under failure

**P1 · R03, R07, R10 · M08, M11**

**Finding.** Existing process-interruption tests provide useful evidence. They do not establish what happens during low storage, a failed migration or abrupt device loss.

- [ ] Inject insufficient-space errors during staging, journal persistence, backup and finalization in an isolated test environment.
- [ ] Interrupt a schema migration and verify the previous database backup can reopen.
- [ ] Test corrupted catalog and object data, a competing writer, stale approvals and unexpected manual edits.
- [ ] Interrupt an agent-only rollback at each persistent write boundary. Repeat recovery to check idempotency.
- [ ] Rebuild a clean catalog from backup and compare approved objects, locks and exported file inventories.
- [ ] Use disposable infrastructure for abrupt shutdown testing. If unavailable, document the untested guarantee separately.

**Acceptance** — each failure yields a verified old state, a verified new state, or a clear recovery-required stop that preserves evidence. No approved revision or unrelated file is lost. No agent rollback mutates the shared selection. Never use the developer's live disk or catalog for destructive fault tests.

**Review evidence** — a matrix listing fault point, expected result, observed result, recovery steps, elapsed time, verification digest and unresolved limitation.

## SVM-007 · Add operational diagnostics with privacy controls

**P1 · R09, R10 · M10, M11**

**Finding.** Reviewers need to connect a failed operation to recovery without collecting prompts or exposing personal information. Optional usage analytics and essential recovery records have different purposes.

- [ ] Define a structured event schema with operation ID, time, operation, project ID, applicable agent and revision, duration, status and error category.
- [ ] Correlate planning, application, failure and recovery. Distinguish an attempted action from a verified outcome.
- [ ] Extend `svm doctor` with actionable diagnostics for pending recovery, incompatible schema, missing objects, drift and plugin availability.
- [ ] Keep optional history disabled by default. Document retention, export and deletion. Avoid creating a second permanent usage history through diagnostic logging.
- [ ] Verify redaction of prompts, instructions, credentials, private paths and sensitive URL parameters.

**Example event, illustrative values only**

```json
{
  "operation_id": "op_example",
  "timestamp": "2026-12-29T12:00:00Z",
  "operation": "skill.apply",
  "project_id": "pj_example",
  "skill_id": "backend-engineering",
  "version": "1.2.0",
  "agent": "codex",
  "duration_ms": 32,
  "status": "success"
}
```

**Acceptance** — a reviewer can trace one failed apply through recovery using its operation ID. Seed sensitive test strings and verify they never appear in diagnostics or exports. Clearing optional activity preserves locks, backups and rollback history.

## SVM-008 · Reconcile documentation and release metadata

**P2 · R01–R10 · M00, M11**

**Finding.** The original analysis describes a pre-development product. The repository contains a working implementation. The frozen Git tag is `v1.0.0`, while the package manifest at that commit reports `0.1.0`.

- [ ] Preserve the original proposal as historical context. Link it to the current implementation, known deviations and verification record.
- [ ] Reconcile the README, compatibility report, roadmap and acceptance evidence. Remove obsolete instructions to begin already implemented work.
- [ ] Review D1–D8 with Ari. Record accepted, revised or deferred choices and the reason for each. Do not infer approval from implementation.
- [ ] Document the shared selection rule, agent-specific rollback, conflict behavior, migration, privacy defaults and unsupported invocation tracking.
- [ ] Add a changelog and a version consistency check for Cargo, lockfile, CLI, exported plugin manifests and future release tags. Preserve the frozen tag.
- [ ] Verify install, upgrade, backup, restore, downgrade and uninstall instructions in disposable environments.

**Acceptance** — a reviewer can identify the exact candidate build, reproduce the documented workflow and see every unresolved limitation. All published version claims agree for the new candidate. A completed review does not automatically authorize tagging, pushing or publishing.

---

## Review template for every task

Copy this section into a review note or pull request. Record observations from the exact revision under review.

| Field | Developer or reviewer entry |
|---|---|
| Task ID, owner, revision, date | |
| Baseline behavior and reproduction | |
| Intended result and decisions changed | |
| Files and interfaces affected | |
| Demo steps and expected versus actual results | |
| Tests passed, failed, blocked and skipped | |
| Failure case and recovery evidence | |
| Data integrity, privacy and performance impact | |
| Remaining limitations and how to undo the change | |
| Reviewer decision, requested fixes and retest evidence | |

Review each task for business fit, architecture, correctness, security, performance, reliability, testing and documentation. Record why any dimension is inapplicable.

| Decision | Meaning |
|---|---|
| Approved | Acceptance checks passed on the recorded revision. |
| Approved with notes | Remaining work is minor, assigned and tracked. No critical condition is waived. |
| Changes requested | Fix the identified behavior and repeat the affected checks. |
| Blocked | A material risk or missing evidence prevents an informed decision. |

## Final walkthrough and release decision

- [ ] Import a note and a GitHub skill, categorize them and find both again.
- [ ] Pin two different versions in two projects with the same folder name. Customize only one and verify their histories stay separate.
- [ ] Reject a conflicting upstream update and preserve local edits.
- [ ] Apply both agents, roll back one and verify the other agent's next plan.
- [ ] Explain the selected and applied versions through each plugin. Identify unsupported evidence honestly.
- [ ] Recover offline, reproduce the verified output in a clean project and remove only managed exports.
- [ ] Review remaining risks with Ari. Record a decision for personal use and a separate decision for any wider release.

**Release decision** — Pending. No approvals have been entered.

## Ideas after stabilization

The version numbers below describe possible scope boundaries. Reassess each after the pilot.

| Proposed version | Product idea | Evidence to collect before committing |
|---|---|---|
| v1.2.0 | Profiles and environment switching | Which groups of skills are repeatedly enabled together? |
| v1.3.0 | Dependencies, inheritance and composition | Which workflows need ordering, conflict detection or shared prerequisites? |
| v1.4.0 | More import sources and formats | Which private repositories, archives or vendor exports are actually needed? |
| v1.5.0 | Usage analytics and evaluation | Which clients expose trustworthy invocation signals, and what can be measured without them? |
| v1.6.0 | AI-generated skills, categorization and improvements | Which model, data boundaries, approval workflow and cost limits are acceptable? |
| v2.0.0 | Desktop dashboard and team distribution | Which repeated tasks are difficult in the CLI, and who needs permission to share or publish? |
