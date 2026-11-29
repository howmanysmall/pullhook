//! The `run` and `explain` subcommands.

use std::collections::BTreeSet;

use anyhow::{Context, Result, anyhow};
use rayon::prelude::*;
use serde_json::json;
use tracing::debug;

use super::legacy::{
	LiveTaskRenderer, TaskCounters, render_task_results, report_debug_errors, resolve_install_plan, should_stream,
};
use super::{
	collect_explicit_changed_files_for_output, effective_render_mode, ensure_json_without_debug,
	load_config_from_cwd_for_output, on_failure_label, result_for_output,
};
use crate::cli::{ConfigRunArgs, ExplainArgs};
use crate::command_env::{CommandEnv, Revisions};
use crate::config::{
	self, Config, Entry, EvaluatedEntry, EvaluatedGroup, EvaluatedRule, FailTextContext, OnFailure, Pattern,
};
use crate::error::{self, chain_message};
use crate::git::GitRepo;
use crate::hook::{HookCheck, hook_json};
use crate::json_error::{UnknownSelectorError, print_json_error};
use crate::output::{DryRunSummary, RenderMode, Renderer, Summary};
use crate::{matcher, pm, runner};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChangedFilesSource {
	Git,
	Explicit,
	BaseMissing,
	HookSkipped,
}

impl ChangedFilesSource {
	const fn label(self) -> &'static str {
		match self {
			Self::Git => "git",
			Self::Explicit => "explicit",
			Self::BaseMissing => "base-missing",
			Self::HookSkipped => "hook-skipped",
		}
	}
}

/// Changed files for config evaluation, and where they came from.
#[derive(Debug)]
struct ConfigChanges {
	files: Vec<std::path::PathBuf>,
	base_missing: bool,
	source: ChangedFilesSource,
	/// Base and HEAD commits, when the files came from a git diff.
	revisions: Option<Revisions>,
}

pub fn run_config_command(args: &ConfigRunArgs) -> Result<()> {
	ensure_json_without_debug(args.json, args.debug)?;

	let renderer = Renderer::new(effective_render_mode(args.render, args.no_color));
	let (repo, repo_root, config) = load_config_from_cwd_for_output(args.debug, args.config.as_deref(), args.json)?;
	let hook = args.hook.map(|hook| HookCheck::run(hook, &repo));
	if let Some(check) = hook.as_ref().filter(|check| check.skipped()) {
		return report_config_hook_skip(args, &renderer, &config, check);
	}

	let explicit_changed_files = collect_explicit_changed_files_for_output(
		&args.changed_files,
		args.changed_files_file.as_deref(),
		args.changed_files_stdin,
		&repo_root,
		args.json,
	)?;
	let changes = resolve_config_changed_files_for_output(
		&repo,
		&config,
		args.base.as_deref(),
		explicit_changed_files.as_deref(),
		args.debug,
		args.json,
	)?;
	let evaluation = filter_config_evaluation_for_output(
		result_for_output(
			evaluate_config(&config, &changes.files, changes.base_missing, &repo_root, &args.rules),
			args.json,
		)?,
		&args.rules,
		args.json,
	)?;

	if args.json {
		return run_config_command_json(args, &config, &changes, hook.as_ref(), &evaluation, &repo_root);
	}

	let matched_files = count_config_matched_files(&evaluation);

	if !args.quiet {
		render_config_evaluation(&config, &evaluation, args.all_matches || args.dry_run, args.dry_run);
	}

	if args.dry_run {
		let planned_commands = count_planned_commands(&evaluation);
		renderer.render_dry_run_summary_stage(DryRunSummary {
			matched_files,
			task_dirs: planned_commands,
			planned_commands,
		});
		return ensure_required_config_match(args.require_match, &evaluation);
	}

	let command_env = CommandEnv::new(&repo_root, changes.revisions.as_ref(), &changes.files)?;
	let counts = execute_config_entries(
		&renderer,
		config.on_failure,
		&evaluation,
		&repo_root,
		&command_env,
		args,
	)?;
	let failure_count = counts.failed + counts.interrupted;
	if !args.quiet || failure_count > 0 {
		renderer.render_summary_stage(Summary {
			matched_files,
			task_dirs: counts.task_dirs,
			passed: counts.passed,
			failed: counts.failed,
			interrupted: counts.interrupted,
			skipped: 0,
		});
	}
	if failure_count > 0 {
		return Err(anyhow!("{failure_count} config rule(s) failed"));
	}

	ensure_required_config_match(args.require_match, &evaluation)
}

