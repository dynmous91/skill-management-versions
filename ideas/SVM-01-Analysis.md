# SVM | Product analysis and decisions

> **Historical proposal**, written before development and kept as it was. The tool now exists: see the [README](../README.md) for how it works, and the [evidence and known deviations](../docs/stabilization-evidence.md).

**Review A · Draft 0.1 · 29 December 2026**  
Owner of product decisions — Ari. Scope confirmed — local CLI with a Codex plugin first, other agents later. SVM is a working name. No implementation, installation or runtime test has taken place.

**Review order** — [Analysis](SVM-01-Analysis.md) → [Proposed design](SVM-02-Design.md) → [Roadmap and review log](SVM-03-Roadmap.md). Each document can also be read separately.

## 1. What should a developer be able to trust?

Imagine two projects using the same backend engineering skill. In the market data project, you keep the version that already works. In the meal planner, you try a newer version and add a rule about local inference. When the author updates the skill, you need to see exactly what changed, keep the local rule, and undo the update in one project without touching the other.

The first release succeeds if you can answer four questions from a project directory.

1. Which skill revision did I choose, where did it come from, and why did this project select it?
2. What instructions will Codex see, including my edits?
3. What evidence do I have that Codex could see or actually invoked this skill?
4. Can I restore the last working copy without downloading anything or losing my work?

This is the useful part of the nvm and pyenv analogy. The manager can select a version deterministically. An agent still controls which instructions enter a task and how it follows them.

## 2. Starting point and stakeholders

The starting materials are your requirements and the current public interfaces listed below. The two projects above are illustrative. No private skills, repository contents, usage logs or production statistics were inspected. There is no measured baseline for time saved or failure rates.

| Person | Current question | What a good result looks like |
|---|---|---|
| Developer using several projects | Did yesterday’s edit affect another project? | One command explains the version and scope, and a comparison shows exactly what changed. |
| Skill author | Will synchronization erase my changes? | The original, edits and next upstream candidate remain independently inspectable. |
| Reviewer | What will an imported file put into the agent’s context? | A file inventory, full instruction diff, warnings, source revision and explicit decision appear before activation. |
| Teammate joining a project | Can I reproduce your setup? | An exact lock and available inputs produce the same bytes, or a precise missing-input error. |
| Plugin maintainer | Which client behavior can we support? | A compatibility record states the client build, observed behavior, limitations and fallback. |

### Existing tools and the build decision

| Option | What it already offers | Work left for this product | Cost or risk |
|---|---|---|---|
| Codex native folders, skill installer and Git [1] | Discovery, installation, ordinary history and manual edits | Connect provenance, local variants, review and rollback across projects | Lowest setup cost. People must reconcile copies themselves. |
| Extend or wrap the existing skills CLI [4] | Multi-agent installation, updates and commit-backed locks | Test whether its lock and installation behavior can preserve separate drafts and approval history | Less integration work if compatible. Changes in its storage format could affect the wrapper. |
| Own a small local catalog and use standard skill folders [1–3] | Direct control of previews, versions, edits, selection and recovery | Build import, locking and a small adapter. Validate each supported client. | More maintenance. Easier to isolate user changes from upstream updates. |

**Recommendation for review** — reuse the open skill format and native Codex discovery. Own the review history, local edits and project resolution. During the first technical check, compare one real install and rollback workflow against the existing CLI. Reuse it where it satisfies the same ownership guarantees. A public registry would add hosting and moderation work before we know whether the local workflow is useful.

## 3. Decisions that affect the product

Except for the delivery sequence, the following defaults are proposals. Mark each as accepted, changed or deferred in the roadmap. Review D1–D6 before feature development.

