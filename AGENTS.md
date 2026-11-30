# Agents Guide

You are an expert at working with Rust CLI tools and have been onboarded to the `pullhook` codebase.

## Project Overview

**`pullhook`** is a Rust CLI tool (binary: `pullhook`) that runs commands when files change after `git pull`.
It is a drop-in replacement for the npm package `git-pull-run` (legacy top-level flags), plus a config mode
(`pullhook run` with `pullhook.json`/`.jsonc`/`.yaml`/`.toml`).

## Development Commands

Every tool is pinned in `mise.toml` (Rust included; there is no `rust-toolchain.toml`). Setup:
`mise install && pnpm install && mise run hooks`.

```bash
mise run rust:build                     # cargo build --locked
mise run rust:test                      # nextest
cargo nextest run -E 'test(name)'       # one test
mise run rust:lint                      # rustfmt, clippy -D warnings, cargo-deny, cargo-audit, cargo-shear
mise run rust:doc                       # rustdoc with -D warnings
mise run dist:check                     # generated release workflow matches dist-workspace.toml
nr docs:dev                             # serve the documentation site (also `mise run docs:dev`)
nr docs:check                           # astro check, build, and docs tests
mise run lint                           # isentinel-lint and Biome over the TypeScript, JSON, YAML, and TOML
hk fix --all && hk check --all          # every hook fixer, then every check; ALWAYS run before finishing a task
cargo clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings   # Windows-only code paths
```

## Architecture

### End-to-End Data Flow

