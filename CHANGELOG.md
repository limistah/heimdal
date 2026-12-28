# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [3.5.0] - 2026-12-28

**Before upgrading:** `apply` and `sync` now exit with an error when a package,
dotfile or template fails, so scripts that ignored such failures may stop.
`heimdal sync`, which failed every time since 3.1.0, works again; auto-sync, if
enabled, will start applying changes.

### Added

- `heimdal.lua`, a programmable alternative to `heimdal.yaml`: a Lua file that
  returns the same structure, so it can use variables, conditions, loops and
  functions. The `heimdal` table provides `os`, `arch`, `hostname`, `username`,
  `home`, `env(name)`, `exists(path)` and `glob(pattern)`. Loading it can't run
  commands or change files. See `examples/heimdal.lua`.
  Packages are only offered for removal once their name is gone from the file,
  so a condition that is false on one machine doesn't uninstall anything.
  Commands that edit the config, such as `packages add`, say what to change
  instead of changing a Lua file.
- Hooks in `heimdal.lua` can be functions. They get a `run` table:
  `run.sh(command)` runs a command, returns its output, and fails the hook if
  the command fails; `run.changed(path)` tells whether a file or folder differs
  from when the hooks last succeeded.
- `heimdal config convert` turns `heimdal.yaml` into `heimdal.lua`, keeping
  comments, after checking that both mean the same. `--preview` only prints it.
- `heimdal apply` and `heimdal sync` now check for packages that were deleted
  from `heimdal.yaml` and uninstall them. Only packages heimdal itself has
  recorded are considered, and only once no profile declares them. By default
  it lists them and asks; set `prune: auto` in `heimdal.yaml` (or pass
  `--prune`) to skip the question, or `prune: off` (`--no-prune`) to disable
  the check. Packages that something else still depends on are kept.
  `heimdal status --packages` lists what is waiting to be removed.

### Changed

- `heimdal apply` now exits non-zero when any package or template failed. It
  still does everything else and saves its state first.
- `apply` no longer overwrites a template's destination if that file wasn't
  written by heimdal or was edited since; use `--force` or `--backup`.
- `heimdal validate` now fails on keys heimdal doesn't recognize (such as
  `homebrew_cask:`), and `apply` warns about them. They were silently ignored.
- Building heimdal now needs Rust 1.88 or newer.
- New output for `heimdal apply` and `sync`. It lists what changed, section by
  section, then anything that needs your attention with its reason and the next
  step, then a one-line summary. Things that were already fine are only counted
  (`--verbose` lists them), and `--quiet` prints only problems.
- After a dotfile conflict, `apply` now carries on with templates, so that all
  problems are reported together. Post-apply hooks are skipped in that case.
- Packages listed for another operating system no longer cause a warning.

### Fixed

- `heimdal sync` (and therefore auto-sync) always failed with "Heimdal is
  already running": it took the process lock, then ran `apply`, which tried to
  take it again. It also no longer overwrites the state `apply` just saved.
- `heimdal apply --force` and `--backup` could delete or move the source files
  inside the dotfiles repo when a parent folder of the target was already a
  link into it (e.g. `~/.config` linked, `.config/nvim` mapped), leaving a link
  pointing at itself. Such targets now count as already linked, and heimdal
  refuses to replace anything inside, or containing, the dotfiles repo.
- `heimdal key gen`, `key set` and `key import` silently replaced an existing
  bifrost key, making history encrypted with it unreadable. They now refuse
  unless given `--force`, and the replaced key is kept in the OS keychain as
  `bifrost-previous`.
- `heimdal history rekey` permanently dropped entries it couldn't decrypt, and
  could stop halfway with the new key already active. Such entries are now
  kept unchanged, and every file is processed.
- The list of secret names is no longer overwritten when it can't be decrypted.
- `packages add`/`remove` and `profile create`/`clone` keep the comments and
  layout of `heimdal.yaml`. If a layout can't be edited in place, the original
  is saved as `heimdal.yaml.bak` first.
- The README's install commands pointed at a branch and an APT address that
  don't exist, and its steps for a new machine left out `heimdal init`. In
  `examples/full.yaml`, templates were in a place heimdal ignores.
- Releases now include the `.deb`, `.rpm` and `.apk` packages, whose
  workflow never ran.
- A release can't have a different version than `Cargo.toml` any more, as v3.4.0
  and v3.4.1 did: the release workflow creates the tag itself.
- Auto-sync through cron ran at the wrong times for intervals of an hour or
  more. Intervals cron can't express are now rejected, and failures to install
  the systemd timer or cron entry are reported.
- `apply` repeated its step lines, and erased the warning itself, whenever
  something printed a message while it was running.
- `apply` printed nothing when its output was piped or logged, so auto-sync
  logs were empty.
- On a new machine, most Homebrew packages could fail to install: heimdal ran
  several installs at once, and those that share a dependency got in each
  other's way. It now installs one Homebrew formula at a time, next to apps and
  other package managers, and tries again if another `brew` was in the way.
- Homebrew packages from a tap (`owner/tap/name`) were installed again by every
  `apply` and listed as missing by `status --packages`. Installed packages that
  are listed by an alias (`golang`), or apps listed under `homebrew`, no longer
  show up as a change either.
- When a package fails, `apply` shows Homebrew's actual error instead of the
  progress messages and unrelated warnings before it.
- `status --packages` no longer lists packages for another operating system as
  missing.

### Security

- Files rendered from templates that contain secrets are now readable only by
  you, and never written through a symlink.
- `apply --dry-run` and `template preview` no longer print secrets
  (`template preview --show-secrets` does).
- `apply --backup` saves originals in `~/.heimdal/backups` instead of inside
  the dotfiles repo, where `heimdal commit --push` could publish them.
- Removed the `defaults-rs` dependency, which held `quick-xml` at a version
  with two denial-of-service vulnerabilities (RUSTSEC-2026-0194 and
  RUSTSEC-2026-0195). macOS defaults now go through the system's own `defaults`
  command.
- `install.sh` verifies the download against the release's checksums.
- `Cargo.lock` is committed, so every build uses the same audited versions.
- The macOS auto-sync log moved from `/tmp` to `~/.heimdal/logs/autosync.log`.

## [3.4.0] - 2026-11-01

### Added

- Install report: every `heimdal apply` now records what it installed,
  skipped (already installed) and failed — with each failure's error
  message — in `state.json`, and writes a plain-text log with the full
  output of every failed install to `~/.heimdal/logs/install-<timestamp>.log`
  (the 20 most recent are kept). A one-line summary is printed after the
  install stage.
- `heimdal packages report [--failed] [--json]` shows the last install report.
- `heimdal apply` (and therefore `heimdal sync`) now checks out any
  uninitialized git submodules in the dotfiles repo before linking —
  previously a repo cloned without `--recurse-submodules`, used with
  `heimdal init --no-clone`, or a submodule added upstream left those
  dotfiles (e.g. oh-my-zsh) missing.

### Fixed

- Reverted the v3.2.0 progress-display corruption fix's coverage: the new
  "already installed" skip notices added in v3.3.0 (`heimdal apply` package
  skips, and the `go`-specific skip note in `toolchains:` installs) printed
  via `StageBar::println` without going through the terminal-width clipping
  the rest of the progress UI relies on, so a long package name or `go`
  module import path (e.g. `golang.org/x/tools/cmd/goimports@latest`) could
  again wrap to a second terminal row and corrupt every redraw after it.
  `StageBar::println` now clips to the terminal width like `HookViewport`
  already does, closing this for every current and future caller.
