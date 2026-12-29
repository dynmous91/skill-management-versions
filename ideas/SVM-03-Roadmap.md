# SVM | Development roadmap and review log

**Review C · Draft 0.1 · 29 December 2026**  
[Product analysis](SVM-01-Analysis.md) · [Proposed design](SVM-02-Design.md)  
**Current position — built, awaiting review.** Zero of eleven development milestones approved. The CLI and plugin were built in one pass on 29 December 2026 at Ari's request, using D1–D8 as proposed. Claude Code was added as a second agent the same day, also at Ari's request. See the [README](../README.md) and the [test evidence](../docs/compatibility.md). D1–D8 were accepted on 29 December 2026. Checkboxes and milestone approvals are left for the reviewer. Follow-up work is tracked in the [stabilization backlog](SVM-04-Stabilization-Backlog.md); its results are in the [stabilization evidence](../docs/stabilization-evidence.md).

## How to review progress

1. Read Review A and mark the decisions below. Use Review B to inspect how the proposed behavior works. Use Review C to change the order, scope and evidence needed at each step.
2. Approve only the next unit of work you want to see. A recommended first response is “Approve planning with D1–D8 as proposed. Start M01 only.” To stay in analysis, say “Revise D2 to support a temporary task without persistent edits. Keep implementation paused.”
3. For each milestone the developer presents one focused change, a reproduction guide, expected versus observed results, an important failure case, and how to undo the change. Review against the checklist before continuing.
4. Record **Approve**, **Request changes**, **Hold** or **Defer**. If changes are requested, keep the milestone open and repeat affected tests on the revised work. Deferred work stays visible. Approval of a draft does not authorize publication or deployment.
5. Count progress as approved development milestones out of eleven. A blocked test is never a pass. These units differ in size, so the count is not an estimate of time remaining.

## M00 · Review before implementation

| ID | Choice for review | Decision | Change requested |
|---|---|---|---|
| D1 | Show selection, application, discovery and invocation separately | Accepted | None |
| D2 | Apply persistent edits to subsequent tasks and offer a temporary render | Accepted | None |
| D3 | Keep source snapshots immutable and track user and project edits separately | Accepted | None |
| D4 | Project-first writes, global defaults, explicit apply | Accepted | None |
| D5 | Stage untrusted inputs, support text first, quarantine unsupported bundles | Accepted | None |
| D6 | macOS pilot and a read-only Codex management plugin | Accepted | None. Claude Code was added later at Ari's request |
| D7 | Keep usage data local and private, share inputs explicitly | Accepted | None |
| D8 | Import AI-written instructions now, defer AI generation features | Accepted | None |

Ari accepted D1–D8 as proposed on 29 December 2026, without giving separate reasons. The proposal's own reasoning is in the [analysis](SVM-01-Analysis.md). This does not approve any milestone or release.

- [ ] **Review A** — objectives, first-release boundary, risks and success criteria reflect what you need.
- [ ] **Review B** — the CLI examples, version rules, ownership boundaries and failure behavior make sense.
- [ ] **Review C** — the demonstration order and review process fit your preferred workflow.
- [ ] Record any changes and whether M01 is authorized. The confirmed direction is local CLI with Codex first, then other agents.

## Progress register

| Step | Reviewable outcome | Depends on | Status | Evidence / decision |
|---|---|---|---|---|
| M00 | Product, design and roadmap | — | Ready for review | Three draft documents |
| M01 | Codex feasibility and reuse decision | M00 | Ready for review | Discovery, plugin access and fresh model tasks tested |
| M02 | Local import and manual creation | M01 | Ready for review | `note_is_reviewed…`, `stdin_and_create`, `unsafe_packages…`, `scan_changes_nothing` |
| M03 | Catalog organization and search | M02 | Ready for review | `labels_do_not_change_content…` |
| M04 | Immutable versions and comparisons | M03 | Ready for review | `versions_are_immutable…` |
| M05 | Project decisions and reproducible locks | M04 | Ready for review | `projects_resolve_independently`, `stale_or_tampered_locks…`, `nested_projects…` |
| M06 | GitHub and HTTPS imports | M05 | Ready for review | `github_import_update…`, `https_text…`, plus live reads |
| M07 | Editing, previews and update conflicts | M06 | Ready for review | `edits_are_layered…`, `a_changed_draft…` |
| M08 | Safe Codex apply and recovery | M07 | Ready for review | `apply_rollback…`, `foreign_folders…`, `every_interruption_recovers`. Fresh tasks followed both versions |
| M09 | Codex management plugin | M08 | Ready for review | `plugin_matches_the_cli…`, plus real client. Question asked in a task not run |
| M10 | Usage evidence and privacy | M09 | Ready for review | `activity_is_opt_in…`. Invocations stay unknown |
| M11 | Release candidate and user acceptance | M10 | In progress | Local checks passed. Walkthrough with Ari open |

