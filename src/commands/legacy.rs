//! Legacy top-level `--pattern`/`--install` mode.

use anyhow::{Context, Result, anyhow};
use serde_json::json;
use tracing::debug;

use super::run::{invocation_output_json, result_state_label};
use super::{discover_repo_from_cwd_for_output, effective_render_mode, ensure_json_without_debug, result_for_output};
use crate::cli::RunArgs;
use crate::command_env::{CommandEnv, Revisions};
use crate::error::{self, chain_message};
use crate::git::{Changes, GitRepo};
use crate::hook::{HookCheck, hook_json};
use crate::json_error::print_json_error;
use crate::matcher;
use crate::output::{DryRunSummary, NonSuccessReport, Renderer, Summary, TaskBlock};
use crate::pm::{self, detect_package_manager};
use crate::runner;

#[derive(Debug, Clone)]
struct RunConfig {
	pattern: String,
	command: Option<String>,
	script: Option<String>,
	once: bool,
}

#[derive(Debug, Clone)]
pub(super) struct InstallPlan {
	package_manager: &'static str,
	pub(super) pattern: String,
	pub(super) command: String,
}

#[derive(Debug, Clone)]
struct LegacyJsonContext {
	hook: Option<HookCheck>,
	changes: Changes,
	run_config: RunConfig,
	matched_files: Vec<std::path::PathBuf>,
	invocations: Vec<runner::Invocation>,
	tasks: Vec<std::path::PathBuf>,
	missing_dirs: Vec<std::path::PathBuf>,
}

/// Renders tasks whose output streams live: header before, status after.
pub(super) struct LiveTaskRenderer<'a> {
	pub(super) renderer: &'a Renderer,
	pub(super) repo_root: &'a std::path::Path,
}

impl runner::StreamObserver for LiveTaskRenderer<'_> {
	fn task_started(&self, cwd: &std::path::Path) {
		self.renderer
			.render_stream_task_start(&runner::relative_cwd_label(cwd, self.repo_root));
	}

	fn invocation_started(&self, command: &str) {
		self.renderer.render_stream_command(command);
	}

	fn task_finished(&self, result: &runner::TaskResult) {
		let relative = runner::relative_cwd_label(&result.cwd, self.repo_root);
		self.renderer.render_stream_task_outcome(&relative, result.state);
		render_non_success_report(self.renderer, result, &relative);
	}
}

/// Stream output live when nothing runs in parallel; capture it otherwise so parallel output never interleaves.
pub(super) const fn should_stream(task_count: usize, jobs: usize, debug_enabled: bool) -> bool {
	!debug_enabled && (task_count <= 1 || jobs <= 1)
}

