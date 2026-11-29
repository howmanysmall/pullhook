//! JSON error payloads printed for `--json` failures.

use std::fmt;

use anyhow::Result;
use serde_json::json;

use crate::config;
use crate::error;

#[derive(Debug, Clone)]
pub struct UnknownSelectorError {
	unknown: Vec<String>,
	available: Vec<String>,
	show_available: bool,
}

impl UnknownSelectorError {
	pub const fn new(unknown: Vec<String>, available: Vec<String>, show_available: bool) -> Self {
		Self {
			unknown,
			available,
			show_available,
		}
	}
}

impl fmt::Display for UnknownSelectorError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			formatter,
			"unknown rule selector(s): {}",
			format_unknown_selectors(&self.unknown, &self.available)
		)?;
		if self.show_available {
			write!(formatter, " (available: {})", self.available.join(", "))?;
		}
		Ok(())
	}
}

impl std::error::Error for UnknownSelectorError {}

#[derive(Debug)]
pub struct ChangedFilesFileError {
	path: String,
	source: std::io::Error,
}

impl ChangedFilesFileError {
	pub fn new(path: &std::path::Path, source: std::io::Error) -> Self {
		Self {
			path: path.display().to_string(),
			source,
		}
	}
}

impl fmt::Display for ChangedFilesFileError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "failed to read changed files from `{}`", self.path)
	}
}

impl std::error::Error for ChangedFilesFileError {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		Some(&self.source)
	}
}

pub fn print_json_error(error: &anyhow::Error) -> Result<()> {
	let details = json_error_details(error);
	let pullhook_error = find_pullhook_error(error);
	if let Some(selector_error) = error.downcast_ref::<UnknownSelectorError>() {
		outln!(
			"{}",
			serde_json::to_string_pretty(&unknown_selector_error_json(selector_error, &details))?
		);
		return Ok(());
	}
	if let Some(changed_files_error) = error.downcast_ref::<ChangedFilesFileError>() {
		outln!(
			"{}",
			serde_json::to_string_pretty(&changed_files_file_error_json(changed_files_error, &details))?
		);
		return Ok(());
	}
	if let Some(value) = pullhook_error.and_then(|error_kind| package_manager_error_json(error, &details, error_kind)) {
		outln!("{}", serde_json::to_string_pretty(&value)?);
		return Ok(());
	}
	if let Some(value) = pullhook_error.and_then(|error_kind| diff_base_error_json(error, &details, error_kind)) {
		outln!("{}", serde_json::to_string_pretty(&value)?);
		return Ok(());
	}
	if let Some(error::PullhookError::GitOpen { path, .. }) = pullhook_error {
		outln!(
			"{}",
			serde_json::to_string_pretty(&repository_error_json(error, &details, path))?
		);
		return Ok(());
	}
	if let Some(error::PullhookError::Pattern { pattern, reason }) = pullhook_error {
		outln!(
			"{}",
			serde_json::to_string_pretty(&pattern_error_json(error, &details, pattern, reason))?
		);
		return Ok(());
	}
	if let Some(error::PullhookError::CommandParse { command, reason }) = pullhook_error {
		outln!(
			"{}",
			serde_json::to_string_pretty(&command_parse_error_json(error, &details, command, reason))?
		);
		return Ok(());
	}
	if let Some(error::PullhookError::ConfigFormat {
		path,
		extension,
		reason,
	}) = pullhook_error
	{
		outln!(
			"{}",
			serde_json::to_string_pretty(&config_path_error_json(
				error,
				&details,
				path,
				extension.as_deref(),
				reason
			))?
		);
		return Ok(());
	}
	if let Some(error::PullhookError::ConfigMissing {
		repo_root,
		default_config,
	}) = pullhook_error
	{
		outln!(
			"{}",
			serde_json::to_string_pretty(&config_missing_error_json(error, &details, repo_root, default_config))?
		);
		return Ok(());
	}

	outln!(
		"{}",
		serde_json::to_string_pretty(&json!({
			"status": "error",
			"code": json_error_code(error),
			"error": error.to_string(),
			"details": details,
		}))?
	);
	Ok(())
}

pub fn find_pullhook_error(error: &anyhow::Error) -> Option<&error::PullhookError> {
	error
		.chain()
		.find_map(|cause| cause.downcast_ref::<error::PullhookError>())
}

