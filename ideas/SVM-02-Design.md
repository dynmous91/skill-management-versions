# SVM | Proposed system design

> **Historical proposal**, written before development and kept as it was. The tool now exists: see the [README](../README.md) for how it works, and the [evidence and known deviations](../docs/stabilization-evidence.md).

**Review B · Draft 0.1 · 29 December 2026**  
Companion to [Product analysis](SVM-01-Analysis.md) and [Roadmap and review log](SVM-03-Roadmap.md). This is the original proposal. SVM has since been built; the [README](../README.md) describes the actual commands, and the [test evidence](../docs/compatibility.md) records where Codex behaved differently, such as the plugin layout. The confirmed sequence is a local CLI with a Codex plugin first, followed by other agents.

## 1. Product contract

A developer can keep a trusted version of a skill, modify it for one project, inspect the final instructions and undo the change. The CLI owns the local state. A small Codex plugin helps the user inspect that state. The first version uses local files and requires no background service.

### What the developer would see

~~~text
$ svm current backend-engineering --explain

Project       meal-planner
Selection     2.0.0   project pin
Origin        example/skills   skills/backend   commit 81ac…  (illustrative)
Edits         user revision 3   project revision 2
Applied       1.4.0   clean
Pending       update to 2.0.0 plus both edits
Codex         discovery unverified   invocation unknown
Next          svm plan --agent codex
~~~

The pending row matters. Selecting a revision updates the desired state. Only applying a reviewed plan changes the files that Codex can discover. Display a separate warning when a file on disk differs from the last successful apply.

## 2. Responsibilities and boundaries

~~~text
Developer ── commands ──► Local CLI ◄── read-only calls ── Codex management plugin
                            │
              ┌─────────────┼─────────────────┐
              ▼             ▼                 ▼
         Importer       Resolver          Apply / recover
       and validator   and editor          Codex adapter
              │             │                 │
              ▼             ▼                 ▼
        Staged input   Private catalog    Project .agents/skills/
                       and snapshots      managed folders only
                            ↕
                   Project manifest + lock
~~~

| Component | Responsibility | Boundary |
|---|---|---|
| Command layer | Parse commands, prompt at review points, emit structured results | Never run text supplied by a skill as a command. |
| Source readers | Read a local path, stdin, GitHub tree or HTTPS text into staging | No install hooks, dependency fetching, recursive submodules or implicit activation. |
| Validator | Produce inventory, diagnostics, origin and proposed metadata | A valid format says nothing about the intent of the instructions. |
| Catalog | Store identity, immutable revisions, personal labels and history | User-private files. Never reuse a source file as the writable draft. |
| Resolver | Read explicit inputs and determine the exact desired result | Deterministic with no downloads. Explain choices and failures. |
| Editor | Create drafts, compare or reconcile versions and render final bytes | Never replace immutable snapshots. Unresolved conflicts prevent apply. |
| Adapter | Inspect target paths, build a plan, apply and verify owned files | Agent-specific discovery rules stay here. No blanket directory cleanup. |
| Plugin | Explain selection, effective content differences and observed status | Read-only workflow in v1. Host permissions still govern access. |

## 3. Data ownership and storage

~~~text
~/.svm/
  catalog.sqlite             private metadata, local approvals and indexes
  objects/<digest>/          immutable files and edit revisions
  work/<draft-id>/           drafts outside discovery locations
  transactions/<id>/         recovery journal and backup references
  config.toml                local defaults and privacy settings

<project>/
  skills.toml                human intent and exact project selections
  skills.lock                resolved, portable inputs and output digests
  .agents/skills/<name>/     reviewed generated skill folder for Codex
    SKILL.md
    references/              only when included and reviewed
~~~

Proposed paths are configurable for isolated tests. Keep machine-specific absolute paths, local approval decisions, credentials and activity history out of shared manifests. Warn before generating files in a tracked directory. Show the affected paths and suggested ignore rules. Never change Git tracking automatically.