| ID | Concern | Proposed decision | Consequence or alternative |
|---|---|---|---|
| D1 | What does “use” mean? | Separate cataloged, selected, applied, discovered and invoked. Count only evidence we can capture. | A useful activity history is possible even if invocation totals remain unknown. |
| D2 | What does “edit while using” mean? | Edit a draft, preview the exact result and apply for the next task. Allow a one-task instruction export with no persistent change. | A running conversation can retain old instructions. Test live refresh separately and show when a fresh task is needed. |
| D3 | Who owns each version? | Keep immutable source snapshots, separately versioned user and project edits, and a lock of the combined result. | More storage than overwriting a file. Metadata changes alone never change instructions. |
| D4 | How far does a change reach? | Default to one initialized project. A global default supplies a starting selection. Only an explicit apply writes to an agent directory. | No automatic writes on entering a folder. Existing locks stay stable until explicitly updated. |
| D5 | What may imported content do? | Review exact bytes before they become discoverable. Start with instruction files and reviewed supporting text. Quarantine executable or unsupported bundles. | Some existing skills can be inventoried but cannot be activated intact in the first release. Never silently remove required files. |
| D6 | What is the first supported environment? | Local macOS CLI, a project-scoped Codex skill and a read-only management plugin. Use temporary test projects for development. | Confirm the actual client version and access model early. Linux, Windows and other agent guarantees require separate evidence. |
| D7 | Where should data live? | Private local catalog and activity history. Share portable manifest and lock only by choice. | Private source files and personal edits require an explicit transfer for team reproduction. |
| D8 | What is AI’s role? | Import AI-authored text and existing skill bundles as ordinary inputs. Defer AI-generated suggestions until preview and approval are reliable. | The first release needs no model credentials or paid API for local management. |

## 4. Requirements and evidence of completion

The IDs below follow each requirement through design and development. All checks are planned. M numbers refer to the roadmap.

| ID | Required capability | Acceptance example | Milestone |
|---|---|---|---|
| R01 | Create manually, paste text, import UTF-8 Markdown, text or a skill folder, and discover existing local skills | An ordinary note becomes a valid candidate after confirmation. Scanning changes no source files. | M02 |
| R02 | Organize by display title, category and tags | Rename and filter a skill while its stable ID, history and effective content stay unchanged. | M03 |
| R03 | Keep multiple versions, compare, select, pin and roll back | Switch between two known revisions offline. A reused label with different content cannot overwrite history. | M04 |
| R04 | Set defaults, project selections and explicit enable or disable rules | Two projects resolve different revisions. A project disable survives a default change. | M05 |
| R05 | Add GitHub and direct HTTPS sources, inspect updates and retain origin | Select one directory in a repository. A moving branch cannot silently change a lock. | M06 |
| R06 | Customize instructions before use and reconcile upstream changes | Preserve a project rule during an unrelated update. Conflicting edits pause for a human choice. | M07 |
| R07 | Apply, check and remove a managed Codex copy safely | Verify the intended skill in a fresh task. An existing unmanaged copy survives installation and uninstall. | M01, M08 |
| R08 | Offer a Codex plugin for management | Ask which version is selected and why. The answer matches the CLI, or the plugin clearly reports unavailable access. | M01, M09 |
| R09 | Track activity with a privacy control | Selection and deployment appear separately. Missing invocation evidence displays “unknown”. Clearing history leaves the lock intact. | M10 |
| R10 | Recover, reproduce and upgrade | Rebuild an exact project in a clean location from available inputs. An interrupted update preserves recoverability. | M08, M11 |

### What is deliberately later

- **Additional sources** — arbitrary Git servers, SSH/private credentials, ZIP and vendor-specific exports. Record the format and threat model for each. An unspecified “AI skill” file extension needs a real example before claiming support.
- **Automation** — profiles, dependency ranges, conflict resolution, scheduled checks and bulk updates. Show the complete set of changes before a batch action becomes available.
- **Other clients and interfaces** — a second agent adapter, desktop dashboard, cloud synchronization, collaboration and publication. Add each after the local workflow has evidence.
- **AI assistance** — generate, categorize, improve, analyze, merge or evaluate a skill. Require a visible diff and permission before sending private material to any external model.

## 5. Walk through the difficult cases

| Situation | Expected behavior | What to review |
|---|---|---|
| A file has no name, version or description | Ask for a usable name and description. Offer a local revision label and preserve the bytes. | Can an author distinguish a local revision from an upstream release? |
| Two authors publish a skill with the same name | Keep distinct source identities. Block ambiguous export until one is renamed or excluded. | Can either author’s copy be recovered unchanged? |
| An update touches a line you customized | Show old base, local version and new base. Keep the working selection until resolution. | Can you cancel without losing the draft? |
| A project arrives with a lockfile from another person | Parse it as untrusted data. Preview sources and changes before any download or write. | Does opening a repository leave the machine untouched? |
| The user edits the generated file by hand | Detect drift and offer capture as a draft, backup or cancel. | Would an ordinary update destroy that edit? |
| A plugin cannot reach the CLI | State that the result is unavailable and offer the precise local read command. | Is the last known state clearly distinguished from current evidence? |
| A skill was removed upstream | Keep approved local snapshots and show the failed update. | Can the previous selection still be restored offline? |

