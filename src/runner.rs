//! Command execution and task scheduling.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use rayon::prelude::*;
use tracing::debug;

use crate::command_env::TaskEnv;
use crate::error::PullhookError;

/// A runnable invocation.
#[derive(Debug, Clone)]
pub enum Invocation {
	/// User-supplied command from `--command`.
	Command {
		/// Original command string.
		raw: String,
		/// Parsed argv.
		argv: Vec<String>,
	},
	/// Script invocation from `--script`.
	Script {
		/// Script name.
		script: String,
	},
}

impl Invocation {
	#[must_use]
	pub fn display(&self) -> Cow<'_, str> {
		match self {
			Self::Command { raw, .. } => Cow::Borrowed(raw),
			Self::Script { script } => Cow::Owned(format!("npm run-script {script}")),
		}
	}
}

/// Execution state for an invocation or a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultState {
	/// Process exited with success status.
	Success,
	/// Process exited with a non-zero exit code.
	Failed,
	/// Process exited without an exit code (usually signal termination).
	Interrupted,
	/// Process failed to spawn.
	SpawnError,
}

/// Output from a single invocation.
#[derive(Debug, Clone)]
pub struct InvocationOutput {
	/// Display command text.
	pub command: String,
	/// Captured stdout (lossy-decoded, empty in debug mode).
	pub stdout: String,
	/// Captured stderr (lossy-decoded, empty in debug mode).
	pub stderr: String,
	/// Explicit invocation result state.
	pub state: ResultState,
	/// Exit code when available.
	pub exit_code: Option<i32>,
}

/// Execution result for a single task directory.
#[derive(Debug)]
pub struct TaskResult {
	/// Task current working directory.
	pub cwd: PathBuf,
	/// Outputs from invocations run in this task.
	pub outputs: Vec<InvocationOutput>,
	/// Explicit task result state.
	pub state: ResultState,
	/// Error produced by the first failed invocation, if any.
	pub error: Option<PullhookError>,
}