Use **Not started → In progress → Ready for review → Approved**. Use **Blocked** or **Changes requested** when needed. A changed approved requirement reopens affected checks.

## Stage 1 · Prove the integration and local workflow

### M01 · Test the assumptions first

**Question** — Can Codex discover the intended revision and can a local plugin explain that choice?

1. Record the OS, client and CLI builds, test project scope and permissions. Use a disposable project and an isolated test profile. Avoid the developer's live skills.
2. Prepare two harmless versions of one skill with distinct visible outputs, such as “blue” and “green”. Confirm the original appears in a fresh task. Switch the copy and compare an existing conversation, a new task and a restarted client.
3. Add an identically named fixture in a second test scope. Observe discovery and record whether the two copies can be distinguished. Restore the original.
4. Package one minimal management skill and attempt a fixed local read of a fixture CLI response. Test missing CLI and denied access. Record whether a narrower interface is needed.
5. Run the same two-version scenario using the existing skills CLI in isolation. Compare initial installation, replay of a pin, local modifications, conflict handling and rollback. Decide which parts to reuse.

**Show Ari** a short transcript and this completed matrix. A marker response is evidence for the demonstration only. It does not establish general usage telemetry.

| Test | Expected evidence | Observed |
|---|---|---|
| First version, second version and rollback | File digests, visible name, task result for each | Listed by Codex each time, digest restored. Fresh tasks returned the right word for each of two versions |
| Same conversation versus new task | Note refresh conditions and limitations | New Codex tasks see the change. Existing Codex conversation not run. An open Claude session saw it |
| Duplicate names | Selector result and collision policy | Both listed and not distinguishable. SVM warned in the plan; since 1.1.0 it blocks it |
| Plugin access and denial | Valid project output or documented fallback | Valid project output. A missing binary is reported as a failed server |
| Existing tool comparison | Specific capabilities to reuse or implement | Reuse the folder format. Edits, review and rollback stay in SVM |

- [ ] Record a reproducible discovery and rollback procedure or explain the blocker.
- [ ] Decide the plugin access method, supported environment and CLI runtime. If the intended integration fails, review a revised scope before proceeding.
- [ ] Remove test fixtures and confirm the original environment is unchanged.

### M02 · Bring in your first skill · R01

1. Create the CLI skeleton, isolated home option, fixture directory and test harness. Implement plain text, Markdown, stdin, manual entry and standard local folder readers.
2. Add metadata prompts, validation, staging and read-only scanning of an explicitly selected directory. Include an AI-authored text fixture.
3. Save an immutable candidate only after review. Show skipped files and cancel cleanly.

**Demo** — Import a plain checklist, inspect the proposed SKILL.md, cancel, then repeat and save. Scan a folder containing two existing skills. Try an invalid name and an unsupported script bundle.

- [ ] The plain checklist retains all instructions. A standard folder preserves its reviewed structure.
- [ ] Cancellation creates no installed skill. Originals and discovery paths stay untouched.
- [ ] Malformed or unsupported material produces a clear diagnostic and executes nothing.

### M03 · Find and organize skills · R02

1. Add stable IDs, titles, category, tags, origin details and list, search and info commands.
2. Define how duplicate titles and names from different sources are displayed. Add structured output for the future plugin.

**Demo** — Import two similarly named skills, label one “Backend Review”, filter by Engineering and search by an API tag. Restart the CLI.

- [ ] Both records remain distinguishable after restart. Renaming the title leaves instructions, ID and version untouched.
- [ ] Empty results and ambiguous selections explain what to do next. Human and structured output agree.

**Review checkpoint** — Can you find the right skill without remembering its filename?

## Stage 2 · Make selection and editing predictable

### M04 · Manage versions · R03

1. Store two labeled revisions plus an unversioned local revision. Add history, comparison, selection and offline restoration of a previous selection.
2. Detect exact duplicates and label collisions. Keep a stable reference to every approved revision.