pub fn run_legacy(cli: &RunArgs) -> Result<()> {
	if cli.pattern.is_none() && !cli.install {
		let error = anyhow!("missing required argument: use `--pattern <glob>`, `--install`, or the `run` subcommand");
		if cli.json {
			print_json_error(&error)?;
		}
		return Err(error);
	}
	ensure_json_without_debug(cli.json, cli.debug)?;

	let renderer = Renderer::new(effective_render_mode(cli.render, cli.no_color));
	let (_, repo) = discover_repo_from_cwd_for_output(cli.debug, cli.json)?;
	let hook = cli.hook.map(|hook| HookCheck::run(hook, &repo));
	if let Some(check) = hook.as_ref().filter(|check| check.skipped()) {
		return report_hook_skip(cli, &renderer, check);
	}

	let repo_root = repo.root().to_path_buf();
	let run_config = result_for_output(resolve_run_config(cli, &repo, &repo_root), cli.json)?;
	let (changes, matched_files) = result_for_output(collect_matches(cli, &repo, &run_config), cli.json)?;
	let changed_count = changes.files.len();
	let invocations = result_for_output(
		runner::prepare_invocations(run_config.command.as_deref(), run_config.script.as_deref())
			.context("failed to prepare command invocations"),
		cli.json,
	)?;
	let runner::TaskPlan {
		dirs: tasks,
		missing: missing_dirs,
	} = runner::plan_task_dirs(&repo_root, &matched_files, run_config.once);

	if cli.json {
		return run_legacy_json(
			cli,
			&LegacyJsonContext {
				hook,
				changes,
				run_config,
				matched_files,
				invocations,
				tasks,
				missing_dirs,
			},
			&repo_root,
		);
	}

	renderer.render_prepare_stage(&run_config.pattern);
	renderer.render_discovery_stage(changed_count, matched_files.len());

	if matched_files.is_empty() {
		renderer.render_no_match_stage(&run_config.pattern, changed_count, matched_files.len());
		return Ok(());
	}

	if let Some(message) = &cli.message {
		renderer.render_message_stage(message);
	}
	renderer.render_missing_dirs(&relative_labels(&missing_dirs, &repo_root));

	if invocations.is_empty() {
		renderer.render_summary_stage(Summary {
			matched_files: matched_files.len(),
			task_dirs: 0,
			passed: 0,
			failed: 0,
			interrupted: 0,
			skipped: missing_dirs.len(),
		});
		return Ok(());
	}
	if cli.dry_run {
		let planned_commands = print_dry_run(&renderer, &tasks, &invocations, &repo_root);
		renderer.render_dry_run_summary_stage(DryRunSummary {
			matched_files: matched_files.len(),
			task_dirs: tasks.len(),
			planned_commands,
		});
		return Ok(());
	}

	let (_command_env, tasks) = plan_tasks(&tasks, &matched_files, &changes, &repo_root, run_config.once)?;
	let results = if should_stream(tasks.len(), cli.effective_jobs(), cli.debug) {
		renderer.render_task_stage();
		let live = LiveTaskRenderer {
			renderer: &renderer,
			repo_root: &repo_root,
		};
		runner::run_tasks_streaming(&tasks, &invocations, cli.shell, &live)
	} else {
		let results = runner::run_tasks(&tasks, &invocations, cli.effective_jobs(), cli.shell, cli.debug)
			.context("failed to execute tasks")?;
		render_task_results(&renderer, &results, &repo_root);
		results
	};

	report_debug_errors(cli.debug, &results);
	let counts = summarize_results(&results);
	let failure_count = counts.failed + counts.interrupted;
	render_summary(&renderer, matched_files.len(), counts, missing_dirs.len());

	if failure_count > 0 {
		return Err(anyhow!("{failure_count} task(s) failed"));
	}

	Ok(())
}

fn run_legacy_json(cli: &RunArgs, context: &LegacyJsonContext, repo_root: &std::path::Path) -> Result<()> {
	if cli.dry_run {
		let planned_commands = context.tasks.len() * context.invocations.len();
		outln!(
			"{}",
			serde_json::to_string_pretty(&legacy_dry_run_json(cli, context, planned_commands, repo_root))?
		);
		return Ok(());
	}

	if context.matched_files.is_empty() || context.invocations.is_empty() {
		let empty = legacy_run_json(cli, context, repo_root, TaskCounters::default(), &[], None);
		outln!("{}", serde_json::to_string_pretty(&empty)?);
		return Ok(());
	}

	let (_command_env, tasks) = result_for_output(
		plan_tasks(
			&context.tasks,
			&context.matched_files,
			&context.changes,
			repo_root,
			context.run_config.once,
		),
		true,
	)?;
	let results = runner::run_tasks(&tasks, &context.invocations, cli.effective_jobs(), cli.shell, cli.debug)
		.context("failed to execute tasks")?;
	let counts = summarize_results(&results);
	let failure_count = counts.failed + counts.interrupted;
	let executions = results
		.iter()
		.map(|result| task_result_json(result, repo_root))
		.collect::<Vec<_>>();
	let error = (failure_count > 0).then(|| format!("{failure_count} task(s) failed"));
	let report = legacy_run_json(cli, context, repo_root, counts, &executions, error.as_deref());
	outln!("{}", serde_json::to_string_pretty(&report)?);
	if let Some(error) = error {
		return Err(anyhow!(error));
	}

	Ok(())
}