impl TaskResult {
	/// Human-readable reason a task failed to start, when it did.
	#[must_use]
	pub fn spawn_failure(&self) -> Option<String> {
		match &self.error {
			Some(PullhookError::CommandIo { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
				Some("program not found".to_owned())
			}
			Some(PullhookError::CommandIo { source, .. }) => Some(source.to_string()),
			_ => None,
		}
	}
}

/// One directory's run: where its commands execute and the `PULLHOOK_*` variables they receive.
#[derive(Debug, Clone)]
pub struct Task {
	/// Working directory.
	pub cwd: PathBuf,
	/// Extra environment variables for every invocation.
	pub env: TaskEnv,
}

/// Task directories to run, plus matched directories that no longer exist.
#[derive(Debug, Default)]
pub struct TaskPlan {
	/// Existing directories to run in, deduplicated, in first-match order.
	pub dirs: Vec<PathBuf>,
	/// Matched directories that were removed by the pull, in first-match order.
	pub missing: Vec<PathBuf>,
}

/// Live progress hooks for tasks whose output streams straight to the terminal.
pub trait StreamObserver {
	/// A task is about to run its first invocation in `cwd`.
	fn task_started(&self, cwd: &Path);
	/// An invocation is about to start.
	fn invocation_started(&self, command: &str);
	/// A task finished (successfully or not).
	fn task_finished(&self, result: &TaskResult);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputMode {
	/// Capture stdout/stderr for ordered, non-interleaved rendering.
	Capture,
	/// Let the child write to our stdout/stderr directly.
	Inherit,
}

#[derive(Debug)]
struct InvocationExecution {
	output: InvocationOutput,
	error: Option<PullhookError>,
}

const NO_OUTPUT_CAPTURED: &str = "no output captured";
const NO_EXIT_CODE_CAPTURED: &str = "process terminated without an exit code";
const SEE_STREAMED_OUTPUT: &str = "see streamed output above";
const NO_EXIT_CODE_STREAMED_OUTPUT: &str = "process terminated without an exit code; see streamed output above";

/// Build invocation list in deterministic order.
pub fn prepare_invocations(command: Option<&str>, script: Option<&str>) -> Result<Vec<Invocation>, PullhookError> {
	let mut invocations = Vec::new();

	if let Some(command_text) = command {
		let argv = parse_command(command_text)?;
		invocations.push(Invocation::Command {
			raw: command_text.to_owned(),
			argv,
		});
	}

	if let Some(script_name) = script {
		invocations.push(Invocation::Script {
			script: script_name.to_owned(),
		});
	}

	Ok(invocations)
}

/// Parse a command string into argv without invoking a shell.
pub fn parse_command(command: &str) -> Result<Vec<String>, PullhookError> {
	let parsed = shell_words::split(command).map_err(|error| PullhookError::CommandParse {
		command: command.to_owned(),
		reason: error.to_string(),
	})?;

	if parsed.is_empty() {
		return Err(PullhookError::CommandParse {
			command: command.to_owned(),
			reason: "command cannot be empty".to_owned(),
		});
	}

	Ok(parsed)
}

/// Plan task directories from matched file paths.
///
/// Each directory runs at most once: commands never receive the matched file name, so running the same command
/// twice in one directory (e.g. `package.json` and `package-lock.json` both changed) would only race with itself.
/// Directories deleted by the pull are reported separately instead of failing to spawn.
#[must_use]
pub fn plan_task_dirs(repo_root: &Path, matched_paths: &[PathBuf], once: bool) -> TaskPlan {
	if once {
		return TaskPlan {
			dirs: vec![repo_root.to_path_buf()],
			missing: Vec::new(),
		};
	}

	let mut seen = HashSet::new();
	let mut plan = TaskPlan::default();
	for relative_path in matched_paths {
		let relative_dir = relative_path.parent().unwrap_or_else(|| Path::new(""));
		let dir = repo_root.join(relative_dir);
		if !seen.insert(dir.clone()) {
			continue;
		}

		if dir.is_dir() {
			plan.dirs.push(dir);
		} else {
			plan.missing.push(dir);
		}
	}
	plan
}

/// Execute tasks one at a time with output going straight to the terminal.
///
/// Used when nothing runs in parallel, so long commands (`npm install`) show progress live instead of after exit.
pub fn run_tasks_streaming(
	tasks: &[Task],
	invocations: &[Invocation],
	shell: bool,
	observer: &dyn StreamObserver,
) -> Vec<TaskResult> {
	tasks
		.iter()
		.map(|task| run_task_streaming(task, invocations, shell, observer))
		.collect()
}

/// Execute one task with output going straight to the terminal.
pub fn run_task_streaming(
	task: &Task,
	invocations: &[Invocation],
	shell: bool,
	observer: &dyn StreamObserver,
) -> TaskResult {
	observer.task_started(&task.cwd);
	let result = run_task_dir_with(task, invocations, shell, OutputMode::Inherit, false, Some(observer));
	observer.task_finished(&result);
	result
}

/// Execute tasks in parallel and return results in task order.
pub fn run_tasks(
	tasks: &[Task],
	invocations: &[Invocation],
	jobs: usize,
	shell: bool,
	debug_enabled: bool,
) -> Result<Vec<TaskResult>, PullhookError> {
	if tasks.len() <= 1 || jobs <= 1 {
		return Ok(tasks
			.iter()
			.map(|task| run_task_dir(task, invocations, shell, debug_enabled))
			.collect());
	}

	let pool = rayon::ThreadPoolBuilder::new()
		.num_threads(jobs)
		.build()
		.map_err(|error| PullhookError::Message(error.to_string()))?;

	let results = pool.install(|| {
		tasks
			.par_iter()
			.map(|task| run_task_dir(task, invocations, shell, debug_enabled))
			.collect::<Vec<_>>()
	});

	Ok(results)
}

/// Compute a display cwd relative to repository root.
#[must_use]
pub fn relative_cwd_label(cwd: &Path, repo_root: &Path) -> String {
	cwd.strip_prefix(repo_root)
		.ok()
		.filter(|&path| !path.as_os_str().is_empty())
		.map_or_else(|| ".".to_owned(), |path| path.display().to_string())
}

/// Execute one task directory with the provided invocations.
///
/// Output is captured, except in debug mode where it streams so it lines up with the debug log.
#[must_use]
pub fn run_task_dir(task: &Task, invocations: &[Invocation], shell: bool, debug_enabled: bool) -> TaskResult {
	let mode = if debug_enabled {
		OutputMode::Inherit
	} else {
		OutputMode::Capture
	};
	run_task_dir_with(task, invocations, shell, mode, debug_enabled, None)
}

fn run_task_dir_with(
	task: &Task,
	invocations: &[Invocation],
	shell: bool,
	mode: OutputMode,
	debug_enabled: bool,
	observer: Option<&dyn StreamObserver>,
) -> TaskResult {
	let mut outputs = Vec::new();

	for invocation in invocations {
		if let Some(observer) = observer {
			observer.invocation_started(&invocation.display());
		}
		let InvocationExecution { output, error } = run_invocation(invocation, task, shell, mode, debug_enabled);
		let state = output.state;
		outputs.push(output);

		if let Some(error) = error {
			return TaskResult {
				cwd: task.cwd.clone(),
				outputs,
				state,
				error: Some(error),
			};
		}
	}

	TaskResult {
		cwd: task.cwd.clone(),
		outputs,
		state: ResultState::Success,
		error: None,
	}
}

fn run_invocation(
	invocation: &Invocation,
	task: &Task,
	shell: bool,
	mode: OutputMode,
	debug_enabled: bool,
) -> InvocationExecution {
	let command = match invocation {
		Invocation::Command { raw, .. } if shell => shell_command(raw),
		Invocation::Command { argv, .. } => {
			let mut command = program_command(&argv[0]);
			command.args(&argv[1..]);
			command
		}
		Invocation::Script { script } => {
			let mut command = program_command("npm");
			command.args(["run-script", script]);
			command
		}
	};

	run_process(command, &invocation.display(), task, mode, debug_enabled)
}

/// Build a command for `program`, resolving `PATHEXT` shims on Windows.
///
/// On Windows, std only appends `.exe` when searching `PATH`, so `npm`, `pnpm`, `yarn` and other `.cmd` shims would
/// never be found. Resolving the full path first lets std apply its batch-file argument escaping.
#[cfg(windows)]
fn program_command(program: &str) -> Command {
	which::which(program).map_or_else(|_| Command::new(program), Command::new)
}

#[cfg(not(windows))]
fn program_command(program: &str) -> Command {
	Command::new(program)
}

/// Build a command that runs `raw` through the platform shell.
///
/// On Windows this mirrors Node's `shell: true`: `cmd.exe /d /s /c "<raw>"` passed verbatim, because cmd.exe does
/// not understand the MSVC quoting std applies to ordinary arguments.
#[cfg(windows)]
fn shell_command(raw: &str) -> Command {
	use std::os::windows::process::CommandExt as _;

	let shell = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
	let mut command = Command::new(shell);
	command.raw_arg(format!("/d /s /c \"{raw}\""));
	command
}

#[cfg(not(windows))]
fn shell_command(raw: &str) -> Command {
	let mut command = Command::new("sh");
	command.arg("-c").arg(raw);
	command
}

fn run_process(
	mut command: Command,
	display_command: &str,
	task: &Task,
	mode: OutputMode,
	debug_enabled: bool,
) -> InvocationExecution {
	let cwd = task.cwd.as_path();
	// Children never read our stdin: hooks like post-rewrite feed git data there, and prompts would hang.
	command
		.current_dir(cwd)
		.stdin(Stdio::null())
		.envs(task.env.iter().map(|(name, value)| (name, value)));
	if debug_enabled {
		debug!(
			command = display_command,
			cwd = %cwd.display(),
			"running invocation"
		);
	}

	match mode {
		OutputMode::Inherit => run_inherited_process(command, display_command, cwd),
		OutputMode::Capture => run_captured_process(command, display_command, cwd),
	}
}

fn run_inherited_process(mut command: Command, display_command: &str, cwd: &Path) -> InvocationExecution {
	let status = match command.stdout(Stdio::inherit()).stderr(Stdio::inherit()).status() {
		Ok(status) => status,
		Err(source) => return spawn_error(display_command, cwd, source),
	};

	let (state, exit_code) = classify_exit_status(status);
	let details = match state {
		ResultState::Success => String::new(),
		ResultState::Interrupted => NO_EXIT_CODE_STREAMED_OUTPUT.to_owned(),
		ResultState::Failed | ResultState::SpawnError => SEE_STREAMED_OUTPUT.to_owned(),
	};

	finalize_execution(
		display_command,
		cwd,
		String::new(),
		String::new(),
		state,
		exit_code,
		details,
	)
}

fn run_captured_process(mut command: Command, display_command: &str, cwd: &Path) -> InvocationExecution {
	let output = match command.output() {
		Ok(output) => output,
		Err(source) => return spawn_error(display_command, cwd, source),
	};

	let stdout = normalize_output(&output.stdout);
	let stderr = normalize_output(&output.stderr);
	let (state, exit_code) = classify_exit_status(output.status);

	let fallback = if state == ResultState::Interrupted {
		NO_EXIT_CODE_CAPTURED
	} else {
		NO_OUTPUT_CAPTURED
	};
	let details = normalize_failure_details(&stdout, &stderr, fallback);

	finalize_execution(display_command, cwd, stdout, stderr, state, exit_code, details)
}

fn spawn_error(display_command: &str, cwd: &Path, source: std::io::Error) -> InvocationExecution {
	InvocationExecution {
		output: invocation_output(
			display_command,
			String::new(),
			String::new(),
			ResultState::SpawnError,
			None,
		),
		error: Some(PullhookError::CommandIo {
			command: display_command.to_owned(),
			cwd: cwd.display().to_string(),
			source,
		}),
	}
}

fn finalize_execution(
	display_command: &str,
	cwd: &Path,
	stdout: String,
	stderr: String,
	state: ResultState,
	exit_code: Option<i32>,
	details: String,
) -> InvocationExecution {
	let output = invocation_output(display_command, stdout, stderr, state, exit_code);
	if state == ResultState::Success {
		return InvocationExecution { output, error: None };
	}

	InvocationExecution {
		output,
		error: Some(command_failed(display_command, cwd, exit_code, details)),
	}
}

fn command_failed(display_command: &str, cwd: &Path, exit_code: Option<i32>, details: String) -> PullhookError {
	PullhookError::CommandFailed {
		command: display_command.to_owned(),
		cwd: cwd.display().to_string(),
		code: exit_code,
		status: exit_code.map_or_else(
			|| "no exit code (terminated by signal)".to_owned(),
			|value| value.to_string(),
		),
		details,
	}
}

fn invocation_output(
	display_command: &str,
	stdout: String,
	stderr: String,
	state: ResultState,
	exit_code: Option<i32>,
) -> InvocationOutput {
	InvocationOutput {
		command: display_command.to_owned(),
		stdout,
		stderr,
		state,
		exit_code,
	}
}

fn classify_exit_status(status: ExitStatus) -> (ResultState, Option<i32>) {
	let code = status.code();
	if status.success() {
		return (ResultState::Success, code);
	}

	if code.is_some() {
		return (ResultState::Failed, code);
	}

	(ResultState::Interrupted, None)
}

fn normalize_output(bytes: &[u8]) -> String {
	String::from_utf8_lossy(bytes).into_owned()
}

fn normalize_failure_details(stdout: &str, stderr: &str, fallback: &str) -> String {
	if stderr.trim().is_empty() {
		if stdout.trim().is_empty() {
			fallback.to_owned()
		} else {
			stdout.trim().to_owned()
		}
	} else {
		stderr.trim().to_owned()
	}
}

#[cfg(test)]
mod tests {
	use std::fs;
	use std::path::PathBuf;

