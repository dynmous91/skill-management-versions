# Compatibility and test evidence

This records the v1.0.0 baseline. Results for the 1.1.0 candidate are in [stabilization-evidence.md](stabilization-evidence.md). Where they differ, the newer document applies: duplicate names now block a plan instead of causing a warning, and Claude Code matches a skill by its declared name as well as its folder.

Recorded 29 December 2026 on macOS 26.5.2, arm64, Rust 1.89.0. The Codex client was codex-cli 0.180.0-alpha.5.1, the copy inside ChatGPT.app 26.1218.102019. The Claude client was Claude Code 2.1.358, from the Claude desktop app. Both clients ran with empty profiles and disposable projects; no account was used and no model was called, except in the live model checks below.

## M01 findings

| Question | Observed |
|---|---|
| Does Codex find the intended version? | Yes. `skills/list` returned the project copy. After switching blue → green → blue, the file digest matched the first copy again. |
| Can two copies with one name be told apart? | No. Both are listed. The prompt shows only the name and a short path, without descriptions. SVM warns about this in `plan`. |
| Can discovery be observed? | Yes, through the Codex app server. `svm observe` records it with date and client, and ignores it once the files change. |
| Can invocation be observed? | No documented hook identifies a skill. It is shown as unknown. |
| Can a plugin read SVM's state? | Yes, through a local read-only tool server. The result matched the CLI with one version selected and another applied. |
| Which plugin layout works? | `.codex-plugin/plugin.json` with `.mcp.json`. With a portable root `plugin.json`, the skill loads but the local server is silently ignored. |
| Does a model use the applied version? | Yes. In a new task, a signed-in Codex read the applied skill and returned a random word found only in version one. After SVM applied version two, another new task returned the new word. Tasks were read-only and ignored personal settings and hooks. |
| What happens if `svm` is missing? | Codex reports that the server failed to start. The bundled skill tells the agent to call the state unavailable. |

## Claude Code findings

| Question | Observed |
|---|---|
| Does it find the applied version? | Yes. A new process lists the skill by name, without a login. It reports no file path, so SVM checks other copies itself. |
| What if a personal skill has the same name? | The documentation says the personal skill wins over the project's. `plan`, `observe` and `current` report this. |
| Can a skill run something on load? | Yes. The client treated `` !`command` `` and code blocks opened with ```` ```! ```` as commands; its permission check stopped them here. SVM blocks both for Claude and refuses skills that declare `hooks`. |
| Is observing safe? | Starting Claude inside a project ran that project's session hook, even without a login. `svm observe` starts in an empty folder and adds the project as a directory. The same hook did not run. |
| Does the plugin work? | Yes. Claude installed it, listed `svm:svm-status` and connected to its server. The client called `svm_status` and received the same answer as the CLI. A local stand-in for the model service requested that call, so no Claude model chose it. The same folder still works in Codex. |
| Does a model use the applied version? | Yes. A new session on Claude Haiku 5.5 invoked the skill and returned a random word found only in version one. Its only tool call was `Skill`. |
| Does an open session notice changes? | Yes for a changed version: after SVM applied version two, the same session invoked the skill again and returned the new word. No when `.claude/skills` was created after the session started; that needs a new session. |

### Existing skills CLI 1.13.1

It installed a local skill and wrote a lock with a content hash. `update` left a local-path skill alone. Adding the skill again with `-y` replaced a hand-made edit without a warning. It has no separate layer for edits and no rollback command, so SVM keeps its own history and uses the same standard folders.

## Release checks

| Check | Result |
|---|---|
| Tests | 14 unit tests passed, and 25 acceptance tests passed for each agent. Lint has no warnings. |
| Recovery | A rollback with a replacement, a removal and a selection change was stopped at every persistent write. Each time, recovery produced a complete old or new set of skills. |
| Reproduction | Same output in a clean folder and in a second catalog filled from a bundle. |
| Speed | 100 skills × 5 versions, 50 warm runs, release build: `list` p95 4.1 ms, `current` p95 4.5 ms. First run after seeding: 4.9 and 4.5 ms, not a true cold start. |
| Memory and disk | 5.6 MB peak for `list`. 2.3 MB for the 500 versions; importing identical content adds no object. |
| Live network | One GitHub skill and one HTTPS file were read up to the review step. |

## Not tested

- A model deciding by itself to use the plugin's tools, in either client. The calls were requested by a test program.
- An open Codex conversation noticing a changed skill. Only new tasks were tested.
- Installing the plugin through the ChatGPT desktop interface.
- A full disk, a power loss, Linux, Windows and other client versions.