fn run_config_command_json(
	args: &ConfigRunArgs,
	config: &Config,
	changes: &ConfigChanges,
	hook: Option<&HookCheck>,
	evaluation: &[EvaluatedEntry],
	repo_root: &std::path::Path,
) -> Result<()> {
	if args.dry_run {
		let planned_commands = count_planned_commands(evaluation);
		let error = required_config_match_error(args.require_match, evaluation);
		let base = config_evaluation_json(config, changes, hook, evaluation, error);
		outln!(
			"{}",
			serde_json::to_string_pretty(&config_dry_run_json(base, planned_commands))?
		);
		if let Some(error) = error {
			return Err(anyhow!(error));
		}
		return Ok(());
	}

	let command_env = result_for_output(
		CommandEnv::new(repo_root, changes.revisions.as_ref(), &changes.files).map_err(anyhow::Error::from),
		true,
	)?;
	let (counts, executions) =
		execute_config_entries_json(config.on_failure, evaluation, repo_root, &command_env, args)?;
	let failure_count = counts.failed + counts.interrupted;
	let failure_error = (failure_count > 0).then(|| format!("{failure_count} config rule(s) failed"));
	let require_match_error = required_config_match_error(args.require_match, evaluation);
	let error = failure_error.as_deref().or(require_match_error);
	let base = config_evaluation_json(config, changes, hook, evaluation, error);
	outln!(
		"{}",
		serde_json::to_string_pretty(&config_run_json(base, counts, executions))?
	);
	if let Some(error) = failure_error {
		return Err(anyhow!(error));
	}
	if let Some(error) = require_match_error {
		return Err(anyhow!(error));
	}
	Ok(())
}

/// Report that the hook found nothing pulled: one line of text (none with `--quiet`), or a JSON document with
/// nothing matched.
fn report_config_hook_skip(
	args: &ConfigRunArgs,
	renderer: &Renderer,
	config: &Config,
	check: &HookCheck,
) -> Result<()> {
	if !args.json {
		if !args.quiet {
			renderer.render_hook_skip(check.skip_reason.as_deref().unwrap_or_default());
		}
		return Ok(());
	}

	let changes = ConfigChanges {
		files: Vec::new(),
		base_missing: false,
		source: ChangedFilesSource::HookSkipped,
		revisions: None,
	};
	let base = config_evaluation_json(config, &changes, Some(check), &[], None);
	let report = if args.dry_run {
		config_dry_run_json(base, 0)
	} else {
		config_run_json(base, TaskCounters::default(), Vec::new())
	};
	outln!("{}", serde_json::to_string_pretty(&report)?);
	Ok(())
}

fn ensure_required_config_match(require_match: bool, evaluation: &[EvaluatedEntry]) -> Result<()> {
	if let Some(error) = required_config_match_error(require_match, evaluation) {
		return Err(anyhow!(error));
	}

	Ok(())
}

fn required_config_match_error(require_match: bool, evaluation: &[EvaluatedEntry]) -> Option<&'static str> {
	if require_match && count_planned_commands(evaluation) == 0 {
		return Some("no config rules matched changed files");
	}

	None
}

pub fn explain_config_command(args: &ExplainArgs) -> Result<()> {
	ensure_json_without_debug(args.json, args.debug)?;

	let (repo, repo_root, config) = load_config_from_cwd_for_output(args.debug, args.config.as_deref(), args.json)?;
	let explicit_changed_files = collect_explicit_changed_files_for_output(
		&args.changed_files,
		args.changed_files_file.as_deref(),
		args.changed_files_stdin,
		&repo_root,
		args.json,
	)?;
	let changes = resolve_config_changed_files_for_output(
		&repo,
		&config,
		args.base.as_deref(),
		explicit_changed_files.as_deref(),
		args.debug,
		args.json,
	)?;
	let evaluation = filter_config_evaluation_for_output(
		result_for_output(
			evaluate_config(&config, &changes.files, changes.base_missing, &repo_root, &args.rules),
			args.json,
		)?,
		&args.rules,
		args.json,
	)?;

	if args.json {
		let error = required_config_match_error(args.require_match, &evaluation);
		outln!(
			"{}",
			serde_json::to_string_pretty(&config_evaluation_json(&config, &changes, None, &evaluation, error))?
		);
		if let Some(error) = error {
			return Err(anyhow!(error));
		}
		return Ok(());
	}

	render_config_evaluation(&config, &evaluation, args.all_matches, false);
	ensure_required_config_match(args.require_match, &evaluation)
}