fn legacy_dry_run_json(
	cli: &RunArgs,
	context: &LegacyJsonContext,
	planned_commands: usize,
	repo_root: &std::path::Path,
) -> serde_json::Value {
	let LegacyJsonContext {
		hook,
		changes,
		run_config,
		matched_files,
		invocations,
		tasks,
		missing_dirs,
	} = context;
	json!({
		"status": "ok",
		"code": serde_json::Value::Null,
		"error": serde_json::Value::Null,
		"mode": "dry-run",
		"hook": hook_json(hook.as_ref()),
		"pattern": run_config.pattern,
		"command": run_config.command,
		"script": run_config.script,
		"message": cli.message,
		"once": run_config.once,
		"shell": cli.shell,
		"jobs": cli.effective_jobs(),
		"changedCount": changes.files.len(),
		"matchedFiles": matched_files.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
		"tasks": relative_labels(tasks, repo_root),
		"skippedDirs": relative_labels(missing_dirs, repo_root),
		"invocations": invocations.iter().map(|invocation| invocation.display().into_owned()).collect::<Vec<_>>(),
		"plannedCommands": planned_commands,
	})
}

fn legacy_run_json(
	cli: &RunArgs,
	context: &LegacyJsonContext,
	repo_root: &std::path::Path,
	counts: TaskCounters,
	results: &[serde_json::Value],
	error: Option<&str>,
) -> serde_json::Value {
	let LegacyJsonContext {
		hook,
		changes,
		run_config,
		matched_files,
		missing_dirs,
		..
	} = context;
	let skipped_dirs = relative_labels(missing_dirs, repo_root);
	json!({
		"status": if error.is_some() { "error" } else { "ok" },
		"code": if error.is_some() { json!("command_failed") } else { serde_json::Value::Null },
		"error": error,
		"mode": "run",
		"hook": hook_json(hook.as_ref()),
		"pattern": run_config.pattern,
		"command": run_config.command,
		"script": run_config.script,
		"message": cli.message,
		"once": run_config.once,
		"shell": cli.shell,
		"jobs": cli.effective_jobs(),
		"changedCount": changes.files.len(),
		"matchedFiles": matched_files.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
		"skippedDirs": skipped_dirs,
		"summary": {
			"matchedFiles": matched_files.len(),
			"taskDirs": counts.task_dirs,
			"passed": counts.passed,
			"failed": counts.failed,
			"interrupted": counts.interrupted,
			"skipped": skipped_dirs.len(),
		},
		"results": results,
	})
}

fn relative_labels(dirs: &[std::path::PathBuf], repo_root: &std::path::Path) -> Vec<String> {
	dirs.iter()
		.map(|dir| runner::relative_cwd_label(dir, repo_root))
		.collect()
}

fn task_result_json(result: &runner::TaskResult, repo_root: &std::path::Path) -> serde_json::Value {
	json!({
		"cwd": runner::relative_cwd_label(&result.cwd, repo_root),
		"state": result_state_label(result.state),
		"error": result.error.as_ref().map(|error| chain_message(error)),
		"outputs": result.outputs.iter().map(invocation_output_json).collect::<Vec<_>>(),
	})
}