| Record | Identity and fields | Rule |
|---|---|---|
| Skill | Stable local ID, portable alias, upstream name, title, category, tags, source ID | Alias must be unique in a project. Titles can change independently. |
| Source | Kind, sanitized locator, selected subpath, requested ref, attribution and license when supplied | Preserve origin on a fork. An unverified author claim stays labeled as supplied. |
| Revision | Skill ID, immutable revision ID, optional upstream label, resolved commit when available, content digest and inventory | Same source, subpath and bytes reuse content. Preserve distinct origins and labels. Reject a conflicting label until explicitly resolved. |
| Edit | Scope, base digest, parent edit, patch digest and draft status | A project edit targets the rendered user layer. Rebase in order. |
| Selection | Scope, skill ID, exact revision and enabled flag | A local disable masks a default. Absence permits inheritance until locked. |
| Lock entry | Source identity, base, ordered edit digests, renderer version, exported name and final digest | Captures all inputs needed to verify a result. A digest alone cannot reconstruct a missing file. |
| Deployment | Project ID, adapter, path, expected digest, plan and previous generation | Required to replace or remove a managed file. Ownership must match the local record and current bytes. |
| Activity | Event ID, timestamp, operation, skill and revision IDs, local project alias, result and evidence type | Optional usage data is independent of required rollback records. |

**Identity example** — Two sources may both contain a folder named backend-engineering. Assign separate catalog identities. Ask the user to choose a distinct export name, then preview the matching folder and frontmatter change. Preserve the original in storage. Renaming a display title never rewrites a skill.

### Proposed manifest and lock excerpt

~~~toml
# skills.toml
schema = 1

[skills.backend-engineering]
source = "github:example/skills"
path = "skills/backend-engineering"
version = "2.0.0"
enabled = true
project_edit = "edits/backend-local.patch"
~~~

~~~toml
# skills.lock — abbreviated values for explanation only
schema = 1

[skills.backend-engineering]
commit = "<full-commit-id>"
base_digest = "<digest-of-reviewed-tree>"
edits = ["<user-edit-digest>", "<project-edit-digest>"]
renderer = 1
export_name = "backend-engineering"
output_digest = "<digest-of-rendered-tree>"
~~~

A hand-edited manifest makes an inconsistent lock stale. Explicit selection commands update intent and lock together under a journal. A frozen restore verifies the lock and refuses unresolved inputs. A collaborator can supply approved edits in a shared folder or a portable bundle. Personal edits remain private until explicitly included. Never substitute the collaborator's own defaults for missing inputs.

## 4. Workflows and rules

### A. Import, normalize and organize · R01, R02, R05

