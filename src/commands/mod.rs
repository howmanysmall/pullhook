//! Command implementations and the helpers they share.

mod doctor;
mod generated;
mod init;
mod legacy;
mod rules;
mod run;
mod show_config;
mod validate;

use std::collections::BTreeSet;
use std::io::Read as _;

use anyhow::{Context, Result, anyhow};

pub use doctor::doctor_command;
pub use generated::{completion_command, schema_command};
pub use init::init_config_command;
pub use legacy::run_legacy;
pub use rules::rules_command;
pub use run::{explain_config_command, run_config_command};
pub use show_config::config_command;
pub use validate::validate_config_command;

use crate::config::{self, Config, Entry, OnFailure};
use crate::error;
use crate::git::GitRepo;
use crate::json_error::{ChangedFilesFileError, print_json_error};
use crate::output::RenderMode;

fn ensure_json_without_debug(json_output: bool, debug_enabled: bool) -> Result<()> {
	if json_output && debug_enabled {
		let error = anyhow!("--json cannot be used with --debug");
		print_json_error(&error)?;
		return Err(error);
	}
	Ok(())
}

const fn effective_render_mode(render: RenderMode, no_color: bool) -> RenderMode {
	if no_color { RenderMode::Never } else { render }
}

fn discover_repo_from_cwd_for_output(debug_enabled: bool, json_output: bool) -> Result<(std::path::PathBuf, GitRepo)> {
	let cwd = std::env::current_dir().context("failed to read current working directory")?;
	match GitRepo::discover(&cwd, debug_enabled).context("failed to resolve repository root") {
		Ok(repo) => Ok((cwd, repo)),
		Err(error) => {
			if json_output {
				print_json_error(&error)?;
			}
			Err(error)
		}
	}
}

fn load_config_from_cwd(
	debug_enabled: bool,
	explicit_config: Option<&std::path::Path>,
) -> Result<(GitRepo, std::path::PathBuf, Config)> {
	let cwd = std::env::current_dir().context("failed to read current working directory")?;
	let repo = GitRepo::discover(&cwd, debug_enabled).context("failed to resolve repository root")?;
	let repo_root = repo.root().to_path_buf();
	let path = resolve_config_path(&cwd, &repo_root, explicit_config)?;
	let config = config::load(&path)?;
	Ok((repo, repo_root, config))
}

fn load_config_from_cwd_for_output(
	debug_enabled: bool,
	explicit_config: Option<&std::path::Path>,
	json_output: bool,
) -> Result<(GitRepo, std::path::PathBuf, Config)> {
	match load_config_from_cwd(debug_enabled, explicit_config) {
		Ok(loaded) => Ok(loaded),
		Err(error) => {
			if json_output {
				print_json_error(&error)?;
			}
			Err(error)
		}
	}
}

fn resolve_config_path(
	cwd: &std::path::Path,
	repo_root: &std::path::Path,
	explicit_config: Option<&std::path::Path>,
) -> Result<std::path::PathBuf> {
	if let Some(path) = explicit_config {
		let resolved = if path.is_absolute() {
			path.to_path_buf()
		} else {
			cwd.join(path)
		};
		return Ok(resolved);
	}

	config::discover(repo_root)?.ok_or_else(|| {
		error::PullhookError::ConfigMissing {
			repo_root: repo_root.display().to_string(),
			default_config: config::config_names()[0],
		}
		.into()
	})
}

fn collect_explicit_changed_files(
	changed_files: &[std::path::PathBuf],
	changed_files_file: Option<&std::path::Path>,
	read_stdin: bool,
	repo_root: &std::path::Path,
) -> Result<Vec<std::path::PathBuf>> {
	let mut paths = changed_files.to_vec();
	let mut stdin_consumed = false;
	if let Some(path) = changed_files_file {
		if path == std::path::Path::new("-") {
			read_changed_files_from_stdin(&mut paths)?;
			stdin_consumed = true;
		} else {
			let input = std::fs::read_to_string(path).map_err(|source| ChangedFilesFileError::new(path, source))?;
			extend_changed_files_from_lines(&mut paths, &input);
		}
	}
	if read_stdin && !stdin_consumed {
		read_changed_files_from_stdin(&mut paths)?;
	}
	let paths = paths.iter().map(|path| repo_relative_path(path, repo_root)).collect();
	Ok(dedupe_paths_preserving_order(paths))
}

