//! Unified non-debug output rendering and style controls.

use std::cell::Cell;
use std::env;
use std::fmt::Display;
use std::io::{self, IsTerminal};

use clap::ValueEnum;

use crate::runner::{InvocationOutput, ResultState};

/// Environment override for render mode, primarily for deterministic tests.
pub const RENDER_MODE_ENV: &str = "PULLHOOK_RENDER_MODE";

/// Non-debug render mode.
#[derive(Debug, Clone, Copy, Eq, PartialEq, ValueEnum)]
pub enum RenderMode {
	/// Respect terminal detection.
	Auto,
	/// Force ANSI styling.
	Always,
	/// Force plain output.
	Never,
}

impl RenderMode {
	pub(crate) fn effective(self) -> Self {
		env::var(RENDER_MODE_ENV)
			.ok()
			.and_then(|value| Self::from_env_value(&value))
			.unwrap_or(self)
	}

	fn from_env_value(value: &str) -> Option<Self> {
		match value.trim().to_ascii_lowercase().as_str() {
			"auto" => Some(Self::Auto),
			"always" => Some(Self::Always),
			"never" => Some(Self::Never),
			_ => None,
		}
	}

	pub(crate) fn use_style(self) -> bool {
		match self {
			Self::Auto => {
				if env::var_os("NO_COLOR").is_some() || env_var_is_zero("CLICOLOR") {
					return false;
				}
				if env_var_is_set_and_non_zero("CLICOLOR_FORCE") {
					return true;
				}
				if env::var_os("TERM").is_some_and(|value| value == "dumb") {
					return false;
				}

				io::stdout().is_terminal() || io::stderr().is_terminal()
			}
			Self::Always => true,
			Self::Never => false,
		}
	}

	fn use_compact_layout(self) -> bool {
		match self {
			Self::Auto => io::stdout().is_terminal(),
			Self::Always => true,
			Self::Never => false,
		}
	}
}

fn env_var_is_zero(name: &str) -> bool {
	env::var_os(name).is_some_and(|value| value.to_string_lossy() == "0")
}

fn env_var_is_set_and_non_zero(name: &str) -> bool {
	env::var_os(name).is_some_and(|value| value.to_string_lossy() != "0")
}

/// Deterministic summary payload for the final stage.
#[derive(Debug, Clone, Copy)]
pub struct Summary {
	/// Number of matched changed files.
	pub matched_files: usize,
	/// Number of task directories considered.
	pub task_dirs: usize,
	/// Number of task directories that passed.
	pub passed: usize,
	/// Number of task directories that failed (including spawn failures).
	pub failed: usize,
	/// Number of task directories interrupted without an exit code.
	pub interrupted: usize,
	/// Number of matched directories skipped because the pull removed them.
	pub skipped: usize,
}

/// Deterministic dry-run summary payload for the final stage.
#[derive(Debug, Clone, Copy)]
pub struct DryRunSummary {
	/// Number of matched changed files.
	pub matched_files: usize,
	/// Number of task directories considered.
	pub task_dirs: usize,
	/// Number of commands that would run.
	pub planned_commands: usize,
}

/// Deterministic non-success task report payload.
#[derive(Debug, Clone, Copy)]
pub struct NonSuccessReport<'a> {
	/// Task directory relative to repository root.
	pub relative_cwd: &'a str,
	/// Failed or interrupted command text.
	pub command: &'a str,
	/// Final task outcome.
	pub outcome: ResultState,
	/// Exit code when available.
	pub exit_code: Option<i32>,
	/// Why the command failed to start, for spawn errors.
	pub reason: Option<&'a str>,
}

/// Display payload for one task block.
#[derive(Debug, Clone, Copy)]
pub struct TaskBlock<'a> {
	/// Task directory relative to repository root.
	pub relative_cwd: &'a str,
	/// Commands executed in this task directory, in invocation order.
	pub commands: &'a [InvocationOutput],
	/// Final task status.
	pub outcome: ResultState,
}

/// Unified renderer.
#[derive(Debug, Clone)]
pub struct Renderer {
	tokens: StyleTokens,
	section_started: Cell<bool>,
	compact: bool,
}

impl Renderer {
	/// Construct a renderer for the configured mode.
	#[must_use]
	pub fn new(requested_mode: RenderMode) -> Self {
		let effective_mode = requested_mode.effective();
		let styled = effective_mode.use_style();
		let compact = effective_mode.use_compact_layout();
		let tokens = if styled {
			StyleTokens::styled()
		} else {
			StyleTokens::plain()
		};

		Self {
			tokens,
			section_started: Cell::new(false),
			compact,
		}
	}