fn json_error_code(error: &anyhow::Error) -> &'static str {
	if error.downcast_ref::<UnknownSelectorError>().is_some() {
		return "unknown_selector";
	}
	if error.downcast_ref::<ChangedFilesFileError>().is_some() {
		return "changed_files_file";
	}
	if let Some(pullhook_error) = find_pullhook_error(error) {
		return pullhook_error_code(pullhook_error);
	}

	match error.to_string().as_str() {
		"--json cannot be used with --debug" => "json_debug_conflict",
		message if message.starts_with("missing required argument") => "missing_required_argument",
		message if message.starts_with("no pullhook config found") => "config_missing",
		_ => "error",
	}
}

fn pullhook_error_code(error: &error::PullhookError) -> &'static str {
	match error {
		error::PullhookError::GitOpen { .. } => "repository_not_found",
		error::PullhookError::BareRepository { .. } => "bare_repository",
		error::PullhookError::GitRevision { .. } => "diff_base_revision_error",
		error::PullhookError::BaseRevisionNotFound { .. } => "diff_base_revision_not_found",
		error::PullhookError::GitDiff { .. } => "diff_base_error",
		error::PullhookError::DiffBaseUnavailable => "diff_base_unavailable",
		error::PullhookError::PackageManagerDetection { source, .. } => pullhook_error_code(source),
		error::PullhookError::Pattern { .. } => "invalid_pattern",
		error::PullhookError::AmbiguousPackageManagers { .. } => "package_manager_ambiguous",
		error::PullhookError::PackageManagerNotFound { .. } => "package_manager_not_found",
		error::PullhookError::CommandParse { .. } => "command_parse",
		error::PullhookError::ConfigParse { .. } => "config_parse",
		error::PullhookError::ConfigFormat { extension, .. } => {
			if extension.is_some() {
				"config_path_unsupported_format"
			} else {
				"config_path_missing_extension"
			}
		}
		error::PullhookError::ConfigMissing { .. } => "config_missing",
		error::PullhookError::ConfigValidation { .. } => "config_validation",
		error::PullhookError::CommandIo { .. } => "command_io",
		error::PullhookError::CommandEnv { .. } => "command_env",
		error::PullhookError::CommandFailed { .. } => "command_failed",
		error::PullhookError::Message(_) => "message",
	}
}

fn package_manager_error_json(
	error: &anyhow::Error,
	details: &[String],
	error_kind: &error::PullhookError,
) -> Option<serde_json::Value> {
	match error_kind {
		error::PullhookError::PackageManagerDetection { source, .. } => {
			package_manager_error_json(error, details, source)
		}
		error::PullhookError::PackageManagerNotFound { root } => {
			Some(package_manager_not_found_json(error, details, root))
		}
		error::PullhookError::AmbiguousPackageManagers { found } => {
			Some(ambiguous_package_managers_json(error, details, found))
		}
		_ => None,
	}
}

fn package_manager_not_found_json(error: &anyhow::Error, details: &[String], root: &str) -> serde_json::Value {
	json!({
		"status": "error",
		"code": "package_manager_not_found",
		"error": error.to_string(),
		"details": details,
		"packageManagerError": {
			"kind": "not_found",
			"root": root,
		},
	})
}

fn ambiguous_package_managers_json(error: &anyhow::Error, details: &[String], found: &[&str]) -> serde_json::Value {
	json!({
		"status": "error",
		"code": "package_manager_ambiguous",
		"error": error.to_string(),
		"details": details,
		"packageManagerError": {
			"kind": "ambiguous",
			"found": found,
		},
	})
}

fn repository_error_json(error: &anyhow::Error, details: &[String], path: &str) -> serde_json::Value {
	json!({
		"status": "error",
		"code": "repository_not_found",
		"error": error.to_string(),
		"details": details,
		"repositoryError": {
			"kind": "not_found",
			"path": path,
		},
	})
}