fn resolve_run_config(cli: &RunArgs, repo: &GitRepo, repo_root: &std::path::Path) -> Result<RunConfig> {
	let mut pattern = cli.pattern.clone().unwrap_or_default();
	let mut command = cli.command.clone();
	let script = cli.script.clone();
	let once = cli.effective_once();

	if cli.install {
		let resolved = match resolve_install_plan(repo_root, "failed to detect package manager for --install") {
			Ok(resolved) => resolved,
			Err(error) => {
				// A stale or ambiguous lock file only matters when something an install reacts to changed.
				let pattern = pm::any_install_pattern();
				let run_config = RunConfig {
					pattern,
					command: None,
					script: None,
					once,
				};
				let (_, matched_files) = collect_matches(cli, repo, &run_config)?;
				if matched_files.is_empty() {
					return Ok(run_config);
				}
				return Err(error.into());
			}
		};
		pattern = resolved.pattern;
		command = Some(resolved.command);

		if cli.debug {
			debug!(
				package_manager = resolved.package_manager,
				pattern = pattern,
				command = command.as_deref().unwrap_or_default(),
				"resolved --install settings"
			);
		}
	}

	Ok(RunConfig {
		pattern,
		command,
		script,
		once,
	})
}

pub(super) fn resolve_install_plan(
	repo_root: &std::path::Path,
	error_context: &str,
) -> Result<InstallPlan, error::PullhookError> {
	let package_manager =
		detect_package_manager(repo_root).map_err(|error| error::PullhookError::PackageManagerDetection {
			context: error_context.to_owned(),
			source: Box::new(error),
		})?;

	Ok(InstallPlan {
		package_manager: package_manager.name(),
		pattern: package_manager.install_pattern(),
		command: package_manager.install_command(),
	})
}

fn collect_matches(
	cli: &RunArgs,
	repo: &GitRepo,
	run_config: &RunConfig,
) -> Result<(Changes, Vec<std::path::PathBuf>)> {
	let matcher = matcher::compile(&run_config.pattern).context("failed to compile pattern")?;
	let changes = repo
		.changes(cli.base.as_deref(), cli.debug)
		.context("failed to resolve diff base or read changed files")?;
	let matched_files: Vec<_> = changes
		.files
		.iter()
		.filter(|path| matcher.is_match(path))
		.cloned()
		.collect();

	if cli.debug {
		debug!(count = changes.files.len(), "loaded changed files");
		debug!(base = %changes.base, "resolved diff base");
		debug!(count = matched_files.len(), "matched changed files");
		for path in &matched_files {
			debug!(matched = %path.display(), "pattern match");
		}
	}

	Ok((changes, matched_files))
}

/// Pair each task directory with the `PULLHOOK_*` variables for the files that made it run. The returned
/// [`CommandEnv`] owns the file lists, so it must outlive the tasks.
fn plan_tasks(
	dirs: &[std::path::PathBuf],
	matched_files: &[std::path::PathBuf],
	changes: &Changes,
	repo_root: &std::path::Path,
	once: bool,
) -> Result<(CommandEnv, Vec<runner::Task>)> {
	let revisions = Revisions {
		base: changes.base_id.clone(),
		head: changes.head_id.clone(),
	};
	let command_env = CommandEnv::new(repo_root, Some(&revisions), &changes.files)?;
	let mut tasks = Vec::with_capacity(dirs.len());
	for dir in dirs {
		let in_dir = matched_files
			.iter()
			.filter(|path| once || repo_root.join(path.parent().unwrap_or_else(|| std::path::Path::new(""))) == *dir);
		tasks.push(runner::Task {
			cwd: dir.clone(),
			env: command_env.task(in_dir)?,
		});
	}
	Ok((command_env, tasks))
}

/// Report that the hook found nothing pulled: one line of text, or a JSON document with nothing matched.
fn report_hook_skip(cli: &RunArgs, renderer: &Renderer, check: &HookCheck) -> Result<()> {
	let reason = check.skip_reason.as_deref().unwrap_or_default();
	if !cli.json {
		renderer.render_hook_skip(reason);
		return Ok(());
	}

	let summary = json!({
		"matchedFiles": 0,
		"taskDirs": 0,
		"passed": 0,
		"failed": 0,
		"interrupted": 0,
		"skipped": 0,
	});
	let mut report = json!({
		"status": "ok",
		"code": serde_json::Value::Null,
		"error": serde_json::Value::Null,
		"mode": if cli.dry_run { "dry-run" } else { "run" },
		"hook": check.to_json(),
		"pattern": cli.pattern,
		"command": cli.command,
		"script": cli.script,
		"message": cli.message,
		"once": cli.effective_once(),
		"shell": cli.shell,
		"jobs": cli.effective_jobs(),
		"changedCount": 0,
		"matchedFiles": [],
		"skippedDirs": [],
	});
	if cli.dry_run {
		report["tasks"] = json!([]);
		report["invocations"] = json!([]);
		report["plannedCommands"] = json!(0);
	} else {
		report["summary"] = summary;
		report["results"] = json!([]);
	}
	outln!("{}", serde_json::to_string_pretty(&report)?);
	Ok(())
}

