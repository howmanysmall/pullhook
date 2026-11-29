# Contributing To `pullhook`

Thank you for your interest in contributing to **pullhook**! This guide will help you get started.

## Quick Start

### Prerequisites

- [mise](https://mise.jdx.dev/). It installs everything else from `mise.toml`: the pinned Rust toolchain, hk,
  cargo-nextest, cargo-deny, cargo-audit, cargo-shear, betterleaks, and the linters.

### Setup

```bash
git clone https://github.com/howmanysmall/pullhook.git
cd pullhook
mise install       # tools pinned in mise.toml / mise.lock
pnpm install       # JS tooling (isentinel-lint, biome, commitlint)
mise run hooks     # install the hk git hooks into this clone
```

## Development Commands

```bash
mise run rust:build                  # debug build
mise run rust:test                   # all tests (nextest)
cargo nextest run -E 'test(name)'    # one test
mise run rust:lint                   # rustfmt, clippy, cargo-deny, cargo-audit, cargo-shear
mise run rust:check                  # lint, then test
mise run rust:doc                    # API docs with warnings denied
mise run rust:install                # install the binary from this checkout
mise run lint                        # isentinel-lint (oxlint, ESLint) and Biome on the TS/JSON/YAML/TOML
mise run type-check                  # tsrs over the TypeScript
```

### Git Hooks (`hk.pkl`)

[hk](https://hk.jdx.dev) runs the hooks:

- **pre-commit:** fixes and checks the staged files (formatting, clippy, cargo-deny, cargo-audit, cargo-shear,
  isentinel-lint, biome, tsrs, shellcheck, jactionlint, pinact, rumdl, and file hygiene).
- **commit-msg:** commitlint.
- **pre-push:** the same checks without fixing, plus the tests and a betterleaks scan of the pushed commits.
- **post-merge, and post-rewrite after a rebase:** `pnpm install`.

```bash
hk check --all                 # every check against the whole repository
hk fix --all                   # every fixer against the whole repository
HK=0 git commit                # skip the hooks once
HK_SKIP_STEPS=cargo-test git push
```

## Commit Convention

This project uses **Conventional Commits**, enforced by commitlint (`commitlint.config.ts`):

```text
<type>(<scope>): <subject>

<body>

<footer>
```

### Allowed Types

| Type       | Description                                                          |
| ---------- | -------------------------------------------------------------------- |
| `feat`     | A new feature                                                        |
| `fix`      | A bug fix                                                            |
| `refactor` | A code change that neither fixes a bug nor adds a feature            |
| `docs`     | Documentation only changes                                           |
| `style`    | Changes that do not affect the meaning of the code (formatting, etc) |
| `test`     | Adding missing tests or correcting existing tests                    |
| `chore`    | Maintenance tasks                                                    |
| `perf`     | A code change that improves performance                              |
| `ci`       | CI configuration                                                     |
| `build`    | Build system, dependencies, and tooling                              |

### Rules

- **Header:** at most 72 characters, with no trailing period.
- **Type and scope:** lowercase. The scope is optional.
- **Subject:** required, and lowercase after the colon.
- **Breaking changes:** use a `!` after the type/scope and include a `BREAKING CHANGE:` footer.

### Examples

✅ **Valid commits:**

```text
feat(cli): add --install flag for automatic package manager detection

When --install is provided, detect the package manager and configure
the project accordingly. This implies --once behavior.
```

```text
feat(api)!: redesign changed file detection

BREAKING CHANGE: The changed file detection algorithm now uses a
different diff base resolution chain. Users relying on the previous
behavior should update their workflows.
```

❌ **Invalid commits:**

```text
# Missing type
add new feature

# Trailing period
feat: add new feature.

# Uppercase subject
feat: Add new feature
```

## Pull Requests

1. Create a feature branch from `main`.
2. Make your changes following the commit convention above.
3. Run `mise run rust:check` and `hk check --all`.
4. Push your branch and open a pull request. CI (`.github/workflows/ci.yaml`) runs:
   - `rust-lint`: `mise run rust:lint`
   - `rust-test`: clippy and nextest on Linux and macOS, and clippy on Windows
   - `rust-doc`
   - `dist`: checks the generated release workflow
   - `secrets`: a betterleaks scan of the full history

## Code Standards

- **Error Handling**: Use typed errors via `thiserror` in `error.rs`. Reserve `anyhow::Result` for the command layer.
- **Safety**: `unsafe` code is forbidden.
- **Formatting**: Follow `rustfmt.toml` rules (hard tabs, 120 width, 2024 edition rules).
- **Linting**: `clippy::all`, `clippy::pedantic`, and `clippy::nursery` warnings must be addressed.
  - `unwrap`, `expect`, `panic!`, `dbg!`, `todo!`, and `print!` are denied outside tests (`Cargo.toml`, `clippy.toml`).
  - Write output with the `outln!`/`errln!` macros.

## Releases

Releases are managed by `cargo-release` and `cargo-dist`; see [RELEASE.md](./RELEASE.md). Artifacts are published to
GitHub Releases, Homebrew (`howmanysmall/pullhook`), and the shell/PowerShell installers.

## Questions?

Open an issue for bugs or feature requests. For questions, start a discussion on
GitHub.