fn diff_base_error_json(
	error: &anyhow::Error,
	details: &[String],
	error_kind: &error::PullhookError,
) -> Option<serde_json::Value> {
	let diff_base_error = match error_kind {
		error::PullhookError::BaseRevisionNotFound { revision } => json!({
			"kind": "revision_not_found",
			"revision": revision,
		}),
		error::PullhookError::GitRevision { revision, .. } => json!({
			"kind": "revision_error",
			"revision": revision,
		}),
		error::PullhookError::GitDiff { base, .. } => json!({
			"kind": "diff_error",
			"base": base,
		}),
		error::PullhookError::DiffBaseUnavailable => json!({
			"kind": "unavailable",
		}),
		_ => return None,
	};

	Some(json!({
		"status": "error",
		"code": pullhook_error_code(error_kind),
		"error": error.to_string(),
		"details": details,
		"diffBaseError": diff_base_error,
	}))
}

fn pattern_error_json(error: &anyhow::Error, details: &[String], pattern: &str, reason: &str) -> serde_json::Value {
	json!({
		"status": "error",
		"code": "invalid_pattern",
		"error": error.to_string(),
		"details": details,
		"patternError": {
			"pattern": pattern,
			"reason": reason,
		},
	})
}

fn command_parse_error_json(
	error: &anyhow::Error,
	details: &[String],
	command: &str,
	reason: &str,
) -> serde_json::Value {
	json!({
		"status": "error",
		"code": "command_parse",
		"error": error.to_string(),
		"details": details,
		"commandParse": {
			"command": command,
			"reason": reason,
		},
	})
}

fn config_path_error_json(
	error: &anyhow::Error,
	details: &[String],
	path: &str,
	extension: Option<&str>,
	reason: &str,
) -> serde_json::Value {
	json!({
		"status": "error",
		"code": if extension.is_some() { "config_path_unsupported_format" } else { "config_path_missing_extension" },
		"error": error.to_string(),
		"details": details,
		"configPathError": {
			"kind": if extension.is_some() { "unsupported_format" } else { "missing_extension" },
			"path": path,
			"extension": extension,
			"reason": reason,
			"supported": config::config_names(),
		},
	})
}

fn config_missing_error_json(
	error: &anyhow::Error,
	details: &[String],
	repo_root: &str,
	default_config: &str,
) -> serde_json::Value {
	json!({
		"status": "error",
		"code": "config_missing",
		"error": error.to_string(),
		"details": details,
		"configDiscoveryError": {
			"kind": "missing",
			"repoRoot": repo_root,
			"defaultConfig": default_config,
			"supported": config::config_names(),
		},
	})
}

fn changed_files_file_error_json(error: &ChangedFilesFileError, details: &[String]) -> serde_json::Value {
	let mut details = details.to_vec();
	details.push(format!("check that `{}` exists and is readable", error.path));
	details.push("pass `--changed-files-file -` to read changed paths from stdin".to_owned());

	json!({
		"status": "error",
		"code": "changed_files_file",
		"error": error.to_string(),
		"details": details,
		"changedFilesFile": &error.path,
	})
}

fn unknown_selector_error_json(error: &UnknownSelectorError, details: &[String]) -> serde_json::Value {
	json!({
		"status": "error",
		"code": "unknown_selector",
		"error": error.to_string(),
		"details": details,
		"unknownSelectors": &error.unknown,
		"availableSelectors": &error.available,
		"suggestions": unknown_selector_suggestions(error),
	})
}

fn unknown_selector_suggestions(error: &UnknownSelectorError) -> Vec<serde_json::Value> {
	error
		.unknown
		.iter()
		.filter_map(|selector| {
			closest_selector(selector, &error.available).map(|suggestion| {
				json!({
					"selector": selector,
					"suggestion": suggestion,
				})
			})
		})
		.collect()
}