	use tempfile::tempdir;

	use super::{Invocation, ResultState, Task, parse_command, plan_task_dirs, run_task_dir};

	#[test]
	fn plan_runs_each_directory_once_in_first_match_order() {
		let root = tempdir().expect("tempdir");
		fs::create_dir_all(root.path().join("packages/a")).expect("create package dir");
		let matched = [
			PathBuf::from("package.json"),
			PathBuf::from("packages/a/package.json"),
			PathBuf::from("package-lock.json"),
			PathBuf::from("packages/a/package-lock.json"),
		];

		let plan = plan_task_dirs(root.path(), &matched, false);

		assert_eq!(
			plan.dirs,
			vec![root.path().to_path_buf(), root.path().join("packages/a")]
		);
		assert_eq!(plan.missing, Vec::<PathBuf>::new());
	}

	#[test]
	fn plan_reports_directories_removed_by_the_pull() {
		let root = tempdir().expect("tempdir");
		fs::create_dir_all(root.path().join("packages/a")).expect("create package dir");
		let matched = [
			PathBuf::from("packages/a/package-lock.json"),
			PathBuf::from("packages/b/package-lock.json"),
		];

		let plan = plan_task_dirs(root.path(), &matched, false);

		assert_eq!(plan.dirs, vec![root.path().join("packages/a")]);
		assert_eq!(plan.missing, vec![root.path().join("packages/b")]);
	}

	#[test]
	fn once_always_runs_at_repo_root() {
		let root = tempdir().expect("tempdir");
		let matched = [PathBuf::from("packages/gone/package-lock.json")];

		let plan = plan_task_dirs(root.path(), &matched, true);

		assert_eq!(plan.dirs, vec![root.path().to_path_buf()]);
		assert_eq!(plan.missing, Vec::<PathBuf>::new());
	}

	#[test]
	fn missing_program_reports_program_not_found() {
		let root = tempdir().expect("tempdir");
		let raw = "pullhook-definitely-missing-program --flag";
		let invocation = Invocation::Command {
			raw: raw.to_owned(),
			argv: parse_command(raw).expect("parse command"),
		};

		let task = Task {
			cwd: root.path().to_path_buf(),
			env: Vec::new(),
		};
		let result = run_task_dir(&task, &[invocation], false, false);

		assert_eq!(result.state, ResultState::SpawnError);
		assert_eq!(result.spawn_failure().as_deref(), Some("program not found"));
	}
}