	/// Render the prepare stage.
	pub fn render_prepare_stage(&self, pattern: &str) {
		if self.compact {
			let _ = pattern;
			outln!(
				"{}{}{} {}pullhook{} ready",
				self.tokens.success_prefix,
				self.tokens.success_symbol,
				self.tokens.success_suffix,
				self.tokens.bold_prefix,
				self.tokens.bold_suffix
			);
			return;
		}

		self.start_section("Prepare");
		self.print_key_value("pattern", pattern);
	}

	/// Render changed-file discovery counters.
	pub fn render_discovery_stage(&self, changed_files: usize, matched_files: usize) {
		if self.compact {
			if matched_files > 0 {
				outln!(
					"  {}{}{} Found {}{}{} relevant change(s) {}(changed: {}, matched: {}){}",
					self.tokens.info_prefix,
					self.tokens.info_symbol,
					self.tokens.info_suffix,
					self.tokens.bold_prefix,
					matched_files,
					self.tokens.bold_suffix,
					self.tokens.dim_prefix,
					changed_files,
					matched_files,
					self.tokens.dim_suffix
				);
			}
			return;
		}

		self.start_section("Discovery");
		self.print_key_value("changed", changed_files);
		self.print_key_value("matched", matched_files);
	}

	/// Render an optional user message stage.
	pub fn render_message_stage(&self, message: &str) {
		if self.compact {
			outln!(
				"  {}{}{} {}{}{}",
				self.tokens.info_prefix,
				self.tokens.info_symbol,
				self.tokens.info_suffix,
				self.tokens.info_prefix,
				message,
				self.tokens.info_suffix
			);
			return;
		}

		self.start_section("Message");
		self.print_key_value("message", message);
	}

	/// Render no-match completion stage.
	pub fn render_no_match_stage(&self, pattern: &str, changed_files: usize, matched_files: usize) {
		if self.compact {
			outln!(
				"  {}{}{} No relevant changes for {}{}{} {}(changed: {}, matched: {}){}",
				self.tokens.info_prefix,
				self.tokens.info_symbol,
				self.tokens.info_suffix,
				self.tokens.bold_prefix,
				pattern,
				self.tokens.bold_suffix,
				self.tokens.dim_prefix,
				changed_files,
				matched_files,
				self.tokens.dim_suffix
			);
			return;
		}

		self.start_section("Result");
		outln!("{} no matching files found", self.tokens.warn_badge);
	}

	/// Render the single line `--hook` prints when the hook brought in no commits.
	pub fn render_hook_skip(&self, reason: &str) {
		if self.compact {
			outln!(
				"{}{}{} Nothing pulled {}({reason}){}",
				self.tokens.info_prefix,
				self.tokens.info_symbol,
				self.tokens.info_suffix,
				self.tokens.dim_prefix,
				self.tokens.dim_suffix
			);
			return;
		}

		outln!("{} nothing pulled: {reason}", self.tokens.success_badge);
	}

	/// Render the dry-run stage header.
	pub fn render_dry_run_stage(&self) {
		if self.compact {
			outln!(
				"  {}{}{} Dry run mode",
				self.tokens.warn_prefix,
				self.tokens.warn_symbol,
				self.tokens.warn_suffix
			);
			return;
		}

		self.start_section("Dry Run");
	}

	/// Render one dry-run command block.
	pub fn render_dry_run_block(&self, relative_cwd: &str, command: &str) {
		if self.compact {
			outln!(
				"  {}{}{} {}{}{}",
				self.tokens.info_prefix,
				self.tokens.info_symbol,
				self.tokens.info_suffix,
				self.tokens.bold_prefix,
				relative_cwd,
				self.tokens.bold_suffix
			);
			outln!("    {}{}{}", self.tokens.dim_prefix, command, self.tokens.dim_suffix);
			return;
		}

		self.print_directory(relative_cwd);
		self.print_command(command);
		outln!("{} planned only", self.tokens.warn_badge);
	}

	/// Render task stage header.
	pub fn render_task_stage(&self) {
		if self.compact {
			return;
		}

		self.start_section("Tasks");
	}