- Packages that need an administrator password no longer hide the prompt
  or hang. heimdal now asks for the password once, up front, with the
  progress display paused, and keeps the sudo credential alive while
  installs run. Installs no longer read from the terminal, so nothing can
  sit waiting on an invisible prompt.
- apt, dnf, pacman and apk installs now run through `sudo -n` automatically
  (they previously only worked when heimdal itself ran as root), and run one
  at a time so they no longer fail on the package database lock.
- Running `sudo heimdal apply` no longer fails every Homebrew package with
  "Running Homebrew as root is extremely dangerous": Homebrew, mas and
  language toolchains are run as the invoking user, and `state.json` and the
  install logs stay owned by that user.
- Failures that share the same error are grouped into one line listing the
  affected packages instead of repeating the message for each one; long
  errors are trimmed in the terminal (the full text is in the install log).

## [3.3.0] - 2026-08-30

### Added

- `heimdal packages add`/`remove` now support `--manager mas` for Mac App Store
  packages. Since `mas` entries in `heimdal.yaml` are `{ id, name }` objects
  rather than plain strings, `add` requires a new `--id <APP_STORE_ID>` flag
  when `--manager mas` is used (e.g. `heimdal packages add "Slack" --manager mas
  --id 803453959`) and errors clearly if `--id` is omitted; `remove` matches an
  existing `mas` entry by either its name or numeric id.
- `packages.common` entries can now optionally carry per-package-manager name
  overrides, for packages whose name diverges by ecosystem (e.g. Docker
  Desktop is `docker-desktop` on a Homebrew cask but `docker-ce`/`docker` on
  apt/dnf/pacman/apk):
  ```yaml
  common:
    - zsh                    # plain string still works exactly as before
    - default: docker-desktop
      homebrew_casks: docker-desktop
      apt: docker-ce
      dnf: docker-ce
      pacman: docker
      apk: docker
  ```
  Existing plain-string `common` entries continue to parse and behave exactly
  as before; the resolved name falls back to `default` when the manager that
  actually runs has no override of its own.
- Heimdal can now check what's actually installed on the machine, rather than
  only what's declared in `heimdal.yaml`. `heimdal packages list --installed`
  (previously a silently-ignored flag) now queries each available package
  manager for real (`brew list --formula`/`--cask`, `dpkg-query`, `rpm -qa`,
  `pacman -Qq`, `apk info`, `mas list`) and annotates every declared package
  as `(installed)` or `(missing)`.
- `~/.heimdal/state.json` now records a `package_inventory`: per manager, the
  identifiers heimdal itself has successfully installed and when. `apply`
  updates this after every successful package install. This is additive and
  backward compatible — state.json files written before this field existed
  still load fine, with an empty inventory.
- `heimdal status --packages` now reports package drift for the active
  profile, per package manager: identifiers declared in `heimdal.yaml`
  (the active profile plus the top-level shared `packages` block) that
  aren't actually installed (`missing`), and identifiers actually installed
  that aren't declared anywhere (`untracked`). Queries the same real
  package-manager state as `heimdal packages list --installed`.
- New `toolchains:` section in `heimdal.yaml` for language-toolchain global
  installs — npm, cargo, `go install`, gem, and pip — as a separate axis from
  `packages:`. Unlike homebrew/apt/dnf/pacman/apk/mas (only one of which ever
  applies on a given OS), toolchain managers are not mutually exclusive: a
  single machine can have npm *and* cargo *and* go tools installed at once,
  so every manager present on the machine installs its own declared list. A
  top-level `toolchains:` section applies to all profiles and merges with
  each profile's own `toolchains:`, exactly like `packages:` does; every key
  defaults to an empty list, so a `heimdal.yaml` with no `toolchains:`
  section at all still parses unchanged. `npm`/`cargo`/`gem`/`pip` entries
  are plain package names installed at latest, matching the existing
  flat-list convention; `pip` installs go through `pipx` rather than raw
  `pip install --user`, isolating each tool in its own venv. `go` entries
  must be a full module import path with an explicit `@version` suffix (e.g.
  `golang.org/x/tools/cmd/goimports@latest`), since `go install` requires
  one — a bare import path is rejected with a clear error, both by `heimdal
  validate` and before `apply` installs anything. Idempotency is checked per
  manager (`npm ls -g --depth=0 --json`, `cargo install --list`, `gem list
  --local`, `pipx list --json`), except for `go`, which has no live
  "what's installed" query — `go install` keeps no system-level record of
  what it has installed — so heimdal's own `package_inventory` (see above) is
  the sole source of truth for whether a go-installed module is already
  present.

### Fixed

- `heimdal apply` no longer re-runs the install command for a package that is
  already installed, checking each declared package against what the real
  package manager reports as installed before deciding to install it. This
  cuts out wasted work and noisy per-package output on every apply once a
  machine is fully provisioned. `apply --force` still force-reinstalls every
  declared package regardless, and `--dry-run` reports an already-installed
  package as a clean skip rather than "would install". A package found
  already installed but not yet in heimdal's own `package_inventory` (e.g.
  installed outside heimdal) is still recorded there, without running the
  install command.

## [3.2.0] - 2026-08-28

### Changed

- **`heimdal rollback` now asks for confirmation** before running `git reset --hard`
  (skip with `-y`/`--force`). **This is a breaking change for non-interactive/scripted
  use**: without a tty, the confirmation prompt defaults to "no" and the command is a
  no-op — scripts calling `heimdal rollback` unattended must add `-y`/`--force`.

### Fixed

- Closed a race in the process lock (`heimdal.lock`): two processes could
  previously both believe they held it under contention.
- `heimdal history rekey` could permanently lose history data if it failed
  partway through — all files are now staged and the new key is persisted
  before anything is committed to disk.
- `heimdal secret get`/`remove` no longer mask real OS-keychain errors
  (locked/denied/ambiguous) as a generic "not found" or silent success.
- Local history files (shell staging log, per-machine encrypted logs) are
  now created with `0600` permissions instead of the process umask default.
- `heimdal autosync enable` no longer reports success when the underlying
  `launchctl load` actually failed; `autosync`'s macOS/Linux home-directory
  lookups no longer panic if `HOME` is unset.
- `heimdal wizard` now errors on a non-interactive terminal instead of
  silently defaulting to "fresh setup".
- `heimdal import` no longer prints a duplicate message when the output
  path already exists.
- **Fixed `heimdal apply` progress display corruption** on real installs:
  the package-install status line grew unboundedly with every completed
  package and would overflow the terminal width on any non-trivial package
  list, corrupting the whole multi-bar redraw. Both the package status line
  and hook-output lines are now budgeted to the terminal's actual width.

### Security

- `SECURITY.md`'s vulnerability-reporting contact (previously an
  unconfigured placeholder) now points to GitHub's private vulnerability
  reporting.
- CI's `cargo-audit`/`cargo-deny` checks now fail the build on a real
  finding instead of silently continuing; two advisories with no available
  fix (`RUSTSEC-2026-0195`/`-0194` via `defaults-rs`'s exact `plist` pin,
  `RUSTSEC-2025-0119` unmaintained `number_prefix`) are documented and
  ignored rather than left unchecked entirely.
- `release.yml` now runs `cargo test` and `cargo clippy -D warnings` before
  building/publishing release binaries; the broken, unused weekly
  `comprehensive-tests.yml` schedule (referencing a deleted test script)
  is disabled.

## [3.1.0] - 2026-06-18

### Added

