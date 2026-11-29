# Agents Guide

You are an expert at working with Rust CLI tools and have been onboarded to the `pullhook` codebase.

## Project Overview

**`pullhook`** is a Rust CLI tool (binary: `pullhook`) that runs commands when files change after `git pull`.
It is a drop-in replacement for the npm package `git-pull-run` (legacy top-level flags), plus a config mode
(`pullhook run` with `pullhook.json`/`.jsonc`/`.yaml`/`.toml`).

## Development Commands

```bash
cargo build
cargo nextest run                       # all tests
cargo nextest run -E 'test(name)'       # one test
bash ./scripts/pre-commit.sh            # format + every check; ALWAYS run before finishing a task
```

The checks CI requires, if you want to run them one at a time:

```bash
cargo fmt --all --check
cargo clippy --all-targets --all-features -- -D warnings
cargo clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings   # Windows-only code paths
cargo audit
cargo deny check
cargo shear
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --document-private-items
```

JS tooling (formatters, commitlint) is installed with `aube install`.

## Architecture

### End-to-End Data Flow

```text
CLI parse (cli.rs) -> commands::<command> -> GitRepo::discover (git.rs)
  -> resolve diff base -> changed files -> match globs (matcher.rs / config.rs)
  -> plan task dirs (runner.rs) -> run: stream live (sequential) or capture (parallel, rayon)
  -> render text (output.rs) or JSON (commands/*, json_error.rs)
```

### Module Responsibilities (`src/`)

- **`main.rs`** - Parses the CLI, dispatches to `commands`, prints `error: {error:#}` and exits 1, and sets up
  tracing (stderr only).

- **`cli.rs`** - `clap` derive definitions. `--install` implies `--once` and conflicts with `--pattern`/`--command`.

- **`commands/`** - One module per command:
  - `legacy` (top-level flags)
  - `run` (`run` and `explain`, which share config evaluation)
  - `validate`, `doctor`, `show_config` (`config`), `rules`, `init`
  - `generated` (`schema`/`completion`, with `--check`)

  Shared helpers live in `commands/mod.rs`.

- **`json_error.rs`** - Maps errors to JSON documents with stable `code` values and `details`.

- **`config.rs`** - Config discovery, parsing (`serde_json`, `jsonc-parser`, `serde-saphyr`, `toml`),
  validation, rule evaluation, `failText` templates, the starter configs, and the JSON Schema.

- **`git.rs`** - Repository discovery, diff-base resolution, and changed files via `gix` (no git CLI).

- **`matcher.rs`** - `globset` matching with an extglob shim, leading-`!` negation, and leading-`./` stripping.

- **`pm.rs`** - Package-manager detection for `--install` and config `install: true` rules.

- **`runner.rs`** - Task planning, command spawning, and parallel execution.

- **`output.rs`** - Text rendering (plain/compact/styled).

- **`stdio.rs`** - The `out!`/`outln!`/`err!`/`errln!` macros.

- **`error.rs`** - `PullhookError` (`thiserror`) and `chain_message`.

### Diff Base Resolution (`git.rs`)

1. An explicit `--base` is used as-is.
2. Otherwise the first usable candidate of `HEAD@{1}`, `ORIG_HEAD`, `HEAD~1` is used.
   - Only when the newest HEAD reflog entry is a rebase `… (finish): …`, a candidate equal to HEAD is skipped, so
     `ORIG_HEAD` (the pre-rebase tip) wins. Other same-commit moves (`checkout -b`, `stash`, `reset --hard HEAD`)
     keep `HEAD@{1}` and its empty diff; skipping there would re-run commands for an old pull.
   - A candidate whose objects can't be read (a shallow clone) is skipped too.
3. Changed files come from a tree-to-tree diff with porcelain semantics: renames report the new path, and deleted
   files are included.

### Execution (`runner.rs`)

- `plan_task_dirs` puts each directory in the plan once, in first-match order. Directories that no longer exist
  go to `TaskPlan::missing` and are reported as skipped.
- `run_tasks` (rayon, default jobs `min(CPUs, 8)`) captures output per task and returns results in task order.
  `run_tasks_streaming`/`run_task_streaming` run sequentially with inherited stdio and a `StreamObserver` for live
  labels.
- Callers stream only when `legacy::should_stream` holds: not debug, and one task or `--jobs 1`. `--json` and
  config `--quiet` always capture.
- Child stdin is always null.
- On Windows, argv[0] is resolved with `which` (`.cmd` shims), and `--shell` uses `cmd.exe /d /s /c "<raw>"`
  through `raw_arg`.

### Package Manager Detection (`pm.rs`)

1. A `package.json` `packageManager` field naming a supported manager wins.
2. Otherwise lock files decide; two different managers' lock files are ambiguous, which is an error.
3. Otherwise config files decide (`deno.json(c)` means deno, `package.json` means npm).

Callers check `any_install_pattern()` before reporting a detection error. If no install-related file changed,
`--install` (and a config `install` rule) does nothing instead of failing.