fn resolve_config_changed_files(
	repo: &GitRepo,
	config: &Config,
	base: Option<&str>,
	explicit_changed_files: Option<&[std::path::PathBuf]>,
	debug_enabled: bool,
) -> Result<ConfigChanges> {
	if let Some(explicit_changed_files) = explicit_changed_files {
		if debug_enabled {
			debug!(
				changed = explicit_changed_files.len(),
				"using explicit config changed files"
			);
		}
		return Ok(ConfigChanges {
			files: explicit_changed_files.to_vec(),
			base_missing: false,
			source: ChangedFilesSource::Explicit,
			revisions: None,
		});
	}

	match repo.changes(base, debug_enabled) {
		Ok(changes) => {
			if debug_enabled {
				debug!(base = %changes.base, changed = changes.files.len(), "resolved config changed files");
			}
			Ok(ConfigChanges {
				files: changes.files,
				base_missing: false,
				source: ChangedFilesSource::Git,
				revisions: Some(Revisions {
					base: changes.base_id,
					head: changes.head_id,
				}),
			})
		}
		Err(error)
			if config_allows_base_missing(config) && matches!(error, error::PullhookError::DiffBaseUnavailable) =>
		{
			if debug_enabled {
				debug!("diff base missing; evaluating runIfBaseMissing rules");
			}
			Ok(ConfigChanges {
				files: Vec::new(),
				base_missing: true,
				source: ChangedFilesSource::BaseMissing,
				revisions: None,
			})
		}
		Err(error) => Err(error).context("failed to resolve diff base or read changed files"),
	}
}

fn resolve_config_changed_files_for_output(
	repo: &GitRepo,
	config: &Config,
	base: Option<&str>,
	explicit_changed_files: Option<&[std::path::PathBuf]>,
	debug_enabled: bool,
	json_output: bool,
) -> Result<ConfigChanges> {
	match resolve_config_changed_files(repo, config, base, explicit_changed_files, debug_enabled) {
		Ok(resolved) => Ok(resolved),
		Err(error) => {
			if json_output {
				print_json_error(&error)?;
			}
			Err(error)
		}
	}
}

fn config_allows_base_missing(config: &Config) -> bool {
	config.entries.iter().any(|entry| match entry {
		Entry::Rule(rule) => rule.run_if_base_missing,
		Entry::Group(group) => group.rules.iter().any(|rule| rule.run_if_base_missing),
	})
}

fn evaluate_config(
	config: &Config,
	changed_files: &[std::path::PathBuf],
	base_missing: bool,
	repo_root: &std::path::Path,
	selectors: &[String],
) -> Result<Vec<EvaluatedEntry>> {
	let selected = selected_rule_names(config, selectors);
	let mut install_plan: Option<(String, Vec<Pattern>)> = None;

	config::evaluate(config, changed_files, base_missing, |rule| {
		// `--rule` filtering happens after evaluation; don't let an unselected install rule's detection fail the run.
		if selected
			.as_ref()
			.is_some_and(|selected| !selected.contains(rule.name.as_str()))
		{
			return Ok((None, Vec::new()));
		}
		if let Some((command, patterns)) = &install_plan {
			return Ok((Some(command.clone()), patterns.clone()));
		}

		let resolved = match resolve_install_plan(repo_root, "failed to detect package manager for config install rule")
		{
			Ok(resolved) => resolved,
			Err(error) => {
				// A stale or ambiguous lock file only matters when something an install reacts to changed.
				let relevant = (base_missing && rule.run_if_base_missing) || any_install_file_changed(changed_files)?;
				return if relevant { Err(error) } else { Ok((None, Vec::new())) };
			}
		};
		let command = resolved.command;
		let patterns = vec![Pattern::new(resolved.pattern)?];
		install_plan = Some((command.clone(), patterns.clone()));
		Ok((Some(command), patterns))
	})
	.map_err(Into::into)
}

fn any_install_file_changed(changed_files: &[std::path::PathBuf]) -> Result<bool, error::PullhookError> {
	let matcher = matcher::compile(&pm::any_install_pattern())?;
	Ok(changed_files.iter().any(|path| matcher.is_match(path)))
}