/// Normalize a user-supplied changed path to the repo-relative, `/`-separated form git reports.
///
/// Accepts `./src/a.ts`, `src\a.ts` and absolute paths inside the repository, so lists produced by `find .` or an
/// editor match the same globs as `git diff --name-only` output.
fn repo_relative_path(path: &std::path::Path, repo_root: &std::path::Path) -> std::path::PathBuf {
	let text = path.to_string_lossy().replace('\\', "/");
	let path = std::path::Path::new(&text);
	let relative = if path.is_absolute() {
		strip_repo_root(path, repo_root).unwrap_or_else(|| path.to_path_buf())
	} else {
		path.to_path_buf()
	};

	relative
		.components()
		.filter(|component| !matches!(component, std::path::Component::CurDir))
		.collect()
}

fn strip_repo_root(path: &std::path::Path, repo_root: &std::path::Path) -> Option<std::path::PathBuf> {
	if let Ok(relative) = path.strip_prefix(repo_root) {
		return Some(relative.to_path_buf());
	}

	// Symlinked temp dirs (macOS `/var` -> `/private/var`) make the literal prefix differ from the discovered root.
	let canonical_root = repo_root.canonicalize().ok()?;
	let canonical_path = path.canonicalize().ok().or_else(|| {
		let parent = path.parent()?.canonicalize().ok()?;
		Some(parent.join(path.file_name()?))
	})?;
	canonical_path
		.strip_prefix(canonical_root)
		.ok()
		.map(std::path::Path::to_path_buf)
}

fn read_changed_files_from_stdin(paths: &mut Vec<std::path::PathBuf>) -> Result<()> {
	let mut input = String::new();
	std::io::stdin()
		.read_to_string(&mut input)
		.context("failed to read changed files from stdin")?;
	extend_changed_files_from_lines(paths, &input);
	Ok(())
}

/// Collect `--changed-file`, `--changed-files-file` and `--changed-files-stdin` input.
///
/// Returns `None` when none of those flags were given, so an explicitly empty list (an empty `git diff` piped in)
/// stays explicit instead of falling back to the git diff.
fn collect_explicit_changed_files_for_output(
	changed_files: &[std::path::PathBuf],
	changed_files_file: Option<&std::path::Path>,
	read_stdin: bool,
	repo_root: &std::path::Path,
	json_output: bool,
) -> Result<Option<Vec<std::path::PathBuf>>> {
	if changed_files.is_empty() && changed_files_file.is_none() && !read_stdin {
		return Ok(None);
	}

	match collect_explicit_changed_files(changed_files, changed_files_file, read_stdin, repo_root) {
		Ok(paths) => Ok(Some(paths)),
		Err(error) => {
			if json_output {
				print_json_error(&error)?;
			}
			Err(error)
		}
	}
}

fn extend_changed_files_from_lines(paths: &mut Vec<std::path::PathBuf>, input: &str) {
	paths.extend(
		input
			.lines()
			.map(str::trim)
			.filter(|line| !line.is_empty())
			.map(std::path::PathBuf::from),
	);
}

fn dedupe_paths_preserving_order(paths: Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
	let mut seen = BTreeSet::new();
	paths.into_iter().filter(|path| seen.insert(path.clone())).collect()
}

fn result_for_output<T>(result: Result<T>, json_output: bool) -> Result<T> {
	match result {
		Ok(value) => Ok(value),
		Err(error) => {
			if json_output {
				print_json_error(&error)?;
			}
			Err(error)
		}
	}
}

const fn on_failure_label(on_failure: OnFailure) -> &'static str {
	match on_failure {
		OnFailure::Stop => "stop",
		OnFailure::Continue => "continue",
	}
}

fn count_config_rules(config: &Config) -> usize {
	config
		.entries
		.iter()
		.map(|entry| match entry {
			Entry::Rule(_) => 1,
			Entry::Group(group) => group.rules.len(),
		})
		.sum()
}

fn count_config_groups(config: &Config) -> usize {
	config
		.entries
		.iter()
		.filter(|entry| matches!(entry, Entry::Group(_)))
		.count()
}
