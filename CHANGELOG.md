# Changelog

## 1.1.0-rc.1

Release candidate, not yet approved or tagged. The catalog moves from schema 3 to 5 on first use, after a verified copy is saved.

### Changed behavior

- `svm rollback` changes one agent's files only. It no longer rewrites `skills.toml` and `skills.lock`, which used to change the other agent's next plan. Use `svm undo` or `svm use` to change the selection.
- A plan is blocked when the agent would find another skill with the same name. It used to be a warning. Use `--as <name>`, or accept the listed copies with `--allow-conflict <name>`.
- `svm activity show --project` takes a project ID or folder. A folder name works only if one project has it.

### Fixed

- Projects with the same folder name no longer see each other's activity, in the CLI or the plugin. Moving a project moves its history.
- An apply finished by `svm recover` is counted once in the history. It used to be missing.
- Duplicate detection finds Codex skills by declared name in any folder, including nested ones, and Claude Code skills by declared name and in the organization-wide folder.
- A failed selection change is withdrawn when no file was changed yet. One project that needs attention no longer stops `svm recover` for the others.
- A failed `svm backup` leaves no incomplete folder, and leftovers of an early crash no longer block backups.

### Added

- `svm conflicts` and `svm diagnostics`. Failures print an operation ID.
- `svm current` and the plugin say when an agent's files were rolled back.
- `svm doctor` reports missing files of saved versions and problems with the installed plugin.
- Offline import tests, separate transport, full-disk and live-client checks, `scripts/check.py` and a CI workflow.

## 1.0.0

Frozen baseline at `2e1e70a`. The package inside that tag calls itself `0.1.0`. The tag is kept as it is.