```text
CLI parse (cli.rs) -> commands::<command> -> GitRepo::discover (git.rs) -> --hook check (hook.rs)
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

- **`hook.rs`** - `--hook post-merge|post-rewrite`: skips runs where the hook brought in no commits (amends, squash
  merges), judged from the newest HEAD reflog entry and `SQUASH_MSG`, not git's hook arguments.

- **`command_env.rs`** - The `PULLHOOK_*` variables every command gets, with the changed and matched file lists
  written to a temp dir that lives until the run ends.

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
- Every `runner::Task` carries its `PULLHOOK_*` env (`command_env.rs`), applied in `run_process`. Keep the
  `CommandEnv` alive until the tasks finish: dropping it deletes the file lists.
- On Windows, argv[0] is resolved with `which` (`.cmd` shims), and `--shell` uses `cmd.exe /d /s /c "<raw>"`
  through `raw_arg`.

### Package Manager Detection (`pm.rs`)

1. A supported manager declared in `package.json` wins: `devEngines.packageManager` (an object, or the first
   supported entry of an array), then the `packageManager` field.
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
- TypeScript, JSON, YAML, and TOML: isentinel-lint (`@isentinel/eslint-config`: oxlint, ESLint, and oxfmt through
  lint rules) plus Biome. The rules live in the `tools/lint-configurations` workspace package; `eslint.config.ts` and
  `oxlint.config.ts` only call it. `node --run lint` (or `mise run lint`) runs both, `node --run type-check` runs
  tsrs. Every JS tool version is in a `pnpm-workspace.yaml` catalog.
- Rust TOML: `tombi`. Markdown: `rumdl`. Shell: `shfmt -i 4` and shellcheck. Workflows: jactionlint
  (`.github/jactionlint.yaml`) and pinact.
- `schema.json` is generated (`pullhook schema --output schema.json`) and excluded from hk.
  `schema --check` compares JSON values anyway.

### Toolchain

- Rust 1.100.1 is pinned in `mise.toml` (with rustfmt and clippy), and cargo is routed through `mr-boxington`'s
  build cache (`mr_boxington = true`). CI sets `MBX_DISABLE=1` and restores `target/` with `Swatinem/rust-cache`.
  Edition 2024.
- `.cargo/config.toml` links the Windows MSVC build with a static CRT.
- Profiles live in `Cargo.toml`. Release uses thin LTO, one codegen unit, strip, and `panic = "abort"`.
- `clippy.toml` allows `unwrap`/`expect`/`panic`/`print` in tests. `Cargo.toml` denies them elsewhere.
- `.config/nextest.toml` defines the `ci` profile (no fail-fast) that CI selects with `NEXTEST_PROFILE=ci`.

### Commits

- Conventional commits, enforced by commitlint.

## Git Hooks (`hk.pkl`)

[hk](https://hk.jdx.dev) 2.14.0. `mise run hooks` (`hk install`) registers git config hooks that run
`mise x -- hk run <hook>` (`HK_MISE=1`); `HK=0` skips them.

- **pre-commit** (`steps = fileChecks`, which also backs `hk check`/`hk fix`): fixes and checks the staged files.
  - File hygiene.
  - Rust: cargo-fmt, then cargo-clippy, cargo-deny, cargo-audit and cargo-shear.
  - type-check (tsrs), then isentinel-lint; biome.
  - tombi for the Rust TOML, shfmt, shellcheck, jactionlint, pinact, rumdl and pkl-format.
- **pre-push:** the same checks without fixing, plus `cargo nextest` and a betterleaks scan of the pushed commits
  (`scripts/betterleaks-pre-push.ts`, run with bun, config in `.betterleaks.toml`).
- **commit-msg:** commitlint.
- **post-merge, and post-rewrite after a rebase:** `pnpm install`. hk does not pass post-rewrite's
  `rebase`/`amend` argument to steps, so the step checks for a rebase `(finish)` reflog entry.

## CI (`.github/workflows/ci.yaml`)

Jobs set up through `.github/actions/setup-rust` (mise-action plus rust-cache), with actions pinned to commit SHAs
(jactionlint and pinact enforce this). Each one runs the same `mise run` task you run locally:

- `rust-lint`: `mise run rust:lint`
- `rust-test`: clippy and nextest on Linux and macOS, and clippy on Windows, because the integration tests drive `sh`
- `rust-doc`: `mise run rust:doc`
- `dist`: `mise run dist:check`, with cargo-dist pinned in `mise.toml`
- `secrets`: betterleaks over the full history
- `documentation`: `mise run docs:check`

`.github/workflows/release.yml` is generated by cargo-dist. Never edit it by hand; hk excludes it.

## Documentation Site (`documentation/`)

Astro and Starlight, published to `docs.howmanysmall.com/pullhook` by `.github/workflows/docs.yml` (a dist
`post-announce-jobs` entry, or `mise run docs:deploy`).

- Command flags live in `src/data/cli.ts`; a test compares them with `pullhook <command> --help`.
- Config field descriptions live in `src/data/config-fields.ts`; an undescribed `schema.json` property fails the build.
- The version, release targets, changelog, and config tables are read from the repository at build time.
- Links between pages include the `/pullhook` base; a test fails on a broken one.
- `src/styles/custom.css` is the stylesheet the sloptor and small-rules docs share; only the section at its end is
  pullhook's own. Match those sites rather than restyling Starlight here.
- Colors come from `src/styles/palette.css`. Data colors are only for the home page's file map.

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
| `mise.toml` / `mise.lock` | Every tool version, Rust included, and the `rust:*`, `lint`, and `hooks` tasks |
| `hk.pkl` | Git hooks and `hk check`/`hk fix` |
| `rustfmt.toml`, `clippy.toml` | Rust formatting and test-only clippy allowances |
| `.cargo/config.toml` | Static CRT for the Windows MSVC target |
| `.config/nextest.toml` | nextest `ci` profile |
| `deny.toml` | Dependency license/advisory policy for the shipped targets |
| `.betterleaks.toml`, `_typos.toml` | Secret scanning and spelling |
| `.github/jactionlint.yaml` | Workflow lint profile |
| `package.json`, `pnpm-workspace.yaml` | JS tooling: pnpm (`devEngines`), catalogs, and the `tools/*` workspace |
| `eslint.config.ts`, `oxlint.config.ts`, `tools/` | isentinel-lint configuration |
| `biome.jsonc`, `.oxfmtrc.json` | Biome and oxfmt settings |
| `dist-workspace.toml` | `cargo-dist` release configuration, including the `release-notes` post-announce job |
| `communique.toml` | Instructions and model for the release notes communique writes |
| `schema.json` | Generated config JSON Schema |

## Release

`cargo-release` handles versioning and `cargo-dist` handles distribution; see [RELEASE.md](./RELEASE.md). Write the
notes under `## [Unreleased]` in `CHANGELOG.md` (the release commit dates them), then run
`./scripts/release.sh <major|minor|patch>` on `main`. After cargo-dist publishes the release,
`.github/workflows/release-notes.yml` (a dist `post-announce-jobs` entry) replaces the notes part of its body with
communique's notes (`communique.toml`), keeping dist's install and download sections: `scripts/mark-release-notes.sh`
adds the markers `--preserve-sections` needs. `mise run release-notes <tag>` regenerates them locally.

Artifacts go to GitHub Releases and shell/PowerShell installers, for `aarch64`
and `x86_64` on macOS, Linux and Windows.