/// Rule names a `--rule` selection keeps (a group selector keeps all of its rules); `None` keeps everything.
fn selected_rule_names<'a>(config: &'a Config, selectors: &[String]) -> Option<BTreeSet<&'a str>> {
	if selectors.is_empty() {
		return None;
	}

	let requested = selectors.iter().map(String::as_str).collect::<BTreeSet<_>>();
	let mut selected = BTreeSet::new();
	for entry in &config.entries {
		match entry {
			Entry::Rule(rule) if requested.contains(rule.name.as_str()) => {
				selected.insert(rule.name.as_str());
			}
			Entry::Rule(_) => {}
			Entry::Group(group) => {
				let whole_group = requested.contains(group.name.as_str());
				selected.extend(
					group
						.rules
						.iter()
						.filter(|rule| whole_group || requested.contains(rule.name.as_str()))
						.map(|rule| rule.name.as_str()),
				);
			}
		}
	}
	Some(selected)
}

fn filter_config_evaluation(evaluation: Vec<EvaluatedEntry>, selectors: &[String]) -> Result<Vec<EvaluatedEntry>> {
	if selectors.is_empty() {
		return Ok(evaluation);
	}

	let requested = selectors.iter().map(String::as_str).collect::<BTreeSet<_>>();
	let mut available = BTreeSet::new();
	let mut filtered = Vec::new();

	for entry in evaluation {
		match entry {
			EvaluatedEntry::Rule(rule) => {
				let rule_name = rule.rule.name.clone();
				available.insert(rule_name.clone());
				if requested.contains(rule_name.as_str()) {
					filtered.push(EvaluatedEntry::Rule(rule));
				}
			}
			EvaluatedEntry::Group(group) => {
				let group_name = group.group.name.clone();
				let group_selected = requested.contains(group_name.as_str());
				available.insert(group_name);

				if group_selected {
					for rule in &group.rules {
						available.insert(rule.rule.name.clone());
					}
					filtered.push(EvaluatedEntry::Group(group));
					continue;
				}

				let rules = group
					.rules
					.into_iter()
					.filter(|rule| {
						available.insert(rule.rule.name.clone());
						requested.contains(rule.rule.name.as_str())
					})
					.collect::<Vec<_>>();

				if !rules.is_empty() {
					filtered.push(EvaluatedEntry::Group(EvaluatedGroup {
						group: group.group,
						rules,
					}));
				}
			}
		}
	}

	let unknown = selectors
		.iter()
		.filter(|selector| !available.contains(selector.as_str()))
		.cloned()
		.collect::<Vec<_>>();

	if !unknown.is_empty() {
		let available = available.into_iter().collect::<Vec<_>>();
		return Err(UnknownSelectorError::new(unknown, available, true).into());
	}

	Ok(filtered)
}

fn filter_config_evaluation_for_output(
	evaluation: Vec<EvaluatedEntry>,
	selectors: &[String],
	json_output: bool,
) -> Result<Vec<EvaluatedEntry>> {
	match filter_config_evaluation(evaluation, selectors) {
		Ok(evaluation) => Ok(evaluation),
		Err(error) => {
			if json_output {
				print_json_error(&error)?;
			}
			Err(error)
		}
	}
}

fn render_config_evaluation(config: &Config, evaluation: &[EvaluatedEntry], all_matches: bool, dry_run: bool) {
	outln!("Config");
	outln!("path: {}", config.path.display());
	outln!(
		"onFailure: {}",
		match config.on_failure {
			OnFailure::Stop => "stop",
			OnFailure::Continue => "continue",
		}
	);

	outln!();
	if dry_run {
		outln!("Dry Run");
	} else {
		outln!("Rules");
	}

	for entry in evaluation {
		match entry {
			EvaluatedEntry::Rule(rule) => render_evaluated_rule(rule, all_matches),
			EvaluatedEntry::Group(group) => {
				if group.should_run() || all_matches {
					outln!("group: {}", group.group.name);
					match group.group.jobs {
						Some(jobs) => outln!("jobs: {jobs}"),
						None => outln!("jobs: default"),
					}
				}
				for rule in &group.rules {
					render_evaluated_rule(rule, all_matches);
				}
			}
		}
	}
}