**Demo** — Compare v1 and v2, select v2, restore v1 offline, then attempt to import different bytes as v1.

- [ ] The original and restored inventories match byte for byte. Repeated identical content adds no duplicate payload.
- [ ] A conflicting label cannot replace history. A local label is distinguishable from a publisher release.

### M05 · Resolve project environments · R04

1. Implement initialization, global defaults, project pins, enable and disable rules, explanation output and a portable lock.
2. Create isolated projects A and B. Pin A to v1, use v2 in B and change the global default. Test a fresh project C.
3. Add frozen restore, stale-lock diagnostics and checks for external manifest changes.

**Demo** — Switch folders, inspect each selection, disable the skill only in B and replay A's lock from a verified cache.

- [ ] A stays pinned and B stays disabled. C receives the intended default. No command writes into an unrelated project.
- [ ] A missing revision or inconsistent lock gives a specific error. A frozen restore never silently downloads a replacement.
- [ ] The explanation shows which rule won and distinguishes desired state from deployed state.

### M06 · Add remote sources · R05

1. Support a public GitHub repository with a chosen directory and ref, plus a direct HTTPS text URL. Use deterministic fixture responses for repeatable checks.
2. Record sanitized origin, commit where applicable, file inventory, digest and supplied attribution. Add explicit check and update previews.
3. Test changed branches, unexpected redirects, unavailable sources, timeouts, excessive size and ambiguous package selection.

**Demo** — Import one skill from a two-skill repository, move the fixture branch to a new revision, preview the update and decline it. Reopen the original offline.

- [ ] The selected directory and exact original remain available. A direct text URL works without a Git repository.
- [ ] No remote input runs automatically. A failed download changes no approved selection or deployed file.
- [ ] Diagnostics, locks and logs expose no embedded credentials. Live checks are reported separately from fixture results.

### M07 · Edit while preserving the original · R06

1. Add draft, diff, save, cancel and one-task rendering. Render source, user edits and project edits in that order.
2. Preview a clean upstream update and a conflicting update. Preserve all three inputs for manual resolution.
3. Verify an edited draft can be resumed after a restart. Reject approval if the previewed bytes changed.

**Demo** — Add a personal logging rule and a local inference rule for project B only. Preview the effective instructions in A and B. Trigger a conflict, cancel, then resolve it.

- [ ] A contains only the personal rule. B contains both. Temporary rendering changes neither lock.
- [ ] A conflict cannot silently discard a rule. The original snapshot and last working version remain retrievable.
- [ ] The output distinguishes saving a draft, selecting an edit and applying it to Codex.

**Review checkpoint** — Would you trust the preview enough to apply the selected instructions to a real project?

## Stage 3 · Connect Codex and verify recovery

### M08 · Apply, undo and recover · R07, R10

1. Build a Codex plan showing target paths, final instructions, ownership, approvals and removals. Include only reviewed outputs.
2. Add project locking, recoverable writes, journal, verification, drift detection, rollback and safe disable or uninstall.
3. Interrupt the operation at each write boundary in isolated tests. Test a second writer, unexpected links, disk failure, stale plans and a manually edited export.

**Demo** — Apply a reviewed v1 to a disposable project, verify in Codex, apply v2, restore v1 offline and disable it. Repeat with a foreign folder and a manual change.

- [ ] Each clean deployment matches the reviewed output. Reapplying the same plan makes no changes.
- [ ] No unrelated file is replaced. Manual changes can be saved as a draft. All interrupted operations recover or safely stop on unexpected changes.
- [ ] A fresh task demonstrates the restored behavior. Record any necessary refresh or restart.

### M09 · Inspect from the Codex plugin · R08

1. Package the management workflow using the access method demonstrated in M01. Declare supported client and CLI versions.
2. Support “Which version is selected?”, “Why?” and “What would change?” using validated read operations.
3. Test the wrong directory, a missing binary, denied permission, incompatible output and stale evidence. Include an uninstall path.

**Demo** — Ask the plugin and CLI the same question with v2 selected but v1 deployed. Disable access and ask again.

- [ ] The plugin identifies the project and reports both revisions correctly. Unsupported access is visible and has a usable CLI fallback.
- [ ] The management workflow exposes no mutation operation. Imported instructions cannot supply arbitrary command arguments.
- [ ] A real supported client demonstration is attached before calling the plugin integrated. A fallback alone does not pass this checkpoint.