## 6. Risk and feasibility review

Priority reflects the impact of a failure, not a measured probability.

| Priority | Risk and impact | Control to prove | Release consequence |
|---|---|---|---|
| Critical | Imported instructions or files lead to unintended execution or disclosure | Inert staging, review of the full package, no automatic scripts or tool grants, explicit content-bound approval | Block affected importer or export on failure. Text review cannot guarantee safe model behavior. |
| Critical | A partial write destroys edits or another tool’s files | Ownership records, drift checks, journal, backup and recovery after interruption | Block all mutation releases until loss tests pass. |
| High | “Active” misleads users about the actual session | Separate observed state from requested state. Test duplicate names and stale sessions. | Remove any unverified claim from UI and documentation. |
| High | Private prompts, tokens or paths leak through logs and commits | Local minimal events, redaction tests, portable source aliases and export preview | Block sharing or telemetry on failure. |
| High | Version labels, moved tags or different overlays select different bytes | Pin resolved inputs and output digest. Require review on mismatch. | Block silent fallback to latest. |
| Medium | Existing tools already solve enough of the problem | Compare one end-to-end case before implementing overlapping code | Reduce scope to missing review and customization features if justified. |
| Medium | Large local catalogs make everyday use slow | Index metadata, avoid network on local reads, measure command latency and disk use | Revise the storage approach if it misses the agreed budget. |

## 7. Proposed success criteria

These are review targets for a single developer on a local machine. Confirm the workload after collecting a baseline. No benchmark has been run.

| Outcome | Workload and method | Proposed pass condition and reason |
|---|---|---|
| Clear selection | Ask a reviewer to explain two projects using only the status output | Correct revision, scope and pending changes in both. This is the core product promise. |
| Safe import | Local, remote, malformed, duplicate and unsupported fixtures | Zero automatic execution, unapproved exports or mutations of original files. |
| Reproducibility | Rebuild the same approved lock in two clean directories | Identical effective file inventories and digests. Missing inputs produce an explicit failure. |
| Recovery | Force interruption at every persistent write boundary, then recover offline | No lost approved revision or unrelated file. Recovery yields a complete old or new state, or safely stops on external drift. |
| Responsiveness | Initial trial with 100 skills × 5 revisions, 50 warm runs per command, report machine and cold start separately | Proposed p95 under 250 ms for local list and current, so repeated terminal checks feel immediate. Review against the baseline. |
| Resource cost | Same trial plus repeated identical imports | Record peak memory and disk growth. Repeated bytes add no duplicate payload. No hosted service or network required for cached reads. |
| Evidence quality | Compare known CLI actions with history, then disable recording | All recorded events match their source. Unknown agent activity stays unknown. No optional events while disabled. |

## 8. Review A outcome

Approve, revise or defer each decision in the roadmap. The first development experiment should test whether Codex can show the intended version without confusing a second copy, and whether the plugin can report the same state as the CLI. If either fails, revisit the integration before building a large package manager.

### Evidence used

1. [OpenAI · Build skills](https://learn.chatgpt.com/docs/build-skills) — local search locations, duplicate names, discovery, refresh and configuration.
2. [OpenAI · Package your plugin](https://developers.openai.com/plugins/build/plugins) — portable manifest, management skill packaging and local marketplace testing.
3. [Agent Skills specification](https://agentskills.io/specification) — skill directory structure and required metadata.
4. [Vercel Labs · skills CLI](https://github.com/vercel-labs/skills) — existing install, update and lock behavior to compare.
5. [OpenAI · Hooks](https://learn.chatgpt.com/docs/hooks) — review event coverage against the target client before claiming invocation counts.

These sources describe public interfaces. Only a later compatibility test can establish the behavior of a particular installation.