pub fn json_error_details(error: &anyhow::Error) -> Vec<String> {
	let mut details = error.chain().skip(1).map(ToString::to_string).collect::<Vec<_>>();
	let message = error.to_string();
	if message.starts_with("failed to resolve diff base or read changed files") {
		details.push("check that `--base <rev>` names a commit reachable from this repo".to_owned());
		details.push("omit `--base` to use pullhook's automatic diff-base fallback".to_owned());
	}
	if message == "failed to resolve repository root" {
		details.push("rerun from inside a Git working tree".to_owned());
		details.push("or initialize a repository with `git init` before running pullhook".to_owned());
	}
	if message.starts_with("failed to detect package manager") {
		details.push("add a supported package-manager lockfile at the repo root".to_owned());
		details.push("or pass explicit `--pattern <glob>` and `--command <cmd>` instead of `--install`".to_owned());
	}
	if !details.is_empty() {
		return details;
	}

	if message.starts_with("no pullhook config found") {
		return vec![
			format!("run `pullhook init` to create {}", config::config_names()[0]),
			"use `--config <path>` to point at a custom config file".to_owned(),
		];
	}
	if message.starts_with("missing required argument") {
		return vec![
			"use `pullhook run` to execute configured rules from pullhook.json".to_owned(),
			"or pass `--pattern <glob>` with `--command <cmd>` for legacy top-level mode".to_owned(),
			"use `--install` only when the repo root has a supported package-manager file".to_owned(),
		];
	}
	if message.contains("configs are not supported")
		|| message.starts_with("unsupported config extension")
		|| message == "config path has no extension"
	{
		let supported = config::config_names()
			.iter()
			.map(|name| format!("`{name}`"))
			.collect::<Vec<_>>()
			.join(", ");
		return vec![
			format!("supported config files are {supported}"),
			"use `pullhook init --output <path>` to create a supported config file".to_owned(),
		];
	}

	match message.as_str() {
		"--json cannot be used with --debug" => vec![
			"rerun without `--debug` when a script needs JSON".to_owned(),
			"rerun without `--json` when you need debug traces".to_owned(),
		],
		_ => Vec::new(),
	}
}

pub fn config_load_error_details(error: &error::PullhookError) -> Vec<String> {
	match error {
		error::PullhookError::ConfigParse { reason, .. } => vec![reason.clone()],
		error::PullhookError::ConfigValidation { details, .. } => details.lines().map(str::to_owned).collect(),
		_ => Vec::new(),
	}
}

fn format_unknown_selectors(unknown: &[String], available: &[String]) -> String {
	unknown
		.iter()
		.map(|selector| {
			closest_selector(selector, available).map_or_else(
				|| selector.clone(),
				|suggestion| format!("{selector} (did you mean `{suggestion}`?)"),
			)
		})
		.collect::<Vec<_>>()
		.join(", ")
}

fn closest_selector<'a>(selector: &str, available: &'a [String]) -> Option<&'a str> {
	let max_distance = (selector.chars().count() / 3).max(2);
	available
		.iter()
		.map(|candidate| (edit_distance(selector, candidate), candidate.as_str()))
		.filter(|(distance, _)| *distance <= max_distance)
		.min_by(|(left_distance, left), (right_distance, right)| {
			left_distance.cmp(right_distance).then_with(|| left.cmp(right))
		})
		.map(|(_, candidate)| candidate)
}

fn edit_distance(left: &str, right: &str) -> usize {
	let right_chars = right.chars().collect::<Vec<_>>();
	let mut previous = (0..=right_chars.len()).collect::<Vec<_>>();
	let mut current = vec![0; right_chars.len() + 1];

	for (left_index, left_char) in left.chars().enumerate() {
		current[0] = left_index + 1;
		for (right_index, right_char) in right_chars.iter().enumerate() {
			let substitution_cost = usize::from(left_char != *right_char);
			current[right_index + 1] = (previous[right_index + 1] + 1)
				.min(current[right_index] + 1)
				.min(previous[right_index] + substitution_cost);
		}
		std::mem::swap(&mut previous, &mut current);
	}

	previous[right_chars.len()]
}

pub fn config_validation_error_json(
	path: Option<&std::path::Path>,
	error: &str,
	details: &[String],
	config_error: Option<&error::PullhookError>,
) -> serde_json::Value {
	let mut value = json!({
		"status": "error",
		"code": config_error.map_or("config_validation_error", pullhook_error_code),
		"valid": false,
		"path": path.map(|path| path.display().to_string()),
		"error": error,
		"details": details,
		"validationErrors": details,
	});

	if let Some(error::PullhookError::ConfigParse { path, reason }) = config_error {
		value["parseError"] = json!({
			"path": path,
			"reason": reason,
		});
	} else if let Some(error::PullhookError::ConfigMissing {
		repo_root,
		default_config,
	}) = config_error
	{
		value["configDiscoveryError"] = json!({
			"kind": "missing",
			"repoRoot": repo_root,
			"defaultConfig": default_config,
			"supported": config::config_names(),
		});
	}

	value
}