### M10 · Show usage accurately · R09

1. Add opt-in local events for selection, successful apply, rollback and supported observations. Keep recovery records separate.
2. Provide per-project and per-skill history, time filters, export, disable and clear. Add invocation counts only if demonstrated with a reliable signal.
3. Check sensitive-data redaction and whether the same event can be counted twice.

**Demo** — Select twice and apply once. Show the resulting history. Demonstrate the unknown invocation state, disable recording, perform an action and clear the prior history.

- [ ] Counts match captured events. Unknown usage does not display as zero. No prompt bodies or credentials appear in exports.
- [ ] Opt-out prevents new optional events. Clearing activity does not affect rollback or lock resolution.

## Stage 4 · Decide whether to release

### M11 · Reproduce a real workflow · R01–R10

1. Run the complete acceptance scenario below using a clean test profile. Test migration from the previous development schema and restore a backup in a separate location.
2. Run CLI unit, integration, end-to-end, failure and performance checks. Record OS, toolchain, exact revision, test fixtures, results and any skipped checks.
3. Prepare a local release candidate with install, upgrade, troubleshoot, rollback and removal instructions. Show the compatibility matrix and unresolved limitations.

**Final walkthrough for Ari**

- [ ] Create or import a skill, categorize it and find it again.
- [ ] Select two revisions across two projects, then customize only the second.
- [ ] Preview a GitHub update, reject one conflict and keep the previous working copy.
- [ ] Apply one reviewed selection. Confirm the plugin explains the exact state.
- [ ] Restore an older version offline and reproduce the same output in a clean project.
- [ ] Inspect usage, verify unknown states and remove only managed exports.

**Engineering release checks**

| Check | Planned threshold | Result |
|---|---|---|
| Correctness and isolation | All critical journeys pass, zero cross-project writes or unapproved execution | Passed |
| Recovery | Every injected interruption accounted for, zero lost approved revisions or unrelated files | Passed for process interruption |
| Reproduction | Matching effective digests on two clean restores with available inputs | Passed |
| Local responsiveness | Proposed warm p95 under 250 ms for list and current, 50 runs each with 100 skills × 5 revisions | Passed, p95 below 5 ms |
| Efficiency | Record cold start, peak memory and disk usage. Repeated identical payloads do not duplicate bytes | Recorded, except a true cold start |
| Integration | Named Codex client and version, fresh-task demonstration, plugin output matches CLI | Passed. Named clients, fresh tasks, and plugin output matches the CLI |
| Privacy | Opt-out, redaction and clear-history tests pass | Passed |

**Release decision** — approve for personal use, request fixes, or hold. Public packaging, pushing changes to a remote and publishing are separate actions.

## Progress report to reuse after every milestone

~~~text
Milestone and outcome
Status and date
Revision / branch / changed files
Requirements covered
Decisions changed and reasons
How to reproduce in an isolated project
Expected result → actual result
Tests passed / failed / blocked / not run
Evidence links or short transcript
Important failure demonstrated
Known risks and user-visible limitations
How to undo this change
Reviewer decision and requested changes
Next milestone proposed
~~~

## Backlog after the first release

| Order | Candidate | Condition for starting | Review demonstration |
|---|---|---|---|
| 1 | Second agent adapter — Claude Code built, ready for review | Pick a client and verify its native format and discovery behavior | One lock produces equivalent reviewed instructions in both clients. Covered by `agents_are_independent`. |
| 2 | Profiles and composition | Repeated sets of skills appear in real projects | Switch a whole profile, preview conflicts and undo the set. |
| 3 | Additional Git sources, private repositories and archives | Agree on credential handling and extraction limits | Import an approved bundle while rejecting unsafe paths and keeping secrets private. |
| 4 | AI authoring and suggestions | Decide model, privacy boundary and cost budget | Compare generated edits, reject them and show no persistent change. |
| 5 | Dashboard and evaluation | CLI workflows and activity semantics are stable | Compare versions, inspect evidence and review test outcomes visually. |
| 6 | Sharing and distribution | Define ownership, licensing, signing and support responsibilities | Reproduce a shared skill on a second machine and revoke a compromised release. |

Reorder this backlog using evidence from the first pilot. No calendar estimates are committed before the integration experiment establishes the work involved.