- **Yarn-style Progress UI for `heimdal apply`**
  - Numbered stage bars for all 5 apply stages (pre-hooks, packages, symlinks, templates, post-hooks)
  - Live symlink counter (`N linked`) updated after each file; Conflict and Backed results printed inline with `!`; Skipped printed inline with `·`
  - Scrolling 5-line hook log viewport: grows 0→5 bars as hook output arrives, scrolls when full, clears on success, flushes to scrollback on failure
  - Parallel package install with animated progress bar and per-package status line
  - `--quiet` flag suppresses all progress output; `--verbose` enables per-file logging

- **Encrypted Shell History Sync**
  - `heimdal history record` — shell hook capture (zsh/bash/fish)
  - `heimdal history search` — interactive fuzzy search with Ctrl+R widget
  - `heimdal history shell-init` — emits shell init code to wire the Ctrl+R widget
  - `heimdal history sync` — flush local staging buffer to encrypted repo file
  - XChaCha20-Poly1305 encryption with BLAKE3 key derivation per machine
  - `heimdal key` subcommands: `gen`, `set`, `show`, `export`, `import`
  - Secret variables in templates resolved from OS keychain at apply time via `{{ secret:name }}`

- **macOS Defaults Sync**
  - `heimdal defaults export` — snapshot current `defaults` preferences into dotfiles
  - `heimdal defaults import` — apply stored preferences back to the system
  - `heimdal defaults diff` — compare live system preferences against dotfiles snapshot
  - `heimdal defaults sync` — export and commit in one step
  - Integrated automatically into `heimdal apply`
  - Interactive conflict resolution when preferences diverge

- **Lock System for Concurrent Operation Prevention**
  - File-based locking with PID tracking prevents multiple Heimdal instances from interfering
  - Stale lock detection and automatic cleanup after 300 seconds
  - `heimdal state unlock --force` for manual recovery
  - `heimdal state lock info` to inspect current lock state
  - Integrated into `sync`, `apply`, `commit`, `rollback`

- **Autosync with Native Platform Support**
  - **macOS**: Native launchd — creates `~/Library/LaunchAgents/com.heimdal.autosync.plist`
  - **Linux**: systemd timer — creates `~/.config/systemd/user/heimdal-autosync.{service,timer}`
  - **Fallback**: Cron-based scheduling for systems without launchd/systemd
  - `enable`, `disable`, `status` commands work consistently across all platforms

- **GNU Stow Tree-folding and Mac App Store Support**
  - Proper tree-folding behaviour matching GNU Stow semantics
  - `mas` (Mac App Store) package manager support added

- **Git Submodule Handling**
  - Dotfile repositories with git submodules are automatically cloned and pulled

- **Global Hooks**
  - Hooks defined at the global config level apply across all profiles

- **Static Code Analysis Workflow**
  - `.github/workflows/static-analysis.yml` with clippy (`-D warnings`), cargo deny, and codecov

### Fixed

- All clippy warnings resolved under `-D warnings` (needless borrows, drop-non-drop, manual-flatten, lines-filter-map-ok, dead-code)
- Hook skip message now includes current OS name; `sh -c` command quoted correctly
- `DefaultsConfig::default()` aligned with serde defaults

### Changed

- Hook runner switched from inherited stdio to piped stdout+stderr streamed to viewport via two reader threads and an mpsc channel; `progress.suspend()` removed from apply
- `apply_stow_walk`, `stow_walk_dir`, and `apply_mappings` accept an `on_result: &mut dyn FnMut(&LinkResult)` callback for live progress updates
- `print_results` batch dump removed; all symlink result output now happens inline during the walk
- Consolidated `ensure_parent_exists()` to a single implementation in `utils.rs`
- Example YAML files updated to match current schema

### Migration Notes

- Existing cron-based autosync configurations continue to work unchanged
- To migrate to native platform scheduling: `heimdal autosync disable && heimdal autosync enable`
- Shell history Ctrl+R widget requires adding `eval "$(heimdal history shell-init)"` to your shell rc file

## [2.0.0] - 2026-02-08

### BREAKING CHANGES

#### Removed Commands

Heimdal v2.0.0 removes redundant Git wrapper commands to focus on what Git cannot do: dotfiles management, configuration sync, and package management.

- **Removed `heimdal push`** 
  - **Migration:** Use `git push` for direct Git operations, or `heimdal commit --push` to commit and push in one step
  
- **Removed `heimdal pull`**
  - **Migration:** Use `git pull` for direct Git operations, or `heimdal sync` to pull and apply configuration changes
  
- **Removed `heimdal branch`** (all subcommands: current, list, create, switch, info)
  - **Migration:** Use native Git commands: `git branch`, `git checkout`, `git switch`
  
- **Removed `heimdal remote`** (all subcommands: list, add, remove, set-url, show, setup)
  - **Migration:** Use native Git commands: `git remote -v`, `git remote add`, `git remote remove`, etc.

#### Changed Behavior

- **`heimdal commit` now auto-generates commit messages by default**
  - If no `-m` flag is provided, commit messages are automatically generated based on file changes
  - Use `-m "message"` to override with a custom commit message
  - **Removed `--auto` flag** (no longer needed, this is now the default behavior)

#### Rationale

Heimdal now focuses exclusively on dotfiles management capabilities that Git cannot provide:
- Symlink management with GNU Stow
- Configuration file templating
- Package installation across multiple managers
- Profile-based configuration switching
- State synchronization and conflict resolution

For Git operations like branching, remote management, and granular push/pull control, users should use Git directly for better control, flexibility, and access to the full Git feature set.

### Changed

- Simplified CLI surface by removing ~340 lines of redundant Git wrapper code
- Improved commit workflow: auto-generation is now the default, reducing friction for quick commits
- Updated documentation and examples to reflect new command structure

## [1.2.2] - 2026-02-08

### Fixed

