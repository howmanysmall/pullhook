# `pullhook`

[![CI](https://github.com/howmanysmall/pullhook/actions/workflows/ci.yaml/badge.svg)](https://github.com/howmanysmall/pullhook/actions/workflows/ci.yaml)
[![Release](https://github.com/howmanysmall/pullhook/actions/workflows/release.yml/badge.svg)](https://github.com/howmanysmall/pullhook/actions/workflows/release.yml)

`pullhook` runs commands when files changed by `git pull` match a glob pattern. Run it from a git hook and
`npm install` (or anything else) happens only when the pull actually touched the files it depends on.

It is a drop-in replacement for [`git-pull-run`](https://www.npmjs.com/package/git-pull-run), plus:

- the right diff base after merge, fast-forward **and rebase** pulls
- no shell unless you ask for one (`--shell`), and npm/pnpm/yarn `.cmd` shims work on Windows
- each matched directory runs once, in parallel up to `--jobs`, with live output when only one command runs
- `--install` detection for npm, yarn, pnpm, bun, deno, vlt, and aube, honoring the manager `package.json`
  declares
- `--dry-run` previews and `--json` output for scripts
- a config mode with named rules, parallel groups, custom failure text, and a JSON Schema

Upgrading from 1.x? The catalog subcommands and `--*-only` flags are gone; see [CHANGELOG.md](./CHANGELOG.md).

## Install

```bash
# macOS and Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/howmanysmall/pullhook/releases/latest/download/pullhook-installer.sh | sh

# Windows (PowerShell)
irm https://github.com/howmanysmall/pullhook/releases/latest/download/pullhook-installer.ps1 | iex

# Homebrew
brew install howmanysmall/pullhook/pullhook

# From a checkout
cargo install --path .
```

## Hook Setup

`git pull` runs the `post-merge` hook after a merge or fast-forward. A rebase pull (`git pull --rebase` or
`pull.rebase=true`) that replays local commits runs `post-rewrite` **instead**, so install pullhook in both:

```sh
#!/usr/bin/env sh
# .git/hooks/post-merge
pullhook --install --hook post-merge --message "Dependency files changed. Running install..."
```

```sh
#!/usr/bin/env sh
# .git/hooks/post-rewrite
pullhook --install --hook post-rewrite --message "Dependency files changed. Running install..."
```

Make both executable with `chmod +x .git/hooks/post-merge .git/hooks/post-rewrite`.

`--hook` makes pullhook do nothing when the hook fired without bringing in commits. It reads the HEAD reflog, so it
works under hook managers that don't pass git's hook arguments:

- `post-merge` runs after a pull or merge, including a rebase pull with no local commits (git fast-forwards those).
  It skips a squash merge, which doesn't move HEAD.
- `post-rewrite` runs after a rebase. It skips `git commit --amend`, which fires the same hook.

A skipped hook prints one line and exits 0. `pullhook run` (config mode) takes the same flag. With
[hk](https://hk.jdx.dev), the same setup in `hk.pkl` is:

```pkl
hooks {
  ["post-merge"] {
    steps {
      ["pullhook"] { check = "pullhook --install --hook post-merge" }
    }
  }
  ["post-rewrite"] {
    steps {
      ["pullhook"] { check = "pullhook --install --hook post-rewrite" }
    }
  }
}
```

## Usage

```text
Usage: pullhook [OPTIONS]
       pullhook <COMMAND>

Commands:
  run         Run configured pullhook rules
  explain     Explain which configured rules match changed files
  validate    Validate the pullhook config file
  doctor      Inspect repository and config readiness
  config      Show the resolved pullhook config path
  rules       List configured rule and group names
  schema      Print or write the pullhook JSON Schema
  init        Create a starter pullhook config file
  completion  Generate shell completion scripts
  help        Print this message or the help of the given subcommand(s)

Legacy one-off options:
  -p, --pattern <glob>     Pattern to match files
  -c, --command <command>  Execute command for each matched file
  -s, --script <script>    Execute npm script for each matched file
  -i, --install            Detect package manager and run install
  -m, --message <message>  Print message if any matches are found
  -d, --debug              Enable debug logging
      --render <mode>      Control non-debug ANSI styling (`auto`, `always`, `never`)
      --no-color           Disable ANSI styling in non-debug output
  -o, --once               Run command once in repo root if any match
      --base <rev>         Override the git base revision
      --jobs <n>           Max concurrent jobs
      --shell              Run --command via a shell
      --dry-run            Print planned commands and exit
      --json               Print machine-readable JSON instead of text output
      --hook <name>        Skip unless the git hook running pullhook brought in commits
```

Each subcommand has its own `--help` with examples.

## Examples

```bash
# Reinstall in every package whose lockfile changed
pullhook --pattern "packages/*/package-lock.json" --command "npm install"

# Run once from the repo root if any of them changed
pullhook --pattern "packages/*/package-lock.json" --command "npm install" --once

# Detect the package manager and install
pullhook --install

# Preview without running anything
pullhook --pattern "**/*.rs" --command "cargo test" --dry-run
pullhook --pattern "**/*.rs" --command "cargo test" --dry-run --json

# Shell features need --shell
pullhook --pattern "migrations/**" --command "make migrate && make seed" --shell

# Limit parallel work
pullhook --pattern "packages/*/package-lock.json" --command "npm install" --jobs 4
```

## How Changes Are Detected

**Diff base.** `--base <rev>` wins when given. Otherwise pullhook tries, in order:

1. `HEAD@{1}`: HEAD before the last update (a merge or fast-forward pull, or a branch switch)
2. `ORIG_HEAD`: the tip before a rebase or merge
3. `HEAD~1`: for fresh or shallow clones without history

Right after a rebase (a rebase pull, or `git rebase`), a candidate equal to `HEAD` is skipped, so `ORIG_HEAD`
(the pre-rebase tip) is used. Rebases leave HEAD reflog entries that already point at the new HEAD, which would
otherwise hide every upstream change. Other moves that keep the commit, like `git checkout -b`, `git stash` or
`git reset --hard HEAD`, still report no changes. A candidate whose objects are missing, as in a shallow clone, is
also skipped.

**Changed files** follow `git diff --name-only <base> HEAD`. A renamed file reports its new path, and a deleted
file still counts as changed.

**Where commands run.** By default each command runs in the directory of every matched file, and each directory
runs once even when several of its files matched (`package.json` and `package-lock.json`). A directory deleted by
the pull is reported as skipped rather than failing the run. With `--once`, the command runs one time from the
repository root.

**Patterns** use [globset](https://docs.rs/globset) syntax, plus:

- `*` stays within one path segment and `**` crosses segments
- bash extglobs `+(a|b)`, `*(a|b)`, `?(a|b)`, `@(a|b)`, and `!(a|b)` (not nested)
- a leading `!` negates a single pattern (`--pattern '!*.md'` matches every file except Markdown), and a leading
  `./` is ignored, as in picomatch
- unlike picomatch's default, `*` also matches dotfiles

## Command Environment

Every command pullhook runs gets these variables:

| Variable | Value |
| --- | --- |
| `PULLHOOK_ROOT` | The repository root |
| `PULLHOOK_BASE` | The diff base's commit id |
| `PULLHOOK_HEAD` | `HEAD`'s commit id |
| `PULLHOOK_CHANGED_FILE_LIST` | Path to a file listing every changed path |
| `PULLHOOK_MATCHED_FILE_LIST` | Path to a file listing the changed paths that made this command run |

The matched files are the ones in the command's directory, every match with `--once`, or the rule's own matches in
config mode. Both lists hold one path per line, relative to the repository root, and are deleted when pullhook exits.
`PULLHOOK_BASE` and `PULLHOOK_HEAD` are unset when the changed files came from `--changed-file`,
`--changed-files-file`, or `--changed-files-stdin`, or when no diff base existed (`runIfBaseMissing`).

```bash
# Show what changed in each package before reinstalling it
pullhook --pattern "packages/*/package.json" --shell \
  --command 'git diff --stat "$PULLHOOK_BASE" "$PULLHOOK_HEAD" -- . && npm install'

# Apply only the migrations the pull added
pullhook --pattern "migrations/*.sql" --once --shell \
  --command 'while read -r file; do psql -f "$file"; done < "$PULLHOOK_MATCHED_FILE_LIST"'
```

On Windows, `--shell` runs `cmd.exe`, so the variables are `%PULLHOOK_BASE%` and so on.

## Output

Text output goes to stdout, and failure reports go to stderr.

- When only one command runs at a time (a single matched directory, `--once`, `--install`, or `--jobs 1`), its
  output streams live under its label, so a long `npm install` shows progress.
- When several directories run in parallel, each command's output is captured and printed afterwards, in task
  order, so parallel output never interleaves.
- `--json` always captures output and prints a single JSON document. `--debug` streams everything and writes its
  logs to stderr.
- Commands never read pullhook's stdin. Styling follows `--render auto|always|never`, `--no-color`, `NO_COLOR`,
  `CLICOLOR`, and `CLICOLOR_FORCE`.

Plain output (`--render never`) for a successful run:

```text
Prepare
pattern: packages/a/package-lock.json

Discovery
changed: 2
matched: 1

Tasks
directory: packages/a
command: npm install
up to date, audited 1 package in 312ms
[ok] success

Summary
matched files: 1
task dirs: 1
passed: 1
failed: 0
interrupted: 0
[ok] all tasks passed
```

A failed command prints its block on stdout and a report on stderr:

```text
[error] task failed
cwd: packages/a
command: npm install
status: exit code 1
error: 1 task(s) failed
```

The exit code is `0` when every command succeeded or nothing matched, `1` when something failed, and `2` for
invalid arguments.

## `--install` Detection

`pullhook --install` picks a package manager from the repository root:

1. The manager `package.json` declares:
   - `devEngines.packageManager`, for example `{ "name": "pnpm", "version": "^12.0.0" }`. With an array of entries,
     the first one pullhook supports wins.
   - Otherwise the `packageManager` field (corepack), for example `"pnpm@9.12.0"`.

2. Lock files:

   | Manager | Lock files |
   | --- | --- |
   | npm | `package-lock.json`, `npm-shrinkwrap.json` |
   | yarn | `yarn.lock` |
   | pnpm | `pnpm-lock.yaml` |
   | bun | `bun.lock`, `bun.lockb` |
   | deno | `deno.lock` |
   | vlt | `vlt-lock.json` |
   | aube | `aube-lock.yaml` |

3. Config files: `deno.json`/`deno.jsonc` mean deno, and `package.json` means npm

It then runs `<manager> install` from the root when the manager's files changed, including `package.json`. aube
also watches the other managers' lock files, since it can install from any of them.

Lock files for two different managers are ambiguous, and pullhook reports an error instead of guessing. Declare
the manager in `package.json` or delete the stale lock file to fix it. Pullhook only detects when an install-related file
actually changed, so a stale extra lock file never fails an unrelated pull.

## Config Mode

Config mode runs named rules from the repository root when changed files match their globs. Create a starter
config with `pullhook init` (`--format json|jsonc|yaml|toml`, `--output <path>`, `--stdout`, `--dry-run`,
`--force`).

Pullhook looks for exactly one of `pullhook.json`, `pullhook.jsonc`, `pullhook.yaml`, `pullhook.toml`, or the same
names with a leading dot. Use `--config <path>` to point elsewhere. JSON5 and `.yml` are not supported.

```json
{
  "$schema": "https://raw.githubusercontent.com/howmanysmall/pullhook/main/schema.json",
  "onFailure": "stop",
  "rules": [
    { "name": "install dependencies", "install": true },
    {
      "name": "build generated assets",
      "changed": ["src/generated/**", "package.json"],
      "exclude": "src/generated/README.md",
      "run": "npm run build:generated",
      "failText": "{red.bold {rule} failed}. Try {cyan {command}} from {cwd}."
    },
    {
      "name": "independent checks",
      "jobs": 2,
      "parallel": [
        { "name": "typecheck", "changed": ["src/**/*.ts", "tsconfig.json"], "run": "npm run typecheck" },
        { "name": "unit tests", "changed": ["src/**/*.rs", "Cargo.toml"], "run": "cargo test" }
      ]
    }
  ]
}
```

- A rule runs when any `changed` pattern matches and no `exclude` pattern does. Both fields accept a string or a
  list.
- A `!` entry in `changed` is an exclusion, as in lint-staged, so `["src/**", "!src/generated/**"]` means `src/**`
  minus generated files. A list of only `!` entries matches every file except those.
- `install: true` uses the same package-manager detection and watched files as `--install`.
- `runIfBaseMissing: true` runs the rule when no diff base exists, for example in a fresh clone.
- `parallel` groups run their rules concurrently, up to `jobs`.
- Top-level entries stop at the first failure. With `"onFailure": "continue"`, later entries still run and the
  exit code is non-zero at the end.
- `failText` prints on failure and supports the placeholders `{rule}`, `{command}`, `{cwd}`, and `{exitCode}`,
  plus chalk-style blocks such as `{bold text}` and `{red.bold text}`.

```bash
pullhook run                     # run matching rules
pullhook run --dry-run           # show the plan
pullhook run --rule lint         # only these rules or groups (repeatable)
pullhook run --quiet             # only print failures
pullhook explain --all-matches   # why each rule did or did not match
pullhook validate                # check the config
pullhook doctor --strict         # check repo, config, diff base, and install detection
pullhook rules --kind install    # list configured rules
pullhook schema --output .vscode/pullhook.schema.json
pullhook schema --check --output schema.json   # CI: fail when a checked-in schema is stale
```

`run` and `explain` normally diff against the base described above. To evaluate other files, pass
`--changed-file <path>` (repeatable), `--changed-files-file <path>`, or `--changed-files-stdin`, for example
`git diff --name-only main | pullhook explain --changed-files-stdin`.

- Paths may be repo-relative, `./`-prefixed, or absolute inside the repo.
- An empty list means nothing changed; it does not fall back to git.
- `--require-match` makes an empty plan fail.

## JSON Output

Every command accepts `--json` and prints one JSON document on stdout. Every document has:

- `status`: `"ok"` or `"error"`
- `code`: a stable machine-readable code, or `null` on success
- `error`: a short message
- `details`: the cause chain and recovery hints

Command-specific fields cover the evaluated plan, execution results with captured output, and summary counts.
`--hook` adds a `hook` object (`name`, `skipped`, and the `reason` it skipped); without `--hook` it is `null`. A
skipped `pullhook run` reports `changedFilesSource: "hook-skipped"`.
Errors carry extra objects such as `packageManagerError`, `diffBaseError`, `configPathError`, or
`unknownSelectors`.

| Code | Meaning |
| --- | --- |
| `repository_not_found` | Not inside a git working tree |
| `bare_repository` | The repository has no working tree |
| `diff_base_unavailable` | No diff base could be resolved; pass `--base` |
| `diff_base_revision_not_found` / `diff_base_revision_error` | `--base` does not name a usable commit |
| `diff_base_error` | Diffing against the base failed |
| `invalid_pattern` | A glob is invalid |
| `command_parse` | A command string could not be split into arguments |
| `command_failed` | A legacy-mode command failed |
| `command_env` | The changed-file lists for `PULLHOOK_*_FILE_LIST` could not be written |
| `package_manager_ambiguous` / `package_manager_not_found` | `--install` detection failed |
| `missing_required_argument` | Legacy mode without `--pattern` or `--install` |
| `json_debug_conflict` | `--json` combined with `--debug` |
| `config_missing` / `config_parse` / `config_validation` | No config file, or it is unparseable or invalid |
| `config_path_missing` / `config_path_unsupported_format` / `config_path_missing_extension` | Bad `--config` path |
| `changed_files_file` | A `--changed-files-file` could not be read |
| `unknown_selector` | A `--rule` selector does not exist |
| `no_rules_matched` | `--require-match` with an empty plan |
| `config_rule_failed` | A config rule failed during `run` |
| `init_refusing_overwrite` | `init` would overwrite a config without `--force` |
| `schema_out_of_date` / `completion_out_of_date` | A `--check` found stale generated output |
| `doctor_blocking_issues` / `doctor_warnings` | `doctor` found errors, or warnings under `--strict` |

## Shell Completions

```bash
pullhook completion bash > ~/.local/share/bash-completion/completions/pullhook
pullhook completion zsh > "${fpath[1]}/_pullhook"
pullhook completion fish > ~/.config/fish/completions/pullhook.fish
```

## Development

```bash
mise install && pnpm install && mise run hooks   # tools, JS tooling, and the hk git hooks
mise run rust:check                              # rustfmt, clippy, cargo-deny, cargo-audit, cargo-shear, then tests
hk check --all                                   # every hook check against the whole repository
```

See [CONTRIBUTING.md](./CONTRIBUTING.md) and [RELEASE.md](./RELEASE.md).

## License

MIT