fn render_evaluated_rule(rule: &EvaluatedRule, all_matches: bool) {
	if rule.should_run() {
		outln!("[match] {}", rule.rule.name);
		outln!("matches: {}", rule.matches.len());
		if let Some(command) = &rule.command {
			outln!("command: {command}");
		}
		return;
	}

	if all_matches {
		outln!("[skip] {}", rule.rule.name);
		outln!("reason: {}", rule.skip_reason.as_deref().unwrap_or("not runnable"));
	}
}

fn config_evaluation_json(
	config: &Config,
	changes: &ConfigChanges,
	hook: Option<&HookCheck>,
	evaluation: &[EvaluatedEntry],
	error: Option<&str>,
) -> serde_json::Value {
	let ConfigChanges {
		files: changed_files,
		base_missing,
		source: changed_files_source,
		..
	} = changes;
	let (base_missing, changed_files_source) = (*base_missing, *changed_files_source);
	let entries = evaluation.iter().map(config_entry_json).collect::<Vec<_>>();
	let matched_files = collect_matched_files(evaluation)
		.into_iter()
		.map(|path| path.display().to_string())
		.collect::<Vec<_>>();
	let code = config_evaluation_code(error);

	json!({
		"status": if error.is_some() { "error" } else { "ok" },
		"code": code,
		"error": error,
		"path": config.path.display().to_string(),
		"onFailure": on_failure_label(config.on_failure),
		"hook": hook_json(hook),
		"baseMissing": base_missing,
		"changedFilesSource": changed_files_source.label(),
		"changedFiles": changed_files.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
		"matchedFiles": matched_files,
		"summary": config_evaluation_summary_json(changed_files, base_missing, changed_files_source, evaluation),
		"entries": entries,
	})
}

fn config_evaluation_code(error: Option<&str>) -> serde_json::Value {
	match error {
		Some("no config rules matched changed files") => json!("no_rules_matched"),
		Some(error) if error.ends_with(" config rule(s) failed") => json!("config_rule_failed"),
		Some(_) => json!("config_evaluation_error"),
		None => serde_json::Value::Null,
	}
}

fn config_evaluation_summary_json(
	changed_files: &[std::path::PathBuf],
	base_missing: bool,
	changed_files_source: ChangedFilesSource,
	evaluation: &[EvaluatedEntry],
) -> serde_json::Value {
	json!({
		"changedFilesSource": changed_files_source.label(),
		"baseMissing": base_missing,
		"changedFiles": changed_files.len(),
		"matchedFiles": count_config_matched_files(evaluation),
		"matchedRules": collect_matched_rules(evaluation).len(),
		"plannedCommands": count_planned_commands(evaluation),
	})
}

fn config_dry_run_json(mut value: serde_json::Value, planned_commands: usize) -> serde_json::Value {
	if let Some(object) = value.as_object_mut() {
		object.insert("mode".to_owned(), json!("dry-run"));
		object.insert("plannedCommands".to_owned(), json!(planned_commands));
	}
	value
}

fn config_run_json(
	mut value: serde_json::Value,
	counts: TaskCounters,
	executions: Vec<serde_json::Value>,
) -> serde_json::Value {
	if let Some(object) = value.as_object_mut() {
		object.insert("mode".to_owned(), json!("run"));
		if let Some(summary) = object.get_mut("summary").and_then(serde_json::Value::as_object_mut) {
			summary.insert("taskDirs".to_owned(), json!(counts.task_dirs));
			summary.insert("passed".to_owned(), json!(counts.passed));
			summary.insert("failed".to_owned(), json!(counts.failed));
			summary.insert("interrupted".to_owned(), json!(counts.interrupted));
		}
		object.insert("executions".to_owned(), serde_json::Value::Array(executions));
	}
	value
}

fn config_entry_json(entry: &EvaluatedEntry) -> serde_json::Value {
	match entry {
		EvaluatedEntry::Rule(rule) => config_rule_json(rule),
		EvaluatedEntry::Group(group) => json!({
			"type": "group",
			"name": group.group.name,
			"jobs": group.group.jobs,
			"status": if group.should_run() { "match" } else { "skip" },
			"rules": group.rules.iter().map(config_rule_json).collect::<Vec<_>>(),
		}),
	}
}

fn config_rule_json(rule: &EvaluatedRule) -> serde_json::Value {
	json!({
		"type": "rule",
		"name": rule.rule.name,
		"status": if rule.should_run() { "match" } else { "skip" },
		"matchCount": rule.matches.len(),
		"matches": rule.matches.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
		"command": rule.command,
		"install": rule.rule.install,
		"runIfBaseMissing": rule.rule.run_if_base_missing,
		"skipReason": rule.skip_reason,
	})
}