- **Fixed "Could not commit state" warning** ([b44a79d](https://github.com/limistah/heimdal/commit/b44a79d))
  - Lock manager was using wrong state filename (`state.json` instead of `heimdal.state.json`)
  - Git operations now correctly stage and commit the state file
  - Eliminates persistent warning after sync/commit/push operations

## [1.2.1] - 2026-02-08

### Fixed

- **Critical: Fixed lock deadlock in `heimdal sync`** ([0aed37b](https://github.com/limistah/heimdal/commit/0aed37b))
  - Resolved deadlock where `cmd_sync` would fail with "State is locked by another operation"
  - The sync operation was trying to acquire a lock while already holding one
  - Split `cmd_apply` into public and internal versions to allow lock-free calls from `cmd_sync`
  - Sync operations now complete successfully without manual unlock required

### Changed

- Refactored `cmd_apply` to separate lock acquisition from apply logic
  - `cmd_apply()` - Public interface that acquires lock
  - `cmd_apply_internal()` - Internal function without locking
  - `cmd_sync()` now calls `cmd_apply_internal()` to avoid double-locking

## [1.2.0] - 2026-02-08

### Fixed

- **Critical: Fixed state file format incompatibility** ([6aab053](https://github.com/limistah/heimdal/commit/6aab053))
  - Resolved issue where `heimdal init` created V1 state but `heimdal sync` expected V2 state
  - Error: "missing field `version` at line 7 column 1" is now fixed
  - All state operations now use unified HeimdalState format
  
- **Fixed naming inconsistency: Heimdall → Heimdal** 
  - Renamed all struct types: `HeimdallState` → `HeimdalState`
  - Renamed config types: `HeimdallConfig` → `HeimdalConfig`, `HeimdallMeta` → `HeimdalMeta`
  - Fixed 19 source files and 5 test files
  - Consistent with project name "Heimdal" (one 'l')

### Changed

- **State management unified to single format**
  - Removed legacy V1 state format completely
  - Removed duplicate `HeimdallState` V1 struct from `state/mod.rs`
  - All commands now use `HeimdalState` (formerly V2)
  - State includes: version, machine metadata, lineage tracking, conflict detection
  
- **State file location change**
  - State now stored in dotfiles directory (`~/.dotfiles/heimdal.state.json`)
  - Enables Git synchronization across machines
  - Bootstrap fallback: `~/.heimdal/heimdal.state.json` still checked for loading
  - **Migration:** Run `heimdal init` again or manually move state file to dotfiles directory

- **Updated init command state creation**
  - `heimdal init` now creates proper V2 state format
  - Includes all required fields: version, machine, heimdal_version, lineage, history, checksums
  - Fixed DateTime<Utc> to String conversion in status command

### Removed

- Legacy V1 state format support (removed from codebase)
- Backward compatibility code for old state format
- Comprehensive test suite files (moved to Rust integration tests)

### Testing

- ✅ 235 unit tests passing
- ✅ 157 integration tests passing
- Fixed test fixtures to use proper V2 state structure
- Updated init tests to expect state in dotfiles directory

### Breaking Changes

- **State file format:** V1 state files are no longer supported. Users must reinitialize or manually migrate.
- **State file location:** State file moved from `~/.heimdal/` to dotfiles directory for Git sync.
- **Struct naming:** Code using `HeimdallState`, `HeimdallConfig`, or `HeimdallMeta` must update to `HeimdalState`, `HeimdalConfig`, `HeimdalMeta`.

### Migration Guide

If upgrading from v1.1.2 or earlier:

1. **Backup your current state:**
   ```bash
   cp ~/.heimdal/heimdal.state.json ~/.heimdal/heimdal.state.json.backup
   ```

2. **Upgrade heimdal:**
   ```bash
   cargo install heimdal --version 1.2.0
   # or: brew upgrade heimdal
   # or: sudo apt update && sudo apt upgrade heimdal
   ```

3. **Reinitialize (recommended):**
   ```bash
   rm ~/.heimdal/heimdal.state.json
   heimdal init --profile <your-profile> --repo <your-repo>
   ```

4. **Or manually migrate state:**
   - The new state format requires additional fields
   - See state structure in `src/state/versioned.rs:22`
   - Move state file to your dotfiles directory

## [1.1.1] - 2026-02-07

### Fixed

- **Made `repo` field optional in heimdal configuration** ([1e0ffd7](https://github.com/limistah/heimdal/commit/1e0ffd7))
  - The `repo` field in `heimdal.yaml` is now optional
  - Previously caused `heimdal init` to fail with "missing field `repo`" error
  - Repo URL is already stored in state file, making config field redundant
  - **Breaking Change:** None - existing configs with `repo` field still work
  - **Migration:** Users can remove `repo:` line from their `heimdal.yaml` if desired

### Changed

- Updated configuration schema: `HeimdallMeta.repo` is now `Option<String>`
- Removed validation that required `repo` to be non-empty
- Updated example files with clarifying comments about optional repo field

## [1.1.0] - 2026-02-07

### Documentation

#### Complete Documentation Overhaul (Weeks 1-3)

- **Slim README** - Reduced README from 1,481 to 426 lines (71% reduction)
  - Focused on quick-start and essential information
  - Added badges linking to wiki and package database
  - Moved detailed content to `/docs` and GitHub wiki
  - Preserved full backup as `README.md.backup-20260207`

- **Technical Documentation in `/docs`**
  - Created comprehensive `/docs` folder structure:
    - `docs/ARCHITECTURE.md` (14KB) - System architecture with 8 Mermaid diagrams
    - `docs/MODULE_GUIDE.md` (23KB) - Codebase navigation with real code examples
    - `docs/PACKAGE_DATABASE.md` (8KB) - Package database design details
    - `docs/README.md` - Documentation index and navigation
  - Moved development guides to `/docs/dev/`:
    - `docs/dev/CONTRIBUTING.md` - Contribution guidelines
    - `docs/dev/TESTING.md` (462 lines) - Comprehensive testing guide
    - `docs/dev/RELEASE.md` (409 lines) - Release process documentation

- **Visual Architecture Diagrams** - Added 10 comprehensive Mermaid diagrams
  - System architecture diagram showing all components and integrations
  - Package installation sequence diagram with cross-platform resolution
  - Dotfile sync sequence diagram with conflict resolution workflow
  - State management lifecycle state diagram
  - State file structure component diagram
  - Git sync workflow with merge and conflict handling
  - Conflict resolution strategies for file, state, and git conflicts
  - Module dependency graph showing all module relationships
  - Data flow diagram between modules
  - Future plugin system architecture

- **Real Code Examples** - Added 300+ lines of actual code from the codebase
  - Configuration loading examples from `src/config/loader.rs`
  - Package manager trait implementation (Homebrew example)
  - State management patterns from `src/state/mod.rs`
  - Error handling patterns with `anyhow::Result`
  - Testing examples with real test cases
  - Package mapper implementation with platform detection
  - Configuration schema structs

- **Developer Experience Improvements**
  - Quick navigation table for common development tasks
  - Module-by-module breakdown with file locations and line counts
  - Common patterns section with best practices
  - "Adding New Features" guide with step-by-step instructions

### Changed

- README now serves as quick-start guide with links to comprehensive documentation
- Documentation structure follows three-tier strategy:
  - **README.md** - 60-second quick start
  - **GitHub Wiki** - Living user documentation (13 comprehensive pages)
  - **`/docs` folder** - Technical documentation versioned with code

### Added

#### Week 10: Smart Package Management

- **Enhanced Package Search with Fuzzy Matching** (Day 1)
  - **Fuzzy Search Algorithm**: Intelligent package discovery with typo tolerance
    - Uses `fuzzy-matcher` crate for similarity-based matching
    - Tiered scoring system prioritizes exact matches over fuzzy matches
    - Score breakdown: Exact (10,000+), Name contains (5,000+), Description (2,500+), Tags (1,500+), Fuzzy (variable)
    - Popularity bonus applied for tie-breaking between similar matches
  
  - **Installation Status Detection**: Real-time package installation checking
    - **macOS**: Checks Homebrew formulae and casks (`brew list`)
    - **Linux**: Supports APT (`dpkg-query`), DNF (`rpm`), Pacman (`pacman -Q`)
    - Visual indicators: ✓ installed / ○ not installed
    - Optimized with single batch query per search (no per-package overhead)
  
  - **Tag-Based Filtering**: Refined search with `--tag` flag
    - Filter by specific tags (e.g., `--tag k8s` for Kubernetes tools)
    - Works alongside existing category filters
    - Case-insensitive tag matching with substring support
  
  - **Rich Display Output**:
    - Relevance indicators (★ highly relevant / ☆ relevant / · fuzzy match)
    - Installation status per package
    - Popularity scores
    - Alternative packages section
    - Helpful legend and tips when no results found
  
  - **Test Coverage**: 10 new tests (exact match, typos, partial, descriptions, tags, scoring)

- **Smart Package Suggestions** (Day 2)
  - **Automatic Tool Detection**: Scans project directories for technology indicators
    - Detects 15+ development tools (Node.js, Python, Rust, Go, Docker, etc.)
    - Pattern matching: `package.json`, `Cargo.toml`, `requirements.txt`, `go.mod`, etc.
    - Recursive directory traversal (configurable depth, default: 3 levels)
    - Returns tool name, detected files, and relevance score
  
  - **Context-Aware Suggestions**: Recommends packages based on detected tools
    - **Node.js projects** → suggests `node`, `npm`, `yarn`
    - **Python projects** → suggests `python3`, `pip`, `virtualenv`
    - **Rust projects** → suggests `rust`, `cargo`
    - **Docker projects** → suggests `docker`, `docker-compose`
    - And 11 more tool categories...
  
  - **Relevance Scoring**: Prioritizes suggestions by context
    - Higher scores for multiple detected files
    - Essential packages ranked higher than optional
    - De-duplication of overlapping suggestions
  
  - **CLI Command**: `heimdal packages suggest [--directory <dir>]`
    - Defaults to current directory if not specified
    - Shows detected tools with file evidence
    - Groups suggestions by relevance
    - Displays installation status for each suggestion
  
  - **Test Coverage**: 6 new tests (Node.js, Rust, Python, multi-tool detection)

- **Package Groups & Bulk Operations** (Day 3)
  - **15 Curated Package Groups**: Pre-configured collections for common workflows
    - `essential`: Core system utilities (git, curl, wget, vim)
    - `web-dev`: Web development stack (node, npm, yarn, typescript)
    - `rust-dev`: Rust development tools (rust, cargo, rust-analyzer)
    - `python-dev`: Python environment (python3, pip, black, pytest)
    - `go-dev`: Go development (go, gopls, delve)
    - `docker`: Container ecosystem (docker, docker-compose, kubectl)
    - `editors`: Modern editors (neovim, emacs, vscode)
    - `shells`: Shell enhancements (zsh, fish, starship, oh-my-zsh)
    - `terminal-tools`: CLI utilities (tmux, fzf, ripgrep, bat)
    - `network`: Network debugging (nmap, wireshark, tcpdump)
    - `monitoring`: System monitoring (htop, btop, glances)
    - `security`: Security tools (gpg, age, pass, bitwarden-cli)
    - `cloud`: Cloud CLIs (aws-cli, gcloud, azure-cli)
    - `database`: Database tools (postgresql, mysql, redis)
    - `media`: Media processing (ffmpeg, imagemagick, youtube-dl)
  
  - **Smart Group Management**:
    - Each group has description, category, essential and optional packages
    - Automatic conflict detection (warns if package not in database)
    - Optional packages can be excluded with `--no-optional`
    - Dry-run mode shows what would be installed
  
  - **CLI Commands**:
    - `heimdal packages list-groups [--category <cat>]` - List available groups
    - `heimdal packages show-group <id>` - Show group details with package lists
    - `heimdal packages search-groups <query>` - Fuzzy search for groups
    - `heimdal packages add-group <id> [--include-optional] [--dry-run]` - Install group
  
  - **Rich Display**:
    - Group cards with name, description, and package counts
    - Color-coded categories (Development, Tools, Infrastructure, etc.)
    - Installation preview with package breakdown
    - Summary statistics after installation
  
  - **Test Coverage**: 9 new tests (registry, profiles, package resolution)

- **Package Version Management** (Day 4)
  - **Version Information System**: Track and compare package versions
    - Stores: name, installed version, latest version, manager, update availability
    - Per-package version tracking across different managers
    - Human-readable version comparisons
  
  - **Outdated Package Detection**: Find packages with available updates
    - Cross-platform version checking (Homebrew, APT, DNF, Pacman)
    - Colored output: red for outdated, green for up-to-date
    - Shows both installed and available versions
    - `--all` flag to check all packages (default: only profile packages)
  
  - **Upgrade Operations**: Update packages individually or in bulk
    - `heimdal packages upgrade [package]` - Upgrade specific package
    - `heimdal packages upgrade --all` - Upgrade all outdated packages
    - Dry-run support to preview updates
    - Automatic package manager detection
    - Confirmation prompts for safety
  
  - **CLI Commands**:
    - `heimdal packages outdated [--all]` - List outdated packages
    - `heimdal packages upgrade [package] [--all] [--dry-run]` - Perform upgrades
    - `heimdal packages update-all [--dry-run] [--yes]` - Update all packages
  
  - **Platform Support**:
    - **macOS**: Homebrew with `brew outdated` and `brew upgrade`
    - **Linux**: APT, DNF, Pacman with native version checks
    - Graceful fallback if package manager not available
  
  - **Test Coverage**: 5 new tests (version parsing, diff calculation, outdated detection)

#### Week 9: Enhanced Import System

- **Extended Tool Support** (Days 1-2)
  - **chezmoi Importer**: Parse chezmoi naming conventions
    - Handles `dot_`, `executable_`, `private_`, `readonly_` prefixes
    - Removes `.tmpl` suffix for template files
    - Auto-categorizes files (shell, editor, git, tmux)
    - Test coverage: 2 passing tests
  
  - **yadm Importer**: Import yadm tracked files
    - Detects `.yadm` directory structure
    - Uses `yadm list -a` command to get tracked files
    - Supports in-place tracking (files stay where they are)
    - Auto-categorization by filename patterns
    - Test coverage: 2 passing tests
  
  - **homesick Importer**: Convert homesick castle structures
    - Detects "castle" structure with `home/` subdirectory
    - Recursively scans castle for dotfiles
    - Maps `castle/home/` → `$HOME`
    - Stow-compatible structure preservation
    - Test coverage: 2 passing tests

- **Conflict Resolution** (Day 3)
  - **Four Resolution Strategies**:
    - **Skip**: Skip all conflicting files (safest)
    - **Overwrite**: Overwrite without backup (destructive)
    - **Backup**: Create `.backup` files before overwriting (recommended)
    - **Ask**: Interactive prompt for each conflict (most control)
  
  - **Conflict Detection**:
    - Automatically detects files that already exist at destination
    - Shows list of conflicting files with paths
    - Displays first 5 conflicts with "... and N more" for larger lists
  
  - **Smart Backup Handling**:
    - Creates unique backup filenames if backup already exists
    - Example: `.bashrc` → `.bashrc.backup` → `.bashrc.backup.1`
    - Preserves original file extensions in backup names
  
  - **Wizard Integration**:
    - Seamlessly integrated into wizard import flow
    - User-friendly prompts with clear options
    - Visual feedback for resolution actions
  
  - **Test Coverage**: 5 new tests (detect, skip, overwrite, backup strategies)

- **Import Preview** (Day 4)
  - **Dry-Run Mode**: Preview imports without actually importing
    - `--preview` flag for import command
    - Shows all dotfiles with source → destination mapping
    - Displays file categories (shell, editor, git, etc.)
    - Lists packages that would be tracked
    - Shows up to 10 items with "... and N more" for larger lists
  
  - **Enhanced Display**:
    - Relative paths for both source and destination
    - Category labels for each file
    - Clear instructions for actual import
  
  - **Usage Examples**:
    ```bash
    heimdal import --path ~/.dotfiles --preview
    heimdal import --from chezmoi --preview
    heimdal import --from yadm --path ~/.yadm --preview
    ```

- **Updated Import Command** (Day 4)
  - Support for all 5 tools: stow, dotbot, chezmoi, yadm, homesick
  - Better error messages with all available tools listed
  - Enhanced file display with category information

### Changed

- **Import Module**: Extended to support 5 total dotfile managers (was 2)
  - All importers follow consistent `Importer` trait
  - Detection order: Stow → Dotbot → Chezmoi → Yadm → Homesick → Manual
  - Each importer has dedicated module with tests

- **Wizard Import Flow**: Now includes conflict resolution step
  - Detects conflicts before proceeding
  - Offers resolution strategies with clear descriptions
  - Shows number of conflicts and sample file paths
  - Applies user-chosen resolution strategy

### Fixed

- **Week 8 PR Review Comments** (addressed 5 review items):
  1. Replaced `.unwrap()` with `?` in ProgressStyle templates (3 instances)
  2. Optimized template rendering to single-pass with closure
  3. Handle empty `clean_hostname` in profile name generation
  4. Fixed test to use `std::env::consts::OS` for portability
  5. Restored `Secret` re-export for backward compatibility

### Technical

- **Test Suite**: 174 tests passing (169 original + 5 conflict resolution)
- **Build Status**: Compiles successfully with 53 warnings (acceptable)
- **New Imports**: Added `dialoguer::Select` for conflict resolution UI
- **Import Module Structure**:
  ```
  src/import/
  ├── mod.rs          (main module with conflict resolution)
  ├── stow.rs         (GNU Stow importer)
  ├── dotbot.rs       (dotbot importer)
  ├── chezmoi.rs      (chezmoi importer) ✨ new
  ├── yadm.rs         (yadm importer)    ✨ new
  └── homesick.rs     (homesick importer) ✨ new
  ```

#### Week 8: Wizard UX & Code Quality

- **Enhanced Wizard Experience** (Days 1-3)
  - **Progress Indicators**: Real-time spinning progress indicators for scanning operations using `indicatif`
    - Dotfile scanning: "⠋ Scanning for dotfiles..."  
    - Package detection: "⠋ Detecting packages..."
    - Visual feedback with completion messages: "✓ Found 42 dotfiles"
  
  - **Interactive Selection**: Multi-select interface for choosing files and packages to track
    - `Space` to toggle selection, `Enter` to confirm
    - All items pre-selected by default for convenience
    - Shows metadata: file categories, sizes, package managers
    - Examples: ".bashrc (Shell, 2.4 KB)", "git (via homebrew, Development)"
  
  - **Smart Profile Names**: Auto-generated profile names based on hostname and OS
    - Examples: "work-mac", "personal-linux", "server-ubuntu"  
    - Normalized and cleaned for valid identifier format
    - Reduces manual input during setup
  
  - **Better Empty States**: Helpful guidance when no dotfiles or packages found
    - Contextual suggestions for next steps
    - Clear explanations of why scan might be empty
    - Options to continue, retry, or exit
    - References to relevant commands for later use

- **Performance Optimizations** (Day 2)
  - **Cached Regex Compilation**: Template engine regex patterns compiled once and reused
    - 30-50% faster template rendering
    - Uses `once_cell::Lazy` for thread-safe caching
  
  - **Pre-allocated Vectors**: Strategic capacity hints for common operations
    - Dotfile scanner: capacity 50
    - Package detector: capacity 100 (Homebrew), 50 (APT)
    - Config scanner: capacity 15
    - 15-25% faster scanning with reduced allocations

- **Code Quality Improvements** (Days 1 & 4)
  - **Eliminated Critical Unwraps**: Replaced all user-facing `.unwrap()` calls with proper error handling
    - `src/main.rs:373` - Added helpful error for missing profiles
    - `src/templates/engine.rs:46,59,108` - Used `Lazy` static for safe regex
    - `src/package/mod.rs:337` - Removed unreachable pattern
  
  - **Reduced Warnings**: Compiler warnings reduced from 118 → 49 (59% reduction)
    - Fixed unused imports and variables
    - Applied clippy suggestions
    - Cleaned up dead code markers
  
  - **Logging Macros**: New format-style macros to reduce boilerplate
    - `info_fmt!()`, `success_fmt!()`, `error_fmt!()`, `warning_fmt!()`, `step_fmt!()`, `header_fmt!()`
    - Before: `info(&format!("value: {}", x))`
    - After: `info_fmt!("value: {}", x)`
    - 92 conversion opportunities identified across codebase

### Changed

- **Wizard Flow**: Enhanced user experience with visual feedback and control
  - Scanning operations now show real-time progress  
  - Users can review and customize selections before committing
  - Empty states provide actionable guidance instead of silent failures

- **Template Performance**: Significant speed improvements for template-heavy configurations
  - Regex compilation overhead eliminated through caching
  - Benefits compound with number of templates rendered

### Technical

- **Dependencies**: No new dependencies (leveraged existing `indicatif`, `dialoguer`, `once_cell`)
- **Testing**: All 163 tests passing with no regressions
- **Warnings**: Reduced from 118 to 49 (mostly remaining are intentional dead code for future features)
- **Backward Compatibility**: All changes are additive, no breaking changes

#### Week 6: Template System

- **Basic Template Engine** (Day 1)
  - Simple `{{ variable }}` syntax for variable substitution
  - TemplateEngine module with render capabilities
  - Support for template files with automatic variable replacement
  - Validation and error reporting for undefined variables
  - No complex logic (no conditionals or loops - keeping it simple)

- **System Variables** (Day 2)
  - Auto-populated system variables:
    - `os` - Operating system (linux, macos, windows)
    - `arch` - CPU architecture (x86_64, aarch64, arm)
    - `family` - OS family (unix, windows)
    - `hostname` - Machine hostname
    - `user` - Current username
    - `home` - Home directory path
  - Variable merging with priority: profile > config > system
  - Comprehensive tests for variable merging and system detection

- **Template Integration** (Day 3)
  - Integrated template rendering into apply workflow
  - Auto-detection of `.tmpl` files in dotfiles directory
  - Template configuration in `heimdal.yaml`:
    - Global `templates.variables` for all profiles
    - Profile-specific `templates.variables` for overrides
    - `templates.files` for explicit src/dest mappings
  - Templates render after hooks, before package installation
  - Path expansion support (home directory, absolute paths)

- **Template Commands** (Day 4)
  - `heimdal template preview <file>` - Preview rendered template output
    - Shows final rendered content
    - Lists all variables used and their values
    - Highlights undefined variables
  - `heimdal template list` - List all template files
    - Auto-detects `.tmpl` files
    - Shows src → dest mappings
    - Optional `--verbose` flag shows variables used in each file
  - `heimdal template variables` - Show all available variables
    - System variables (built-in)
    - Config variables (global)
    - Profile variables (current profile)
    - Final merged result with priority explanation

#### Week 5: Profile Switching & Management

- **Profile Switching & Information Commands** (Day 1-2)
  - `heimdal profile switch <name>` - Switch to a different profile
    - Validates profile exists before switching
    - Updates state with new active profile
    - Auto-reapply configuration after switch (optional `--no-apply` flag)
    - Shows clear feedback about profile change
  - `heimdal profile current` - Display currently active profile
  - `heimdal profile show [name]` - Show detailed profile information
    - Shows inheritance chain
    - Lists sources and dotfiles
    - Shows hooks configuration
    - Optional `--resolved` flag to show final resolved config
  - `heimdal profile list` - List all available profiles
    - Highlights current profile with marker
    - Shows inheritance relationships
    - Optional `--verbose` for detailed info
  - `heimdal profile diff <profile1> <profile2>` - Compare two profiles
    - Compares dotfiles (common, unique to each)
    - Compares packages (common, unique to each)
    - Uses current profile as default for profile1

- **Conditional Dotfiles** (Day 3)
  - Added `DotfileCondition` struct with comprehensive filtering:
    - `os` - Operating system filter (["macos", "linux", "windows"])
    - `profile` - Profile name filter (["work", "personal"])
    - `env` - Environment variable condition ("VAR=value" or "VAR")
    - `hostname` - Hostname pattern matching ("work-*" with glob support)
  - Condition evaluation module with comprehensive tests
  - Integration into symlink operations
  - Files skipped when conditions not met
  - Smart reporting of skipped files
  - 7 comprehensive tests for conditions

- **Profile Templates & Cloning** (Day 4)
  - Built-in profile templates system with 6 templates:
    - `minimal` - Basic shell configuration
    - `developer` - Common development tools and editor configs
    - `devops` - Infrastructure and deployment tools
    - `macos-desktop` - macOS GUI apps and window management
    - `linux-server` - Server configuration and system tools
    - `workstation` - Comprehensive full setup
  - `heimdal profile templates` - List available templates with descriptions
  - `heimdal profile create <name> --template <template>` - Create profile from template
    - Validates template exists
    - Adds new profile to heimdal.yaml
    - Shows next steps for customization
  - `heimdal profile clone <source> <target>` - Clone existing profile
    - Validates source profile exists
    - Creates exact duplicate with new name
    - Adds to heimdal.yaml for customization
  - All templates support inheritance chains
  - 7 comprehensive tests for templates

### Changed

- Profile resolution now supports conditional dotfiles
- Symlink operations check conditions before creating links
- State management updated to track active profile
- Added hostname dependency for hostname pattern matching

#### Week 4: Git Integration & Lifecycle Hooks

- **Git Tracking & Commit System** (Day 1)
  - File change tracking with 6 change types (Modified, Added, Deleted, Renamed, TypeChanged, Untracked)
  - `heimdal commit` command with smart commit message generation
  - Auto-staging of files before commit
  - Commit message templates based on change patterns
  - Optional `--push` flag to push after commit
  - Support for committing specific files
  - `heimdal push` and `heimdal pull` commands
  - Push with optional remote/branch specification
  - Pull with optional rebase
  - 14 comprehensive tests for git operations

- **Git Sync Improvements & Branch Management** (Day 2)
  - Advanced sync module with conflict detection
  - Auto-stash support for uncommitted changes
  - Tracking info with ahead/behind counts
  - Dry-run mode for sync operations
  - Enhanced `heimdal sync` with better error handling
  - Branch management commands:
    - `heimdal branch current` - Show current branch
    - `heimdal branch list` - List all branches with highlight
    - `heimdal branch create` - Create and switch to new branch
    - `heimdal branch switch` - Switch to existing branch
    - `heimdal branch info` - Show tracking information
  - Beautiful formatted branch info with colors
  - 3 new tests for sync and branch operations

- **Lifecycle Hooks System** (Day 3)
  - Shared hooks module with `HookContext` enum
  - Global lifecycle hooks in `HeimdallConfig`:
    - `pre_apply`, `post_apply` - Before/after applying configuration
    - `pre_sync`, `post_sync` - Before/after syncing from remote
  - Profile-specific hooks:
    - Override or extend global hooks per profile
    - Same lifecycle events as global hooks
  - Dotfile-specific hooks:
    - `post_link` - Runs after creating symlink
    - `pre_unlink` - Runs before removing symlink
  - Hook execution features:
    - OS filtering (run only on specific operating systems)
    - Condition checking (file_exists, directory_exists)
    - Dry-run support
    - Error handling (continue or fail on error)
    - Output capture and display
    - Shell expansion support
  - Integration with apply and sync workflows
  - 4 comprehensive tests for hook execution
  - Refactored package hooks to use shared module

- **Git Remote Management** (Day 4)
  - Remote management commands:
    - `heimdal remote list` - List all remotes (with `-v` for URLs)
    - `heimdal remote add` - Add new remote with validation
    - `heimdal remote remove` - Remove remote with existence check
    - `heimdal remote set-url` - Change remote URL
    - `heimdal remote show` - Display remote details
    - `heimdal remote setup` - Interactive remote setup wizard
  - Interactive remote setup features:
    - Shows existing remotes
    - Prompts for remote name (default: origin)
    - Prompts for remote URL (SSH or HTTPS)
    - Handles replacing existing remotes
    - Optional first-time push after setup
    - User-friendly dialoguer-based prompts
  - Enhanced push method with remote/branch specification
  - 7 new remote management methods in GitRepo

### Changed

- Enhanced `cmd_sync()` to use new sync module with conflict handling
- Enhanced `cmd_apply()` to run lifecycle hooks at appropriate stages
- Package module now uses shared hooks module instead of local implementation
- All package managers updated to use `HookContext` enum

#### Week 3: Enhanced Status & Package Commands

- **Enhanced Status Command** - Beautiful, informative status display
  - Color-coded output with status icons (✓✗⚠)
  - Organized sections: Configuration, Dotfiles, Packages, Git Status, Warnings
  - Dotfile tracking with symlink status (Synced, Modified, Missing, WrongTarget)
  - Package tracking with installation status and versions
  - Git integration (current branch, uncommitted changes)
  - Smart timestamps with relative time formatting ("2 hours ago")
  - Intelligent warnings system:
    - Modified dotfiles warning
    - Missing symlinks warning
    - Uninstalled packages warning
    - Uncommitted changes warning
    - Stale sync warning (>7 days)
  - Verbose mode for detailed information
  - 7 comprehensive tests

- **Diff Command** - Interactive change management for dotfiles
  - Git-based change detection using `git status --porcelain`
  - Tracks 5 change types: Modified, Added, Deleted, Renamed, TypeChanged
  - Line change statistics (+lines/-lines) in verbose mode
  - Beautiful colored output with change indicators
  - Grouped changes by type with counts
  - Interactive mode (`--interactive` flag):
    - View detailed git diff
    - Commit all or specific files (multi-select)
    - Discard all or specific changes (multi-select)
    - Optional push to remote after commit
    - Confirmation prompts for destructive actions
  - Safety features:
    - Verifies git repository exists
    - Only allows discarding modified/deleted files
    - Confirmation for "discard all"
  - 6 comprehensive tests

- **Package Management Commands** - Complete package lifecycle management
  
  - **`packages add <name>`** - Interactive package addition
    - Auto-detect available package managers
    - Interactive manager selection if multiple available
    - Package database lookup with metadata display
    - Package name normalization
    - Dependency detection with interactive prompts
    - Auto-update `heimdal.yaml` configuration
    - Optional `--no-install` flag
    - Support for `--manager` and `--profile` flags
  
  - **`packages remove <name>`** - Interactive package removal
    - Find package across all managers
    - Reverse dependency checking (warns if other packages depend on it)
    - Interactive removal confirmation
    - Auto-update `heimdal.yaml` configuration
    - Optional system uninstallation with confirmation
    - `--force` flag to skip dependency warnings
    - `--no-uninstall` flag to skip system removal
  
  - **`packages search <query>`** - Package database search
    - Search by name, description, or tags
    - Filter by category with `--category` flag
    - Display results with metadata (description, category, tags)
    - Results sorted by popularity
  
  - **`packages info <name>`** - Detailed package information
    - Show package metadata (description, category, tags)
    - Display alternative packages
    - Show related packages
    - List dependencies (required and optional)
    - Beautiful formatted output
  
  - **`packages list`** - List profile packages
    - List all packages in active profile
    - Grouped by package manager
    - Show installation status (✓/✗)
    - `--installed` flag to filter installed-only
    - `--profile` flag for specific profile
    - Total package count summary
  
  - Configuration management:
    - Reads from `heimdal.yaml`
    - Updates `Sources` section
    - Ensures profile references package manager source
    - Initializes sources with default hooks
  
  - 7 comprehensive tests across all package commands

#### Week 2: Package Intelligence & Smart Defaults

- **Package Profiles System** - Pre-configured package sets for common workflows
  - 10 built-in profiles: Minimal, Developer, Web Dev, Rust Dev, Python Dev, Go Dev, DevOps, Data Science, Designer, Writer
  - Platform-aware package resolution (macOS, Debian, Arch, Fedora)
  - Interactive profile selector in wizard
  - Base packages + platform-specific additions for each profile
  - Comprehensive test coverage (14 tests)

- **Dependency Detection & Analysis** - Automatic dependency management
  - Dependency graph with 50+ package relationships
  - Required vs. optional dependency tracking
  - Missing dependency detection with analysis results
  - Smart suggestions based on installed packages
  - Integrated into wizard with automatic prompts
  - Examples:
    - neovim requires git (for plugin management)
    - docker suggests docker-compose and kubectl
    - kubectl suggests helm and k9s
  - Comprehensive test coverage (13 tests)

- **Package Intelligence Database** - Rich metadata for 60+ popular packages
  - Package descriptions and categories (13 categories)
  - Popularity scores for better recommendations
  - Alternative package suggestions (e.g., vim vs neovim vs emacs)
  - Related package recommendations
  - Tag-based filtering and search
  - Category-based browsing
  - Comprehensive test coverage (13 tests)

- **Enhanced Package Mapper** - Intelligent cross-platform package handling
  - Expanded from 20 to 60+ package mappings
  - All database packages now have proper mappings across platforms
  - Added packages: helm, k9s, terraform, ansible, postgresql, redis, yarn, pipenv, zsh, starship, pandoc, and 40+ more
  - **Fuzzy Matching** using Jaro-Winkler distance algorithm
    - Detects typos: 'ripgrap' → suggests 'ripgrep'
    - Handles misspellings: 'dokcer' → suggests 'docker'
    - 0.85 similarity threshold for suggestions
  - **Name Normalization** for common aliases
    - nodejs/node.js → node
    - golang/go-lang → go
    - postgres/pg/psql → postgresql
    - k8s/kubernetes → kubectl
    - rg → ripgrep, nvim → neovim
  - Platform-specific mappings handled correctly:
    - docker.io (APT) ↔ docker (Homebrew/DNF/Pacman)
    - nodejs (APT/DNF) ↔ node (Homebrew)
    - fd-find (APT) ↔ fd (Homebrew/Pacman)
    - kubernetes-client (DNF) ↔ kubectl (others)
    - build-essential (APT) ↔ gcc (others)
  - Comprehensive test coverage (23 tests, up from 3)

#### Week 1: Interactive Wizard & Import System

- **Interactive Setup Wizard** (`heimdal wizard`) - Onboarding in under 2 minutes
  - Three setup flows: Start fresh, Import existing, Clone repo
  - Automatic dotfile scanning in home directory
  - Package detection across all supported package managers
  - Configuration generation with preview
  - Git repository setup assistance

- **Import System** - Effortless migration from other dotfile managers
  - Import command: `heimdal import --path ~/.dotfiles`
  - Auto-detection of existing tools (Stow, dotbot, manual)
  - Direct conversion to Heimdal format
  - Preserves compatibility settings (e.g., Stow compatibility mode)
  - Extracts package information from dotbot shell commands

- **Stow Importer** - Full GNU Stow support
  - Detects `.stowrc` and Stow directory structure
  - Scans all packages automatically
  - Maps files to home directory destinations
  - Maintains Stow compatibility mode in generated config
  
- **dotbot Importer** - dotbot configuration conversion
  - Parses `install.conf.yaml`
  - Converts link directives to Heimdal format
  - Extracts package installations from shell commands
  - Supports brew and apt package extraction

- **Enhanced Package Detection**
  - Automatic categorization (Essential, Development, Terminal, Editor, Application)
  - Support for 5 package managers: Homebrew, APT, DNF, Pacman, mas
  - Filters system packages (APT/DNF) to show only user-installed
  - Smart grouping and display in wizard

- **Improved Error Messages**
  - Helpful error formatting with causes and solutions
  - Symlink error helpers with actionable advice
  - Package installation error guidance
  - Configuration error details

### Changed
- Updated README with Week 2 package intelligence features
- Added package profiles documentation
- Enhanced package name mapping documentation with examples
- Updated wizard documentation with profile selection flow
- Test suite expanded from 70 to 90 tests (29% increase)

### Technical Details
- Added `strsim` dependency for fuzzy matching (v0.11)
- Total new code: 2,709+ lines across 4 new modules
- Modules: `profiles.rs` (576 lines), `dependencies.rs` (652 lines), `database.rs` (738 lines), `mapper.rs` (expanded to 726 lines)
- All 90 tests passing

## [1.0.0] - 2026-02-06

### Added
- Initial release of Heimdal
- Core commands: `init`, `apply`, `sync`, `status`, `profiles`, `validate`
- Package manager support:
  - Homebrew (formulae and casks)
  - Mac App Store (via mas)
  - APT (Debian/Ubuntu)
  - DNF (Fedora/RHEL/CentOS)
  - Pacman (Arch/Manjaro)
- GNU Stow-compatible symlink management
- Profile-based configuration with inheritance
- Package name mapping across platforms
- Pre/post install hooks with conditional execution
- Conflict resolution for symlinks (prompt/backup/force/skip)
- Git integration with submodule support
- State management in `~/.heimdal/`
- Auto-sync functionality via cron jobs
- Rollback to previous configurations
- History command to view past changes
- Dry-run mode for all operations
- Comprehensive documentation and examples
- Installation script for easy setup

### Package Manager Features
- Automatic package name translation across platforms
- Batch installation for efficiency
- Installation status checking
- Built-in mappings for 20+ common tools
- Custom mapping support in configuration

### Symlink Features
- GNU Stow compatibility
- Reads `.stowrc` configuration
- Global and profile-specific ignore patterns
- Conflict detection and resolution strategies
- Backup of overwritten files to `~/.heimdal/backups/`
- Support for nested directory structures

### Configuration Features
- YAML-based configuration
- Profile inheritance (additive merging)
- Conditional hooks based on OS
- Multiple source types (simple packages, platform-specific)
- Validation command to check configuration syntax

### Git Features
- Clone with `--recurse-submodules`
- Pull and sync workflow
- Rollback to any commit or tag
- History viewing with colored output
- Automatic reapplication after sync

### Auto-Sync Features
- Cron-based background synchronization
- Flexible intervals: hourly, daily, weekly, custom (e.g., `30m`, `2h`)
- Quiet mode for background execution
- Status checking

### Documentation
- Comprehensive README with examples
- Example configurations (minimal, full, multi-platform)
- Contributing guidelines
- Installation script
- MIT License

[Unreleased]: https://github.com/limistah/heimdal/compare/v3.1.0...HEAD
[3.1.0]: https://github.com/limistah/heimdal/compare/v3.0.2...v3.1.0
[2.0.0]: https://github.com/limistah/heimdal/compare/v1.2.2...v2.0.0
[1.2.2]: https://github.com/limistah/heimdal/compare/v1.2.1...v1.2.2
[1.2.1]: https://github.com/limistah/heimdal/compare/v1.2.0...v1.2.1
[1.2.0]: https://github.com/limistah/heimdal/compare/v1.1.1...v1.2.0
[1.1.1]: https://github.com/limistah/heimdal/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/limistah/heimdal/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/limistah/heimdal/releases/tag/v1.0.0