	/// Render one task block.
	pub fn render_task_block(&self, block: TaskBlock<'_>) {
		if self.compact {
			let (prefix, symbol, suffix) = self.outcome_symbol(block.outcome);

			outln!(
				"  {prefix}{symbol}{suffix} {}{}{}",
				self.tokens.bold_prefix,
				block.relative_cwd,
				self.tokens.bold_suffix
			);

			for command in block.commands {
				outln!(
					"    {}{}{}",
					self.tokens.dim_prefix,
					command.command,
					self.tokens.dim_suffix
				);
				Self::print_indented_stdout(&command.stdout);
				Self::print_indented_stderr(&command.stderr);
			}

			return;
		}

		self.print_directory(block.relative_cwd);

		for command in block.commands {
			self.print_command(&command.command);

			if !command.stdout.is_empty() {
				out!("{}", command.stdout);
			}
			if !command.stderr.is_empty() {
				err!("{}", command.stderr);
			}
		}

		self.print_outcome_badge(block.outcome);
	}

	/// Render the header of a task whose output streams live.
	pub fn render_stream_task_start(&self, relative_cwd: &str) {
		if self.compact {
			outln!(
				"  {}{}{} {}{}{}",
				self.tokens.info_prefix,
				self.tokens.info_symbol,
				self.tokens.info_suffix,
				self.tokens.bold_prefix,
				relative_cwd,
				self.tokens.bold_suffix
			);
			return;
		}

		self.print_directory(relative_cwd);
	}

	/// Render the command label of a streamed invocation, before it starts.
	pub fn render_stream_command(&self, command: &str) {
		if self.compact {
			outln!("    {}{}{}", self.tokens.dim_prefix, command, self.tokens.dim_suffix);
			return;
		}

		self.print_command(command);
	}

	/// Render the final status of a streamed task.
	pub fn render_stream_task_outcome(&self, relative_cwd: &str, outcome: ResultState) {
		if self.compact {
			let (prefix, symbol, suffix) = self.outcome_symbol(outcome);
			outln!(
				"  {prefix}{symbol}{suffix} {}{}{}",
				self.tokens.bold_prefix,
				relative_cwd,
				self.tokens.bold_suffix
			);
			return;
		}

		self.print_outcome_badge(outcome);
	}

	/// Render matched directories that were skipped because the pull deleted them.
	pub fn render_missing_dirs(&self, relative_dirs: &[String]) {
		for relative_dir in relative_dirs {
			if self.compact {
				outln!(
					"  {}{}{} Skipped {}{}{} {}(directory no longer exists){}",
					self.tokens.warn_prefix,
					self.tokens.warn_symbol,
					self.tokens.warn_suffix,
					self.tokens.bold_prefix,
					relative_dir,
					self.tokens.bold_suffix,
					self.tokens.dim_prefix,
					self.tokens.dim_suffix
				);
			} else {
				outln!(
					"{} skipped {relative_dir}: directory no longer exists",
					self.tokens.warn_badge
				);
			}
		}
	}

	const fn outcome_symbol(&self, outcome: ResultState) -> (&'static str, &'static str, &'static str) {
		match outcome {
			ResultState::Success => (
				self.tokens.success_prefix,
				self.tokens.success_symbol,
				self.tokens.success_suffix,
			),
			ResultState::Failed | ResultState::SpawnError => (
				self.tokens.error_prefix,
				self.tokens.error_symbol,
				self.tokens.error_suffix,
			),
			ResultState::Interrupted => (
				self.tokens.warn_prefix,
				self.tokens.warn_symbol,
				self.tokens.warn_suffix,
			),
		}
	}

	fn print_outcome_badge(&self, outcome: ResultState) {
		let (badge, status) = match outcome {
			ResultState::Success => (self.tokens.success_badge, "success"),
			ResultState::Failed => (self.tokens.error_badge, "failed"),
			ResultState::Interrupted => (self.tokens.warn_badge, "interrupted"),
			ResultState::SpawnError => (self.tokens.error_badge, "spawn_error"),
		};
		outln!("{badge} {status}");
	}