1. Determine the input type. For ambiguous formats ask the user. Read a bounded copy into private staging. A scan lists candidates without importing any.
2. For a repository, list candidate skill directories and require a selection if several exist. Resolve a named branch or tag to a commit before reading its contents. For a direct URL record a sanitized final URL and content digest. Preserve the source bytes for comparisons.
3. For a plain text or Markdown note, propose a name from the filename and collect a meaningful description. Keep body text intact. For a standard bundle validate the directory, frontmatter and referenced files against the [Agent Skills specification](https://agentskills.io/specification). Report invalid metadata instead of guessing how to repair it.
4. Show a complete file list, origin, metadata, unsupported assets, warnings and diff. A missing publisher version becomes a local revision such as r1. It is never represented as an official release.
5. Save a reviewed snapshot. Imported content starts disabled. Unknown bundles remain in staging or are discarded. A user can explicitly create a separate instruction-only derivative after reviewing missing functionality.
6. Category and tags are catalog fields. Filtering by category, title or tag leaves content hashes, approvals and locks unchanged.

~~~text
svm create --interactive
svm import ./release-checklist.txt
svm import ./engineering/SKILL.md
svm import --stdin
svm scan --from codex
svm import github:example/skills --path skills/backend-engineering --ref main
svm import https://example.org/review.md
svm label backend-engineering --title "Backend Review" --category Engineering --tags api,review
svm list --category Engineering
~~~

### B. Select versions and control scope · R03, R04

- Resolve a configured project root explicitly or use the nearest initialized parent inside the repository. Print the root and reject ambiguous roots. No automatic changes on directory entry.
- An explicit project choice or disable wins over the global default. A frozen project keeps the previous resolution until the owner asks to refresh it. A new global default only affects unlocked selections and explicit refreshes.
- One-task preview renders an alternate set of instructions to an explicit output or stdout. It never changes project files and makes no claim that Codex consumed the text.
- Require one exact revision per exported name. Fail on missing, ambiguous or unapproved content. Never fall back to a newer release.
- A rollback restores the previous successful project generation including selections and edit references. Preview the effect, recheck ownership, then apply it as a new recorded generation. Preserve the superseded one.

~~~text
svm init
svm versions backend-engineering
svm global backend-engineering@1.4.0
svm use backend-engineering@2.0.0 --project
svm disable backend-engineering --project
svm enable backend-engineering --project
svm current --explain
svm render backend-engineering@1.4.0 --once
svm restore --frozen --offline
~~~

### C. Customize and update · R06

Render in this order — source snapshot → personal edits → project edits → validated export. Each stored edit is rooted in exact base bytes. A title-only change bypasses the renderer.

~~~text
svm edit backend-engineering --project
svm diff backend-engineering --effective
svm save backend-engineering --project
svm check backend-engineering --upstream
svm diff backend-engineering --upstream
svm update backend-engineering --preview
~~~

An update stages a candidate. Compare the prior base, local result and incoming base. Reapply personal edits first and project edits second. If a line changed on both sides, keep the candidate in a draft and show all three versions. Require review even after a clean merge because text can contradict itself without overlapping lines. Cancel leaves the current lock and deployed folder unchanged. Saving a reviewed candidate updates desired state only.

**Example** — A project adds “Use a local inference service for tests.” An upstream update adds a logging section. The preview should contain both. If upstream instead requires sending test inputs to a hosted service, flag that concern for the reviewer. Text merging alone cannot reliably detect this conflict.

### D. Apply, detect drift and recover · R07, R10

~~~text
svm plan --agent codex
svm apply --plan <reviewed-plan-id>
svm doctor --agent codex
svm rollback --project --preview
svm recover
~~~

1. The plan lists creates, replacements, removals, pending conflicts, hashes, target root and adapter version. Bind approval to those exact inputs. A dry run never mutates target files.
2. Check visible duplicate names and owner records. Inspect target paths without following unexpected links. Block on a foreign directory, local drift, inconsistent lock or changed input. Offer to capture manually edited bytes as a new draft.
3. Acquire a project write lock and recheck the plan. Stage verified output on the target filesystem outside agent discovery. Journal intended operations and backup locations before replacing anything.
4. Replace one folder at a time with recoverable renames. Verify each output, record the successful generation and finalize the journal. Multiple folders and SQLite do not share one filesystem transaction. Another reader might see interim changes. Recommend avoiding a live task during apply.
5. After interruption, inspect the journal and compare actual hashes with old and new inventories. Finish a fully verified generation or restore the old one. Stop on unexpected third-party edits and show the recovery path. A retry of an already complete plan reports no changes.
6. Disabling removes only a clean owned export on the next apply. Uninstall previews affected projects and refuses to destroy revisions still needed by locks or recovery. No automatic garbage collection in v1.

### E. Codex plugin and activity · R08, R09

Use a management plugin with a portable root plugin.json and a bundled management skill. Distribute it locally for testing. Keep the managed project skills in their own folders. The plugin's version and each managed skill's version can change independently.

| User asks | Proposed plugin behavior |
|---|---|
| “Which backend skill is this project using?” | Request validated structured output from the installed CLI for this project. Show desired, deployed, observed and unknown fields separately. |
| “What would change if I switch?” | Ask for a read-only preview and summarize the affected paths and instruction differences. |
| “Please activate it.” | Show the precise CLI review and apply steps. Management writes remain outside the plugin in v1. |
| “How often did Codex use it?” | Show verifiable events with their time window and source. If invocation evidence is absent, say so. |

A skill prompt cannot enforce a permission boundary. Limit the integration to a fixed set of read operations and validated identifiers. Verify the CLI path, schema version and working directory. Never interpolate imported text into a shell. Where host access is denied, return a copyable command and label the state unavailable. If read-only enforcement requires a narrow local tool interface, evaluate a local MCP server during M01 before expanding the plugin.

| State | Minimum evidence | Does it prove invocation? |
|---|---|---|
| Cataloged | Local record and verified object | No |
| Selected | Effective project resolution | No |
| Applied | Current on-disk tree matches the recorded deployment | No |
| Discovered | A dated observation from the target client, scoped to its version and project | No |
| Invoked | A supported signal tied to a particular skill and task, with its origin stated | Only for that observed invocation. It does not prove compliance. |

Do not infer usage from file access, an apply count or the model's assertion. If no trustworthy signal exists, show “unknown” and omit invocation rankings. Invalidate stale observations on content or context changes. Keep optional history local and off by default. Provide enable, inspect, export and clear operations. Exclude prompts, file contents, raw home paths, secrets and token-bearing URLs.

## 5. Failure contracts and quality controls

**CLI contract** — human-readable output by default. Proposed --json output carries schema version, operation, project alias, desired and applied revisions, observation source, warnings, result and suggested next command. Distinguish success, invalid input, unresolved selection, review required, conflict, I/O failure and unsupported integration with documented stable codes. Noninteractive commands stop when a required decision is missing.

| Failure | Expected behavior |
|---|---|
| Oversized, invalid or ambiguous input | Reject before activation. Show the path and corrective action. Bound file count, bytes, recursion and network time. |
| Remote redirect, credentials or unexpected network destination | Accept public HTTPS only in v1. Reject embedded secrets and local/private destinations, revalidate redirects, and limit retries to safe reads. |
| Imported executable, external link or tool request | Hold for review outside discovery. No automatic permission propagation. Reject traversal, symlinks, special files and case-colliding paths. |
| Disk full, competing writer, invalid database schema | Stop, preserve backups and return recoverable details. Block writes while migration or recovery remains unresolved. |
| Missing local cache | Report exact missing input. Only an explicit fetch can use the network. Verify before reuse. |

## 6. Technology and operations

| Decision | Proposed choice and reason | Tradeoff and revisit condition |
|---|---|---|
| CLI runtime | Rust with a command parser, typed serialization and SQLite bindings. A single local binary simplifies repeat installation. | TypeScript could shorten initial iteration for a Node-oriented team. Reassess after the compatibility check, before M02. |
| Storage | SQLite metadata plus immutable content files, with TOML for portable settings | File-only storage simplifies inspection but requires custom indexing and concurrency handling. A journal still must coordinate filesystem work. |
| Integration | Native project skill directories and a small plugin | Local behavior depends on host support. Add a tool server only if the minimal interface cannot meet the read contract. |
| Network and hosting | Public GitHub and HTTPS readers on explicit request. No daemon or hosted database. | No automatic team sync. Runtime cost is local disk, CPU and optional downloads. CI, distribution and any future model costs require separate estimates. |

**Build and release** — pin toolchain and dependencies. CI should check formatting, linting, unit tests, fixture imports, CLI integration, recovery and packaging. Test macOS on a supported runner. Keep live client tests separate and record exact versions. Produce versioned artifacts, checksums, installation instructions and a compatibility matrix. Sign or verify distribution artifacts before broader release. Publishing is a separate decision.

**Operations** — the maintainer owns the CLI, schema migrations and adapter compatibility. The developer owns local source trust and backups. Back up the private catalog, referenced objects and project configuration before a migration. Test restoration into a clean directory and keep an older compatible binary. A backup on the same disk covers accidental changes only. A separate backup is needed for device loss.

**Verification budget** — use 100 skills with five revisions each for the initial local benchmark. Record cold latency, warm p95 over 50 runs, peak memory, storage growth and failure counts. Aim for warm list and current under 250 ms at p95. Verify zero network calls on cached reads, zero unapproved file changes and exact offline rollback. These targets are proposed and unmeasured. Review them alongside the full scenario checklist in the roadmap.

## 7. Decisions to revisit after the first experiment

- Can the local plugin call a trusted CLI with project context and return structured output? If access is unavailable, label the fallback and hold the integrated release for review.
- Can a fresh Codex task discover the changed skill reliably? Record behavior for an existing conversation separately.
- Can an existing installer be reused without bypassing preview, ownership and rollback? Document the observed difference before deciding.
- Is the working name available without colliding with a command already on the target system? Check before packaging.

**Interface references** — [Agent Skills specification](https://agentskills.io/specification), [Codex skill discovery](https://learn.chatgpt.com/docs/build-skills), [plugin packaging](https://developers.openai.com/plugins/build/plugins), [hook reference](https://learn.chatgpt.com/docs/hooks). This design describes proposed SVM behavior, not a guarantee from those platforms.
