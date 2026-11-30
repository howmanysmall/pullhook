# Changelog

All notable changes to this project are documented here.

Following [Keep a Changelog](https://keepachangelog.com/en/1.0.0/) and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

pullhook 2.0 removes CLI surface that only described the CLI itself, and fixes how pullhook behaves after rebase
pulls, deleted packages, and closed pipes.

### Removed (breaking)

- The Homebrew formula is no longer published; its release job had failed since 1.1.0. Install with the shell or
  PowerShell installer, or `cargo install`.

- The npm installer package is gone. It was never published to the npm registry, so the `npm install` command on
  release pages always failed.

- The catalog subcommands `shells`, `formats`, `managers`, `categories`, `examples`, `commands`, and `codes`.
  `--help`, the README, and `--json` output cover the same ground. The README documents the JSON `code` values.

- Every `--*-only` output flag, plus `rules --markdown`. Use `--json` with `jq` instead:

  | Removed | Replacement |
  | --- | --- |
  | `run/explain --summary-only` | `--json \| jq .summary` |
  | `run/explain --commands-only` | `--dry-run --json \| jq -r '.entries[] \| .. \| .command? // empty'` |
  | `run/explain --changed-files-only` | `--json \| jq -r '.changedFiles[]'` |
  | `run/explain --matched-files-only` | `--json \| jq -r '.matchedFiles[]'` |
  | `run/explain --matched-rules-only` | `--json \| jq -r '.entries[] \| .. \| select(.status? == "match") \| .name'` |
  | `rules --names-only/--count-only` | `rules --json \| jq -r '.selectors[]'` / `jq '.selectors \| length'` |
  | `rules --commands-only/--patterns-only/--exclude-patterns-only/--fail-text-only` | `rules --json \| jq '.commands'` (or `.patterns`, `.excludePatterns`, `.failText`) |
  | `config --path-only/--format-only/--exists-only/--source-only` | `config --json \| jq -r .path` (or `.format`, `.exists`, `.source`) |
  | `validate --path-only` | `validate --json \| jq -r .path` |
  | `doctor --checks-only/--codes-only` | `doctor --json \| jq '.checks'` |
  | `init --dry-run --path-only/--format-only/--action-only` | `init --dry-run --json \| jq -r .path` (or `.format`, `.action`) |

### Added

- `--hook post-merge|post-rewrite` (legacy mode and `pullhook run`) does nothing when the git hook fired without
  bringing in commits: `post-rewrite` skips `git commit --amend`, and `post-merge` skips squash merges. It reads the
  HEAD reflog instead of git's hook arguments, so it works under hk and other hook managers. The README's hook
  recipes use it instead of the `git reflog … | grep '(finish)'` guard.
- Commands receive `PULLHOOK_ROOT`, `PULLHOOK_BASE`, `PULLHOOK_HEAD`, and `PULLHOOK_CHANGED_FILE_LIST` /
  `PULLHOOK_MATCHED_FILE_LIST` (files listing the changed paths, and the ones that made that command run).

### Changed (behavior)

- Each task directory runs once, even when several of its files matched. Previously `package.json` and
  `package-lock.json` both changing started two `npm install`s in parallel in the same directory. `--unique-cwd` is
  still accepted but hidden, since it no longer does anything.
- Matched directories that the pull deleted are reported as skipped (`skippedDirs` in JSON) instead of failing to
  spawn and exiting 1.
- When only one command runs at a time, its output streams live (for example `npm install` from `--install`).
  Parallel tasks are still captured and printed in order.
- Commands no longer read pullhook's stdin.
- Patterns follow picomatch on two more points: a leading `!` negates a single pattern, and a leading `./` is
  ignored. Previously both silently matched nothing. In a config `changed` list, `!` entries are exclusions, as in
  lint-staged: `["src/**", "!src/generated/**"]` means `src/**` without generated files.
- `--install` and config `install` rules only detect a package manager when an install-related file changed, so a
  stale extra lock file no longer fails unrelated pulls. The manager declared in `package.json` now wins,
  which also resolves lock-file ambiguity: `devEngines.packageManager` (an object or an array; pnpm writes every
  manager except Yarn there), then the `packageManager` field.
- `--debug` logs go to stderr instead of stdout.
- Error messages no longer repeat their cause, in either stderr or JSON `details`.
- Bare repositories report the JSON code `bare_repository` instead of `message`.
- Explicit changed files (`--changed-file`, `--changed-files-file`, `--changed-files-stdin`) are normalized:
  `./`, `\` separators, and absolute paths inside the repo all work. An empty list counts as explicit instead of
  falling back to the git diff.
- `schema --check` compares JSON values, so a formatter rewriting `schema.json` no longer makes it "out of date".

### Fixed

- After `git pull --rebase` (`pull.rebase=true`), pullhook diffed against `HEAD@{1}`, which equals the new HEAD, so
  it saw no changes or only the last local commit. Right after a rebase, bases equal to HEAD are now skipped and
  `ORIG_HEAD` (the pre-rebase tip) is used. Same-commit moves such as `checkout -b` still report no changes. The
  README documents the `post-rewrite` hook that rebase pulls need.
- An implicit diff base whose objects are missing (shallow clones) falls through to the next candidate instead of
  aborting.
- Piping output into a reader that exits early (`pullhook … | head -1`) no longer panics.
- Commands that fail to start now say why (`spawn error: program not found`) without `--debug`.
- On Windows, `npm`/`pnpm`/`yarn` `.cmd` shims are found, and `--shell` passes the command to `cmd.exe` verbatim.
- A pattern with many extglob groups could take minutes to expand. Expansion is now capped at 256 globs.
- `init --format toml` wrote a file that `validate` rejected (unquoted `$schema` key).
- `run --json`/`explain --json` printed nothing when install detection failed. `--rule` also no longer fails on an
  unselected install rule's detection.
- JSON `failText` was filled in for rules and groups that passed.
- A parallel group's `jobs` is capped at its rule count; `jobs: 100000` used to ask rayon for 100000 threads.
- The checked-in `schema.json` was stale and flagged valid `install: false` rules as errors in editors.
- `doctor --json` help text no longer mentions fields doctor does not emit.

### Dependencies and tooling

- `serde_yaml` (deprecated, built on the unmaintained `unsafe-libyaml`) is replaced by `serde-saphyr`. YAML errors
  now point at the offending line.
- `gix` 0.80 → 0.91 with default features off (`basic`, `max-performance`, `sha1`): 266 → 224 dependencies
  and no audit warnings.
- `toml` 1.x, `jsonc-parser` 0.34, `clap` 4.6, and `cargo update` (fixes RUSTSEC-2026-0204 in crossbeam-epoch).
- Rust 1.93.1 → 1.100.1, pinned in `mise.toml` with every other tool. `rust-toolchain.toml` is gone.
- Clippy denies `unwrap`, `expect`, `panic!`, `dbg!`, `todo!`, `unimplemented!`, and `print!` outside tests.
- Git hooks moved from lefthook to hk (`hk.pkl`), following the same tooling setup as rotor:
  - pre-commit fixes and checks staged files with rustfmt, clippy, cargo-deny, cargo-audit, cargo-shear, tsrs,
    isentinel-lint, biome, tombi, shfmt, shellcheck, jactionlint, pinact, rumdl, pkl-format, and file-hygiene
    checks.
  - pre-push adds nextest and a betterleaks scan of the pushed commits.
  - post-merge and post-rewrite (after a rebase) run `pnpm install`.
  - Install the hooks with `mise run hooks`.
- pnpm 12 replaces aube: `pnpm-workspace.yaml` catalogs pin every JS tool, and `package.json` declares pnpm in
  `devEngines`.
- The TypeScript, JSON, YAML, and TOML are linted by isentinel-lint (`@isentinel/eslint-config` 8: oxlint, ESLint,
  and oxfmt) through the `tools/lint-configurations` workspace package, and type-checked by tsrs. `mise run lint`
  runs it with Biome. `.oxlintrc.json` is replaced by `oxlint.config.ts`.
- betterleaks replaces gitleaks (`.betterleaks.toml`). typos, `clippy.toml`, `.config/nextest.toml`,
  `.gitattributes`, and a target-scoped `deny.toml` are new.
- CI runs the local `mise run rust:*` tasks through a `setup-rust` action:
  - lint, then tests on Linux and macOS, plus clippy on Windows
  - docs, the cargo-dist workflow check, and a betterleaks history scan
  - actions pinned to commit SHAs, with explicit permissions and timeouts
- Releases get their notes from communique (`communique.toml`, run by a cargo-dist post-announce job), falling back
  to the `CHANGELOG.md` section, which `cargo release` now dates automatically. `RELEASE.md` no longer claims
  checksums or a self-updater, neither of which the release produces.
- `scripts/pre-commit.sh` is gone. `hk fix --all && hk check --all` replaces it, and `scripts/pre-release.sh` runs
  `hk check --all`, the tests, and the dist check.
- `src/main.rs` (5.8k lines) is split into `src/commands/*` and `src/json_error.rs`.

## [1.1.1] - 2026-05-13

### Changed

- Point the config `$schema` URL at the raw GitHub file.
- Development tooling updates (skills workspace, formatter configuration).

## [1.1.0] - 2026-05-09

### Added

- Config mode: `run`, `explain`, `validate`, `doctor`, `config`, `rules`, `schema`, and `init` with JSON, JSONC,
  YAML, and TOML configs, parallel groups, `failText`, and `--rule` selectors.
- `--json` output with stable `code` values for every command, including legacy mode.
- Catalog subcommands and `--*-only` output flags (removed in 2.0).

## [1.0.0] - 2026-03-10

Initial release of pullhook.

### Added

- Core CLI functionality for running commands when files change after `git pull`
- Native Git operations using `gix` library (no Git CLI dependency)
- Glob pattern matching with bash extglob support (`+(a|b)`, `*(a|b)`, `?(a|b)`, `@(a|b)`, `!(a|b)`)
- Parallel command execution with bounded concurrency via `rayon` (default: min(CPUs, 8))
- Shell word parsing for safe command execution
- Package manager detection (npm, yarn, pnpm, bun) via lock files and config files
- Diff base resolution with fallback chain:
  - Explicit `--base` flag
  - `HEAD@{1}` (reflog)
  - `ORIG_HEAD` (merge/pull)
  - `HEAD~1` (fallback for shallow clones)
- Tracing and logging with `tracing-subscriber` and environment filter
- Completion subcommand for generating shell completion scripts (bash, zsh, fish, elvish, powershell)
- Styled terminal output with compact layout and automatic TTY detection
- Automated multi-platform releases via `cargo-dist`:
  - macOS (aarch64, x86_64)
  - Linux (aarch64, x86_64)
  - Windows (aarch64, x86_64)
  - Homebrew tap
  - npm package
  - Shell and PowerShell installers
- MCP (Model Context Protocol) integration with `create-pull-request` command

### Changed

- Replaced Git CLI calls with native `gix` implementation for better performance and reliability
- Consolidated core logic and internal types for cleaner architecture
- Optimized diff resolution and task execution flow
- Unified debug and non-debug output paths for consistent behavior
- Simplified distribution and release workflow configuration

### Infrastructure

- Rust toolchain 1.93.1 with edition 2024
- CI/CD pipeline with GitHub Actions including:
  - Formatting checks (`cargo fmt`)
  - Linting (`cargo clippy` with all, pedantic, and nursery lints)
  - Testing (`cargo nextest`)
  - Security audits (`cargo audit`)
  - Dependency policy enforcement (`cargo deny`)
  - Dead code detection (`cargo shear`)
  - Secret scanning (`gitleaks`)
- Build caching with `sccache`
- Git hooks via `lefthook` (pre-commit and pre-push)
- Dependabot configuration for automated dependency updates (Cargo, GitHub Actions, npm)
- Comprehensive development tooling:
  - Biome for JSON/JSONC formatting
  - Tombi for TOML formatting
  - rumdl for Markdown formatting
  - lint-staged for pre-commit checks

### Security

- Secret scanning on commits and pull requests via `gitleaks`
- Dependency vulnerability monitoring via `cargo audit`
- Dependency license and policy enforcement via `cargo deny`
- Unsafe code forbidden via Rust lint configuration

[Unreleased]: https://github.com/howmanysmall/pullhook/compare/v1.1.1...HEAD
[1.1.1]: https://github.com/howmanysmall/pullhook/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/howmanysmall/pullhook/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/howmanysmall/pullhook/releases/tag/v1.0.0