fn count_planned_commands(evaluation: &[EvaluatedEntry]) -> usize {
	evaluation
		.iter()
		.map(|entry| match entry {
			EvaluatedEntry::Rule(rule) => usize::from(rule.should_run()),
			EvaluatedEntry::Group(group) => group.rules.iter().filter(|rule| rule.should_run()).count(),
		})
		.sum()
}

fn collect_matched_rules(evaluation: &[EvaluatedEntry]) -> Vec<&str> {
	let mut rule_names = Vec::new();

	for entry in evaluation {
		match entry {
			EvaluatedEntry::Rule(rule) => collect_matched_rule(rule, &mut rule_names),
			EvaluatedEntry::Group(group) => {
				for rule in &group.rules {
					collect_matched_rule(rule, &mut rule_names);
				}
			}
		}
	}

	rule_names
}

fn collect_matched_rule<'a>(rule: &'a EvaluatedRule, rule_names: &mut Vec<&'a str>) {
	if rule.should_run() {
		rule_names.push(rule.rule.name.as_str());
	}
}

fn count_config_matched_files(evaluation: &[EvaluatedEntry]) -> usize {
	collect_matched_files(evaluation).len()
}

fn collect_matched_files(evaluation: &[EvaluatedEntry]) -> BTreeSet<std::path::PathBuf> {
	let mut matched_files = BTreeSet::new();

	for entry in evaluation {
		match entry {
			EvaluatedEntry::Rule(rule) => collect_rule_matches(rule, &mut matched_files),
			EvaluatedEntry::Group(group) => {
				for rule in &group.rules {
					collect_rule_matches(rule, &mut matched_files);
				}
			}
		}
	}

	matched_files
}

fn collect_rule_matches(rule: &EvaluatedRule, matched_files: &mut BTreeSet<std::path::PathBuf>) {
	for path in &rule.matches {
		matched_files.insert(path.clone());
	}
}

fn execute_config_entries(
	renderer: &Renderer,
	on_failure: OnFailure,
	evaluation: &[EvaluatedEntry],
	repo_root: &std::path::Path,
	command_env: &CommandEnv,
	args: &ConfigRunArgs,
) -> Result<TaskCounters> {
	let mut counts = TaskCounters::default();

	for entry in evaluation {
		match entry {
			EvaluatedEntry::Rule(rule) => {
				if !rule.should_run() {
					continue;
				}
				let state = execute_config_rule(renderer, rule, repo_root, command_env, args);
				counts.add_state(state);
			}
			EvaluatedEntry::Group(group) => {
				if !group.should_run() {
					continue;
				}
				counts.add(execute_config_group(renderer, group, repo_root, command_env, args)?);
			}
		}

		if counts.has_non_success() && on_failure == OnFailure::Stop {
			break;
		}
	}

	Ok(counts)
}

fn execute_config_entries_json(
	on_failure: OnFailure,
	evaluation: &[EvaluatedEntry],
	repo_root: &std::path::Path,
	command_env: &CommandEnv,
	args: &ConfigRunArgs,
) -> Result<(TaskCounters, Vec<serde_json::Value>)> {
	let mut counts = TaskCounters::default();
	let mut executions = Vec::new();

	for entry in evaluation {
		match entry {
			EvaluatedEntry::Rule(rule) => {
				if !rule.should_run() {
					continue;
				}
				let result = run_config_rule_task(rule, repo_root, command_env, args.debug);
				counts.add_state(result.state);
				executions.push(rule_execution_json(
					rule,
					None,
					&result,
					repo_root,
					effective_render_mode(args.render, args.no_color),
				));
			}
			EvaluatedEntry::Group(group) => {
				if !group.should_run() {
					continue;
				}
				let results = run_config_group_tasks(group, repo_root, command_env, args)?;
				let mut group_counts = TaskCounters::default();
				for (_, result) in &results {
					group_counts.add_state(result.state);
				}
				counts.add(group_counts);
				executions.push(group_execution_json(
					group,
					&results,
					repo_root,
					effective_render_mode(args.render, args.no_color),
				));
			}
		}

		if counts.has_non_success() && on_failure == OnFailure::Stop {
			break;
		}
	}

	Ok((counts, executions))
}