	/// Render final summary stage.
	pub fn render_summary_stage(&self, summary: Summary) {
		if self.compact {
			if summary.task_dirs == 0 {
				return;
			}

			outln!();
			if summary.failed == 0 && summary.interrupted == 0 {
				outln!(
					"  {}{}{} {}{}{} task(s) completed successfully",
					self.tokens.success_prefix,
					self.tokens.success_symbol,
					self.tokens.success_suffix,
					self.tokens.success_prefix,
					summary.passed,
					self.tokens.success_suffix
				);
			} else if summary.failed == 0 {
				outln!(
					"  {}{}{} {}{}{} task(s) interrupted",
					self.tokens.warn_prefix,
					self.tokens.warn_symbol,
					self.tokens.warn_suffix,
					self.tokens.warn_prefix,
					summary.interrupted,
					self.tokens.warn_suffix
				);
			} else {
				outln!(
					"  {}{}{} {}{}{} task(s) failed, {} interrupted",
					self.tokens.error_prefix,
					self.tokens.error_symbol,
					self.tokens.error_suffix,
					self.tokens.error_prefix,
					summary.failed,
					self.tokens.error_suffix,
					summary.interrupted
				);
			}
			return;
		}

		self.start_section("Summary");
		self.print_key_value("matched files", summary.matched_files);
		self.print_key_value("task dirs", summary.task_dirs);
		self.print_key_value("passed", summary.passed);
		self.print_key_value("failed", summary.failed);
		self.print_key_value("interrupted", summary.interrupted);
		if summary.skipped > 0 {
			self.print_key_value("skipped", summary.skipped);
		}

		if summary.failed == 0 && summary.interrupted == 0 {
			outln!("{} all tasks passed", self.tokens.success_badge);
		} else if summary.failed > 0 && summary.interrupted == 0 {
			outln!("{} {} task(s) failed", self.tokens.error_badge, summary.failed);
		} else if summary.failed == 0 {
			outln!("{} {} task(s) interrupted", self.tokens.warn_badge, summary.interrupted);
		} else {
			outln!(
				"{} {} task(s) failed, {} interrupted",
				self.tokens.error_badge,
				summary.failed,
				summary.interrupted
			);
		}
	}

	/// Render final dry-run summary stage.
	pub fn render_dry_run_summary_stage(&self, summary: DryRunSummary) {
		if self.compact {
			outln!(
				"\n  {}{}{} {}{}{} planned command(s) across {} task(s)",
				self.tokens.warn_prefix,
				self.tokens.warn_symbol,
				self.tokens.warn_suffix,
				self.tokens.warn_prefix,
				summary.planned_commands,
				self.tokens.warn_suffix,
				summary.task_dirs
			);
			return;
		}

		self.start_section("Summary");
		self.print_key_value("matched files", summary.matched_files);
		self.print_key_value("task dirs", summary.task_dirs);
		self.print_key_value("planned commands", summary.planned_commands);
		self.print_key_value("executed commands", 0);
		outln!(
			"{} dry run only: {} command(s) planned, 0 executed",
			self.tokens.warn_badge,
			summary.planned_commands
		);
	}

	/// Render deterministic non-success details for one task.
	pub fn render_non_success_report(&self, report: NonSuccessReport<'_>) {
		let (badge, headline, status) = match report.outcome {
			ResultState::Success => return,
			ResultState::Failed => (
				self.tokens.error_badge,
				"task failed",
				report.exit_code.map_or_else(
					|| "exit code unavailable".to_owned(),
					|code| format!("exit code {code}"),
				),
			),
			ResultState::Interrupted => (
				self.tokens.warn_badge,
				"task interrupted",
				"signal termination (no exit code)".to_owned(),
			),
			ResultState::SpawnError => (
				self.tokens.error_badge,
				"task failed to start",
				report
					.reason
					.map_or_else(|| "spawn error".to_owned(), |reason| format!("spawn error: {reason}")),
			),
		};

		if self.compact {
			errln!(
				"  {}{}{} {headline}",
				self.tokens.error_prefix,
				self.tokens.error_symbol,
				self.tokens.error_suffix
			);
			errln!(
				"    {}cwd:{} {}",
				self.tokens.dim_prefix,
				self.tokens.dim_suffix,
				report.relative_cwd
			);
			errln!(
				"    {}command:{} {}",
				self.tokens.dim_prefix,
				self.tokens.dim_suffix,
				report.command
			);
			errln!(
				"    {}status:{} {status}",
				self.tokens.dim_prefix,
				self.tokens.dim_suffix
			);
			return;
		}

		errln!("{badge} {headline}");
		errln!(
			"{}cwd{}: {}",
			self.tokens.label_prefix,
			self.tokens.label_suffix,
			report.relative_cwd
		);
		errln!(
			"{}command{}: {}",
			self.tokens.label_prefix,
			self.tokens.label_suffix,
			report.command
		);
		errln!(
			"{}status{}: {status}",
			self.tokens.label_prefix,
			self.tokens.label_suffix
		);
	}

