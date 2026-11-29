//! What changed, handed to every command as `PULLHOOK_*` environment variables.
//!
//! File lists go through files, not the variables themselves: one variable is capped at 128 KiB on Linux and
//! 32,767 characters on Windows, which a large pull would exceed.

use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use tempfile::TempDir;

use crate::error::PullhookError;

/// Repository root.
pub const ROOT: &str = "PULLHOOK_ROOT";
/// Diff base commit; unset when the changed files did not come from git.
pub const BASE: &str = "PULLHOOK_BASE";
/// HEAD commit; unset when the changed files did not come from git.
pub const HEAD: &str = "PULLHOOK_HEAD";
/// File listing every changed path.
pub const CHANGED_FILE_LIST: &str = "PULLHOOK_CHANGED_FILE_LIST";
/// File listing the changed paths that made this task run.
pub const MATCHED_FILE_LIST: &str = "PULLHOOK_MATCHED_FILE_LIST";

/// Environment variables for one task.
pub type TaskEnv = Vec<(&'static str, OsString)>;

/// Base and HEAD commit ids, when the changed files came from a git diff.
#[derive(Debug, Clone)]
pub struct Revisions {
	/// Diff base commit id.
	pub base: String,
	/// HEAD commit id.
	pub head: String,
}

/// Owns the file lists for one pullhook run; they are deleted when this is dropped, so keep it alive until every
/// command has exited.
#[derive(Debug)]
pub struct CommandEnv {
	shared: TaskEnv,
	dir: TempDir,
	next_list: AtomicUsize,
}

impl CommandEnv {
	/// Write the changed-file list and collect the variables every task shares.
	pub fn new(
		repo_root: &Path,
		revisions: Option<&Revisions>,
		changed_files: &[PathBuf],
	) -> Result<Self, PullhookError> {
		let dir = tempfile::Builder::new()
			.prefix("pullhook-")
			.tempdir()
			.map_err(list_error)?;
		let changed_list = dir.path().join("changed-files.txt");
		write_list(&changed_list, changed_files)?;

		let mut shared: TaskEnv = vec![
			(ROOT, repo_root.as_os_str().to_owned()),
			(CHANGED_FILE_LIST, changed_list.into_os_string()),
		];
		if let Some(revisions) = revisions {
			shared.push((BASE, revisions.base.clone().into()));
			shared.push((HEAD, revisions.head.clone().into()));
		}

		Ok(Self {
			shared,
			dir,
			next_list: AtomicUsize::new(0),
		})
	}

	/// Variables for a task that runs because of `matched_files`.
	pub fn task<'a>(&self, matched_files: impl IntoIterator<Item = &'a PathBuf>) -> Result<TaskEnv, PullhookError> {
		let index = self.next_list.fetch_add(1, Ordering::Relaxed);
		let matched_list = self.dir.path().join(format!("matched-files-{index}.txt"));
		write_list(&matched_list, matched_files)?;

		let mut env = self.shared.clone();
		env.push((MATCHED_FILE_LIST, matched_list.into_os_string()));
		Ok(env)
	}
}

/// One repository-relative path per line, as git reports it (`/` separators).
fn write_list<'a>(path: &Path, files: impl IntoIterator<Item = &'a PathBuf>) -> Result<(), PullhookError> {
	let mut contents = Vec::new();
	for file in files {
		writeln!(contents, "{}", file.to_string_lossy()).map_err(list_error)?;
	}
	fs::write(path, contents).map_err(list_error)
}

const fn list_error(source: std::io::Error) -> PullhookError {
	PullhookError::CommandEnv { source }
}

#[cfg(test)]
mod tests {
	use std::fs;
	use std::path::{Path, PathBuf};

	use super::{BASE, CHANGED_FILE_LIST, CommandEnv, HEAD, MATCHED_FILE_LIST, ROOT, Revisions, TaskEnv};

	fn value<'a>(env: &'a TaskEnv, name: &str) -> Option<&'a std::ffi::OsStr> {
		env.iter()
			.find(|(key, _)| *key == name)
			.map(|(_, value)| value.as_os_str())
	}

	fn list(env: &TaskEnv, name: &str) -> String {
		fs::read_to_string(value(env, name).expect("list variable is set")).expect("read list")
	}

	#[test]
	fn tasks_share_the_changed_list_and_get_their_own_matched_list() {
		let changed = [PathBuf::from("a/package.json"), PathBuf::from("b/package.json")];
		let revisions = Revisions {
			base: "1111".to_owned(),
			head: "2222".to_owned(),
		};
		let env = CommandEnv::new(Path::new("/repo"), Some(&revisions), &changed).expect("command env");

		let first = env.task([&changed[0]]).expect("first task");
		let second = env.task([&changed[1]]).expect("second task");

		assert_eq!(value(&first, ROOT), Some(Path::new("/repo").as_os_str()));
		assert_eq!(value(&first, BASE).and_then(|base| base.to_str()), Some("1111"));
		assert_eq!(value(&first, HEAD).and_then(|head| head.to_str()), Some("2222"));
		assert_eq!(list(&first, CHANGED_FILE_LIST), "a/package.json\nb/package.json\n");
		assert_eq!(list(&first, MATCHED_FILE_LIST), "a/package.json\n");
		assert_eq!(list(&second, MATCHED_FILE_LIST), "b/package.json\n");
	}

	#[test]
	fn revisions_are_unset_without_a_git_diff() {
		let env = CommandEnv::new(Path::new("/repo"), None, &[]).expect("command env");

		let task = env.task([]).expect("task");

		assert_eq!(value(&task, BASE), None);
		assert_eq!(value(&task, HEAD), None);
		assert_eq!(list(&task, CHANGED_FILE_LIST), "");
	}

	#[test]
	fn lists_are_removed_with_the_env() {
		let env = CommandEnv::new(Path::new("/repo"), None, &[PathBuf::from("a")]).expect("command env");
		let changed = PathBuf::from(value(&env.shared, CHANGED_FILE_LIST).expect("changed list"));

		drop(env);

		assert!(!changed.exists());
	}
}