fn execute_config_rule(
	renderer: &Renderer,
	rule: &EvaluatedRule,
	repo_root: &std::path::Path,
	command_env: &CommandEnv,
	args: &ConfigRunArgs,
) -> runner::ResultState {
	let render_mode = effective_render_mode(args.render, args.no_color);
	// `--quiet` hides successful output, which is only known after the fact, so it keeps capturing.
	if !args.quiet
		&& should_stream(1, 1, args.debug)
		&& let Ok(invocations) = rule_invocations(rule)
		&& let Ok(task) = rule_task(rule, repo_root, command_env)
	{
		renderer.render_task_stage();
		let live = LiveTaskRenderer { renderer, repo_root };
		let result = runner::run_task_streaming(&task, &invocations, false, &live);
		if result.state != runner::ResultState::Success {
			render_rule_fail_text(rule, &result, repo_root, render_mode);
		}
		return result.state;
	}

	let result = run_config_rule_task(rule, repo_root, command_env, args.debug);
	render_config_rule_result(renderer, rule, &result, repo_root, args.debug, render_mode, args.quiet);
	result.state
}

fn execute_config_group(
	renderer: &Renderer,
	group: &EvaluatedGroup,
	repo_root: &std::path::Path,
	command_env: &CommandEnv,
	args: &ConfigRunArgs,
) -> Result<TaskCounters> {
	let results = run_config_group_tasks(group, repo_root, command_env, args)?;

	let mut counts = TaskCounters::default();
	for (rule, result) in &results {
		render_config_rule_result(
			renderer,
			rule,
			result,
			repo_root,
			args.debug,
			effective_render_mode(args.render, args.no_color),
			args.quiet,
		);
		counts.add_state(result.state);
	}

	if counts.has_non_success() {
		render_group_fail_text(group, effective_render_mode(args.render, args.no_color));
	}

	Ok(counts)
}

fn run_config_group_tasks<'a>(
	group: &'a EvaluatedGroup,
	repo_root: &std::path::Path,
	command_env: &CommandEnv,
	args: &ConfigRunArgs,
) -> Result<Vec<(&'a EvaluatedRule, runner::TaskResult)>> {
	let runnable: Vec<_> = group.rules.iter().filter(|rule| rule.should_run()).collect();
	let jobs = group
		.group
		.jobs
		.unwrap_or_else(|| args.effective_jobs())
		.clamp(1, runnable.len().max(1));

	if runnable.len() <= 1 || jobs <= 1 {
		return Ok(runnable
			.iter()
			.map(|rule| (*rule, run_config_rule_task(rule, repo_root, command_env, args.debug)))
			.collect::<Vec<_>>());
	}

	let pool = rayon::ThreadPoolBuilder::new()
		.num_threads(jobs)
		.build()
		.map_err(|error| anyhow!(error.to_string()))?;

	Ok(pool.install(|| {
		runnable
			.par_iter()
			.map(|rule| (*rule, run_config_rule_task(rule, repo_root, command_env, args.debug)))
			.collect::<Vec<_>>()
	}))
}

fn rule_invocations(rule: &EvaluatedRule) -> Result<Vec<runner::Invocation>, error::PullhookError> {
	runner::prepare_invocations(Some(rule.command.as_deref().unwrap_or_default()), None)
}

/// A rule runs at the repository root with its own matched files in `PULLHOOK_MATCHED_FILE_LIST`.
fn rule_task(
	rule: &EvaluatedRule,
	repo_root: &std::path::Path,
	command_env: &CommandEnv,
) -> Result<runner::Task, error::PullhookError> {
	Ok(runner::Task {
		cwd: repo_root.to_path_buf(),
		env: command_env.task(&rule.matches)?,
	})
}

fn run_config_rule_task(
	rule: &EvaluatedRule,
	repo_root: &std::path::Path,
	command_env: &CommandEnv,
	debug_enabled: bool,
) -> runner::TaskResult {
	let prepared =
		rule_invocations(rule).and_then(|invocations| Ok((invocations, rule_task(rule, repo_root, command_env)?)));
	match prepared {
		Ok((invocations, task)) => runner::run_task_dir(&task, &invocations, false, debug_enabled),
		Err(error) => runner::TaskResult {
			cwd: repo_root.to_path_buf(),
			outputs: Vec::new(),
			state: runner::ResultState::SpawnError,
			error: Some(error),
		},
	}
}