	fn start_section(&self, title: &str) {
		if self.section_started.replace(true) {
			outln!();
		}
		outln!("{}{}{}", self.tokens.heading_prefix, title, self.tokens.heading_suffix);
	}

	fn print_key_value(&self, label: &str, value: impl Display) {
		outln!(
			"{}{}{}: {value}",
			self.tokens.label_prefix,
			label,
			self.tokens.label_suffix
		);
	}

	fn print_directory(&self, relative_cwd: &str) {
		outln!(
			"{}directory{}: {relative_cwd}",
			self.tokens.dir_label_prefix,
			self.tokens.dir_label_suffix
		);
	}

	fn print_command(&self, command: &str) {
		outln!(
			"{}command{}: {command}",
			self.tokens.cmd_label_prefix,
			self.tokens.cmd_label_suffix
		);
	}

	fn print_indented_stdout(text: &str) {
		for line in text.lines() {
			outln!("    │ {line}");
		}
	}

	fn print_indented_stderr(text: &str) {
		for line in text.lines() {
			errln!("    │ {line}");
		}
	}
}

#[derive(Debug, Clone, Copy)]
struct StyleTokens {
	heading_prefix: &'static str,
	heading_suffix: &'static str,
	label_prefix: &'static str,
	label_suffix: &'static str,
	dir_label_prefix: &'static str,
	dir_label_suffix: &'static str,
	cmd_label_prefix: &'static str,
	cmd_label_suffix: &'static str,
	success_badge: &'static str,
	warn_badge: &'static str,
	error_badge: &'static str,
	success_symbol: &'static str,
	warn_symbol: &'static str,
	error_symbol: &'static str,
	info_symbol: &'static str,
	bold_prefix: &'static str,
	bold_suffix: &'static str,
	dim_prefix: &'static str,
	dim_suffix: &'static str,
	success_prefix: &'static str,
	success_suffix: &'static str,
	warn_prefix: &'static str,
	warn_suffix: &'static str,
	error_prefix: &'static str,
	error_suffix: &'static str,
	info_prefix: &'static str,
	info_suffix: &'static str,
}

impl StyleTokens {
	const fn plain() -> Self {
		Self {
			heading_prefix: "",
			heading_suffix: "",
			label_prefix: "",
			label_suffix: "",
			dir_label_prefix: "",
			dir_label_suffix: "",
			cmd_label_prefix: "",
			cmd_label_suffix: "",
			success_badge: "[ok]",
			warn_badge: "[warn]",
			error_badge: "[error]",
			success_symbol: "[ok]",
			warn_symbol: "[warn]",
			error_symbol: "[error]",
			info_symbol: ">",
			bold_prefix: "",
			bold_suffix: "",
			dim_prefix: "",
			dim_suffix: "",
			success_prefix: "",
			success_suffix: "",
			warn_prefix: "",
			warn_suffix: "",
			error_prefix: "",
			error_suffix: "",
			info_prefix: "",
			info_suffix: "",
		}
	}

	const fn styled() -> Self {
		Self {
			heading_prefix: "\x1b[1;36m",
			heading_suffix: "\x1b[0m",
			label_prefix: "\x1b[1m",
			label_suffix: "\x1b[0m",
			dir_label_prefix: "\x1b[1;35m",
			dir_label_suffix: "\x1b[0m",
			cmd_label_prefix: "\x1b[1;34m",
			cmd_label_suffix: "\x1b[0m",
			success_badge: "\x1b[1;32m[ok]\x1b[0m",
			warn_badge: "\x1b[1;33m[warn]\x1b[0m",
			error_badge: "\x1b[1;31m[error]\x1b[0m",
			success_symbol: "✔",
			warn_symbol: "⚠",
			error_symbol: "✖",
			info_symbol: "›",
			bold_prefix: "\x1b[1m",
			bold_suffix: "\x1b[0m",
			dim_prefix: "\x1b[2m",
			dim_suffix: "\x1b[0m",
			success_prefix: "\x1b[1;32m",
			success_suffix: "\x1b[0m",
			warn_prefix: "\x1b[1;33m",
			warn_suffix: "\x1b[0m",
			error_prefix: "\x1b[1;31m",
			error_suffix: "\x1b[0m",
			info_prefix: "\x1b[1;36m",
			info_suffix: "\x1b[0m",
		}
	}
}
