//! Domain errors for pullhook.
//!
//! Variants that wrap a `#[source]` keep it out of their own message: `{error:#}` and JSON `details` walk the
//! source chain, so repeating it in the message printed every cause twice.

use std::error::Error as StdError;

use thiserror::Error;

/// Error type used by internal modules.
#[derive(Debug, Error)]
pub enum PullhookError {
	/// Git repository could not be opened or discovered.
	#[error("failed to open git repository in `{path}`")]
	GitOpen {
		/// Path used to discover the repository.
		path: String,
		/// Underlying git error.
		#[source]
		source: Box<dyn StdError + Send + Sync>,
	},

	/// The repository has no working tree.
	#[error("bare repositories are not supported: `{path}`")]
	BareRepository {
		/// Path of the bare repository.
		path: String,
	},

	/// Git revision could not be resolved.
	#[error("failed to resolve git revision `{revision}`")]
	GitRevision {
		/// Revision specification that failed.
		revision: String,
		/// Underlying git error.
		#[source]
		source: Box<dyn StdError + Send + Sync>,
	},

	/// Explicit base revision was not found.
	#[error("base revision `{revision}` could not be resolved")]
	BaseRevisionNotFound {
		/// Revision specification that failed.
		revision: String,
	},

	/// Git diff computation failed.
	#[error("failed to diff `{base}` against `HEAD`")]
	GitDiff {
		/// Base revision used for the diff.
		base: String,
		/// Underlying git error.
		#[source]
		source: Box<dyn StdError + Send + Sync>,
	},

	/// No usable diff base could be resolved automatically.
	#[error("unable to resolve diff base; use --base <rev> to override")]
	DiffBaseUnavailable,

	/// Package manager detection failed while resolving install behavior.
	#[error("{context}")]
	PackageManagerDetection {
		/// Human-friendly command context.
		context: String,
		/// Underlying package manager detection error.
		#[source]
		source: Box<Self>,
	},

	/// Glob pattern parsing or compilation error.
	#[error("invalid pattern `{pattern}`: {reason}")]
	Pattern {
		/// Pattern passed by the user.
		pattern: String,
		/// Human-friendly failure reason.
		reason: String,
	},

	/// Package manager detection found conflicting lock files.
	#[error("multiple package managers detected: {found:?}")]
	AmbiguousPackageManagers {
		/// Detected package manager names.
		found: Vec<&'static str>,
	},

	/// No package manager files were detected.
	#[error("no supported package manager files found in `{root}`")]
	PackageManagerNotFound {
		/// Repo root used for detection.
		root: String,
	},

	/// Command string could not be parsed into argv.
	#[error("invalid command `{command}`: {reason}")]
	CommandParse {
		/// Command string provided by the user.
		command: String,
		/// Parse failure reason.
		reason: String,
	},

	/// Config file could not be parsed.
	#[error("failed to parse config `{path}`: {reason}")]
	ConfigParse {
		/// Config path.
		path: String,
		/// Parse failure reason.
		reason: String,
	},

	/// Config file path does not use a supported format.
	#[error("{reason}")]
	ConfigFormat {
		/// Config path.
		path: String,
		/// Unsupported or missing extension.
		extension: Option<String>,
		/// Human-friendly failure reason.
		reason: String,
	},

	/// No config file was found in the repository.
	#[error("no pullhook config found; run `pullhook init` to create {default_config}")]
	ConfigMissing {
		/// Repository root searched for config files.
		repo_root: String,
		/// Default config file name suggested to the user.
		default_config: &'static str,
	},

	/// Config validation failed.
	#[error("invalid config `{path}`:\n{details}")]
	ConfigValidation {
		/// Config path.
		path: String,
		/// Validation details.
		details: String,
	},

	/// Command failed to start.
	#[error("failed to execute `{command}` in `{cwd}`")]
	CommandIo {
		/// Command string executed.
		command: String,
		/// Current working directory.
		cwd: String,
		/// Underlying IO error.
		#[source]
		source: std::io::Error,
	},

	/// The changed-file lists handed to commands could not be written.
	#[error("failed to write the changed-file lists for commands")]
	CommandEnv {
		/// Underlying IO error.
		#[source]
		source: std::io::Error,
	},

	/// Command exited with non-zero status.
	#[error("command failed: `{command}` in `{cwd}` exited with {status}\n{details}")]
	CommandFailed {
		/// Command string executed.
		command: String,
		/// Current working directory.
		cwd: String,
		/// Exit code when available. `None` means no exit code was provided (e.g. signal termination).
		code: Option<i32>,
		/// Human-readable exit status string.
		status: String,
		/// Captured stderr or failure details.
		details: String,
	},

	/// Generic domain message.
	#[error("{0}")]
	Message(String),
}

/// Render an error and its source chain on one line: `outer: cause: root cause`.
///
/// Use this wherever a `PullhookError` is shown without going through anyhow's `{:#}`, so wrapped causes such as
/// the IO error behind [`PullhookError::CommandIo`] are not lost.
#[must_use]
pub fn chain_message(error: &(dyn StdError + 'static)) -> String {
	let mut message = error.to_string();
	let mut source = error.source();
	while let Some(cause) = source {
		message.push_str(": ");
		message.push_str(&cause.to_string());
		source = cause.source();
	}
	message
}

#[cfg(test)]
mod tests {
	use super::{PullhookError, chain_message};

	#[test]
	fn chained_errors_mention_each_cause_once() {
		let error = PullhookError::PackageManagerDetection {
			context: "failed to detect package manager for --install".to_owned(),
			source: Box::new(PullhookError::AmbiguousPackageManagers {
				found: vec!["npm", "yarn"],
			}),
		};

		let message = chain_message(&error);

		assert_eq!(
			message,
			"failed to detect package manager for --install: multiple package managers detected: [\"npm\", \"yarn\"]"
		);
	}
}