pub(super) fn render_task_results(renderer: &Renderer, results: &[runner::TaskResult], repo_root: &std::path::Path) {
	renderer.render_task_stage();

	for result in results {
		let relative = runner::relative_cwd_label(&result.cwd, repo_root);

		renderer.render_task_block(TaskBlock {
			relative_cwd: &relative,
			commands: &result.outputs,
			outcome: result.state,
		});

		render_non_success_report(renderer, result, &relative);
	}
}

fn render_non_success_report(renderer: &Renderer, result: &runner::TaskResult, relative_cwd: &str) {
	if result.state == runner::ResultState::Success {
		return;
	}

	let (command, exit_code) = result.outputs.last().map_or(("<unknown>", None), |output| {
		(output.command.as_str(), output.exit_code)
	});
	let reason = result.spawn_failure();
	renderer.render_non_success_report(NonSuccessReport {
		relative_cwd,
		command,
		outcome: result.state,
		exit_code,
		reason: reason.as_deref(),
	});
}

pub(super) fn report_debug_errors(debug_enabled: bool, results: &[runner::TaskResult]) {
	if !debug_enabled {
		return;
	}

	for result in results {
		if result.state != runner::ResultState::Success
			&& let Some(error) = &result.error
		{
			errln!("error in {}: {}", result.cwd.display(), chain_message(error));
		}
	}
}

fn render_summary(renderer: &Renderer, matched_files: usize, counts: TaskCounters, skipped: usize) {
	renderer.render_summary_stage(Summary {
		matched_files,
		task_dirs: counts.task_dirs,
		passed: counts.passed,
		failed: counts.failed,
		interrupted: counts.interrupted,
		skipped,
	});
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TaskCounters {
	pub(super) task_dirs: usize,
	pub(super) passed: usize,
	pub(super) failed: usize,
	pub(super) interrupted: usize,
}

impl TaskCounters {
	pub(super) const fn add(&mut self, other: Self) {
		self.task_dirs += other.task_dirs;
		self.passed += other.passed;
		self.failed += other.failed;
		self.interrupted += other.interrupted;
	}

	pub(super) const fn add_state(&mut self, state: runner::ResultState) {
		self.task_dirs += 1;
		match state {
			runner::ResultState::Success => self.passed += 1,
			runner::ResultState::Failed | runner::ResultState::SpawnError => self.failed += 1,
			runner::ResultState::Interrupted => self.interrupted += 1,
		}
	}

	pub(super) const fn has_non_success(self) -> bool {
		self.failed > 0 || self.interrupted > 0
	}
}

fn summarize_results(results: &[runner::TaskResult]) -> TaskCounters {
	let mut counts = TaskCounters::default();

	for result in results {
		counts.add_state(result.state);
	}

	counts
}

fn print_dry_run(
	renderer: &Renderer,
	tasks: &[std::path::PathBuf],
	invocations: &[runner::Invocation],
	repo_root: &std::path::Path,
) -> usize {
	renderer.render_dry_run_stage();
	let mut planned_commands = 0usize;

	for cwd in tasks {
		let relative = runner::relative_cwd_label(cwd, repo_root);

		for invocation in invocations {
			let command = invocation.display();
			renderer.render_dry_run_block(&relative, command.as_ref());
			planned_commands += 1;
		}
	}

	planned_commands
}