### Patterns (`matcher.rs`)

- Extglobs `+(..)`, `*(..)`, `?(..)`, `@(..)` and `!(..)` are expanded into separate `GlobMatcher`s. Nested
  extglobs are an error, and expansion is capped at 256 patterns.
- A leading `!` (not `!(`) negates a single pattern, and a leading `./` is ignored, as in picomatch.
- In config `changed` lists, `config::split_negated_changed` moves `!` entries to `exclude`, as in lint-staged. A
  list of only `!` entries gets an implicit `**` include. Without that, OR-ing a negated entry would match almost
  every file.

## Conventions

### Output

- Never use `println!`/`eprintln!`. Use `outln!`/`errln!` (and `out!`/`err!`) from `stdio.rs`, which stop
  writing to a closed pipe instead of panicking.
- `--json` prints exactly one document on stdout. Tracing goes to stderr.

### Errors

- Domain errors are typed in `error.rs`. `anyhow` is used in `commands/` and `main`.
- A variant with a `#[source]` must not repeat `{source}` in its message: `{:#}` and JSON `details` walk the chain.
  Use `error::chain_message` wherever a `PullhookError` is shown without anyhow.

### Lints and Visibility

- `clippy::all`, `pedantic` and `nursery` are warnings, and CI denies warnings.
- `unsafe_code` is forbidden. `missing_docs` warns.
- Use bare `pub` for items that cross modules and `pub(super)` inside `commands/`. `redundant_pub_crate` rejects
  `pub(crate)` in this binary crate.

### Tests

- Integration tests are black-box (`assert_cmd`) in `tests/integration.rs`, `tests/output_debug.rs` and
  `tests/output_non_debug.rs`. The output contract lives in `tests/output/contract.md`.
- Unit tests sit next to the code: `git.rs` builds real repositories (including a rebase pull), and `config.rs`
  loads one config written in all four formats.
- Assert behavior, not implementation details.

### Formatting

- Rust: `rustfmt.toml` (hard tabs, 120 columns, 2024 style).
- JSON/JSONC: Biome and oxfmt. TOML: `tombi`. Markdown: `rumdl`.
- `schema.json` is generated (`pullhook schema --output schema.json`). `schema --check` compares JSON values, so
  formatter rewrites are fine.

### Toolchain

- Rust 1.100.1 is pinned in `rust-toolchain.toml` **and** `mise.toml`, which would otherwise override it. Edition
  2024.
- `sccache` is the rustc wrapper (`.cargo/config.toml`), and incremental builds are disabled.
- The release profile uses thin LTO, one codegen unit, strip, and `panic = "abort"`.

### Commits

- Conventional commits, enforced by commitlint.

## Git Hooks (`lefthook.jsonc`)

- **pre-commit:** formatters on staged files (Biome, oxfmt, rumdl, tombi, rustfmt), then `cargo audit`,
  `cargo clippy`, `cargo deny`, `cargo shear` and `gitleaks` in parallel.
- **pre-push:** `cargo nextest run --no-tests=pass`.
- **post-merge, and post-rewrite on rebase:** `aube install`.
- **commit-msg:** commitlint.

## CI (`.github/workflows/ci.yaml`)

Required:

- fmt
- clippy
- tests on Ubuntu and macOS
- Windows build and clippy
- audit
- deny
- shear
- gitleaks
- docs
- the cargo-dist release workflow check

Informational on PRs: `cargo-bloat` and the `cargo-zigbuild` smoke test.

## Key Dependencies

- `clap`/`clap_complete`: the CLI and shell completions
- `gix` (`default-features = false`; `basic`, `max-performance`, `sha1`): git without the git CLI
- `globset`: globs
- `rayon`: parallel execution
- `shell-words`: command parsing
- `which` (Windows only): `PATHEXT` program lookup
- `serde`, `serde_json`, `jsonc-parser`, `serde-saphyr`, `toml`: config parsing and JSON output
- `thiserror`/`anyhow`: errors
- `tracing`/`tracing-subscriber`: debug logging

## Important Configuration Files

| File | Purpose |
| --- | --- |
| `rust-toolchain.toml`, `mise.toml` | Rust version pin (keep them in sync) |
| `rustfmt.toml` | Rust formatting |
| `.cargo/config.toml` | sccache, profiles |
| `deny.toml` | Dependency license/advisory policy |
| `lefthook.jsonc` | Git hooks |
| `dist-workspace.toml` | `cargo-dist` release configuration |
| `schema.json` | Generated config JSON Schema |

## Release

`cargo-release` handles versioning and `cargo-dist` handles distribution; see [RELEASE.md](./RELEASE.md). Update
`CHANGELOG.md`, then run `cargo release <major|minor|patch>`.

Artifacts go to GitHub Releases, Homebrew (`howmanysmall/pullhook`), and shell/PowerShell installers, for `aarch64`
and `x86_64` on macOS, Linux and Windows.