fn render_config_rule_result(
	renderer: &Renderer,
	rule: &EvaluatedRule,
	result: &runner::TaskResult,
	repo_root: &std::path::Path,
	debug_enabled: bool,
	render_mode: RenderMode,
	quiet: bool,
) {
	let failed = result.state != runner::ResultState::Success;
	if quiet && !failed {
		return;
	}

	render_task_results(renderer, std::slice::from_ref(result), repo_root);
	report_debug_errors(debug_enabled, std::slice::from_ref(result));
	if failed {
		render_rule_fail_text(rule, result, repo_root, render_mode);
	}
}

fn render_rule_fail_text(
	rule: &EvaluatedRule,
	result: &runner::TaskResult,
	repo_root: &std::path::Path,
	render_mode: RenderMode,
) {
	if let Some(message) = rule_fail_text_message(rule, result, repo_root, render_mode) {
		errln!("{message}");
	}
}

fn render_group_fail_text(group: &EvaluatedGroup, render_mode: RenderMode) {
	if let Some(message) = group_fail_text_message(group, render_mode) {
		errln!("{message}");
	}
}

fn rule_fail_text_message(
	rule: &EvaluatedRule,
	result: &runner::TaskResult,
	repo_root: &std::path::Path,
	render_mode: RenderMode,
) -> Option<String> {
	let fail_text = rule.rule.fail_text.as_ref()?;
	let (command, exit_code) = result.outputs.last().map_or_else(
		|| ("", "unavailable".to_owned()),
		|output| {
			(
				output.command.as_str(),
				output
					.exit_code
					.map_or_else(|| "unavailable".to_owned(), |code| code.to_string()),
			)
		},
	);
	let cwd = runner::relative_cwd_label(&result.cwd, repo_root);
	let context = FailTextContext {
		rule: &rule.rule.name,
		command,
		cwd: &cwd,
		exit_code: &exit_code,
	};
	Some(fail_text.render(&context, render_mode))
}

fn group_fail_text_message(group: &EvaluatedGroup, render_mode: RenderMode) -> Option<String> {
	let fail_text = group.group.fail_text.as_ref()?;
	let context = FailTextContext {
		rule: &group.group.name,
		command: "parallel group",
		cwd: ".",
		exit_code: "1",
	};
	Some(fail_text.render(&context, render_mode))
}

fn group_execution_json(
	group: &EvaluatedGroup,
	results: &[(&EvaluatedRule, runner::TaskResult)],
	repo_root: &std::path::Path,
	render_mode: RenderMode,
) -> serde_json::Value {
	json!({
		"type": "group",
		"name": group.group.name,
		"jobs": group.group.jobs,
		"failText": results
			.iter()
			.any(|(_, result)| result.state != runner::ResultState::Success)
			.then(|| group_fail_text_message(group, render_mode))
			.flatten(),
		"results": results
			.iter()
			.map(|(rule, result)| rule_execution_json(rule, Some(&group.group.name), result, repo_root, render_mode))
			.collect::<Vec<_>>(),
	})
}

fn rule_execution_json(
	rule: &EvaluatedRule,
	parent_group: Option<&str>,
	result: &runner::TaskResult,
	repo_root: &std::path::Path,
	render_mode: RenderMode,
) -> serde_json::Value {
	json!({
		"type": "rule",
		"name": rule.rule.name,
		"parentGroup": parent_group,
		"cwd": runner::relative_cwd_label(&result.cwd, repo_root),
		"state": result_state_label(result.state),
		"failText": (result.state != runner::ResultState::Success)
			.then(|| rule_fail_text_message(rule, result, repo_root, render_mode))
			.flatten(),
		"error": result.error.as_ref().map(|error| chain_message(error)),
		"outputs": result.outputs.iter().map(invocation_output_json).collect::<Vec<_>>(),
	})
}

pub(super) fn invocation_output_json(output: &runner::InvocationOutput) -> serde_json::Value {
	json!({
		"command": output.command,
		"stdout": output.stdout,
		"stderr": output.stderr,
		"state": result_state_label(output.state),
		"exitCode": output.exit_code,
	})
}

pub(super) const fn result_state_label(state: runner::ResultState) -> &'static str {
	match state {
		runner::ResultState::Success => "success",
		runner::ResultState::Failed => "failed",
		runner::ResultState::Interrupted => "interrupted",
		runner::ResultState::SpawnError => "spawn_error",
	}
}
