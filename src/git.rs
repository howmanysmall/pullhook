//! Git operations used by pullhook.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use gix::bstr::{BStr, ByteSlice as _};
use tracing::debug;

use crate::error::PullhookError;

/// Native git repository handle.
#[derive(Debug, Clone)]
pub struct GitRepo {
	repo: gix::ThreadSafeRepository,
	root: PathBuf,
}

/// Files changed between a diff base and HEAD.
#[derive(Debug, Clone)]
pub struct Changes {
	/// The base as named: the explicit `--base` or the implicit candidate that won (`HEAD@{1}`, `ORIG_HEAD`, …).
	pub base: String,
	/// Object id the base resolved to, as hex. Stable even after later commands move HEAD.
	pub base_id: String,
	/// HEAD's commit id, as hex.
	pub head_id: String,
	/// Changed paths relative to the repository root, in diff order. Renames report the new path.
	pub files: Vec<PathBuf>,
}

/// The newest HEAD reflog entry: the operation that last moved HEAD, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflogEntry {
	/// What moved HEAD: `pull: Fast-forward`, `rebase (finish): …`, `commit (amend): …`.
	pub message: String,
	/// When, in seconds since the Unix epoch.
	pub seconds: i64,
}

#[derive(Debug)]
struct ResolvedBase<'repo> {
	name: String,
	id: gix::ObjectId,
	tree: gix::Tree<'repo>,
}

impl GitRepo {
	/// Discover a repository from the current working directory while honoring git env overrides.
	pub fn discover(current_dir: &Path, debug_enabled: bool) -> Result<Self, PullhookError> {
		let repo = gix::ThreadSafeRepository::discover_with_environment_overrides(current_dir).map_err(|source| {
			PullhookError::GitOpen {
				path: current_dir.display().to_string(),
				source: Box::new(source),
			}
		})?;
		let local = repo.to_thread_local();
		let root = local
			.workdir()
			.map(Path::to_path_buf)
			.ok_or_else(|| PullhookError::BareRepository {
				path: repo.path().display().to_string(),
			})?;

		if debug_enabled {
			if root == current_dir {
				debug!(cwd = %root.display(), "using current working directory as repository root");
			} else {
				debug!(
					cwd = %current_dir.display(),
					repo_root = %root.display(),
					"resolved repository root from current working directory"
				);
			}
		}

		Ok(Self { repo, root })
	}

	/// Repository root containing checked-out files.
	#[must_use]
	pub fn root(&self) -> &Path {
		&self.root
	}

	/// Resolve the diff base (`explicit`, or the implicit candidates) and list the files changed since it.
	pub fn changes(&self, explicit: Option<&str>, debug_enabled: bool) -> Result<Changes, PullhookError> {
		let repo = self.repo.to_thread_local();
		let base = resolve_base(&repo, explicit, debug_enabled)?;
		let head_id = repo.head_id().map_err(|source| PullhookError::GitDiff {
			base: base.name.clone(),
			source: Box::new(source),
		})?;
		let files: Vec<PathBuf> = diff_changes(&repo, &base)?
			.into_iter()
			.map(|change| relative_path_from_bstr(change.location()))
			.collect();

		if debug_enabled {
			for path in &files {
				debug!(changed = %path.display(), "changed file");
			}
		}

		Ok(Changes {
			base_id: base.id.to_string(),
			base: base.name,
			head_id: head_id.to_string(),
			files,
		})
	}

	/// When git last wrote `SQUASH_MSG`, in seconds since the Unix epoch. `git merge --squash` writes it, and the next
	/// commit or `git reset` removes it, so an abandoned squash merge can leave a stale one behind.
	#[must_use]
	pub fn squash_message_written_at(&self) -> Option<i64> {
		let modified = std::fs::metadata(self.repo.path().join("SQUASH_MSG"))
			.ok()?
			.modified()
			.ok()?;
		i64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()
	}

	/// The newest HEAD reflog entry, or `None` without a readable reflog.
	#[must_use]
	pub fn newest_head_reflog_entry(&self) -> Option<ReflogEntry> {
		newest_head_reflog_entry(&self.repo.to_thread_local())
	}
}

/// Whether a HEAD reflog message finishes a rebase (`rebase (finish): …`, `pull --rebase (finish): …`).
#[must_use]
pub fn is_rebase_finish(reflog_message: &str) -> bool {
	reflog_message.contains("(finish)")
}

/// Implicit diff bases, most specific first.
///
/// `HEAD@{1}` is HEAD before the last update (merge or fast-forward pull, branch switch). After a rebase the HEAD
/// reflog ends with `… (finish)` / `… (pick)` entries that both point at the new HEAD, so right after a rebase a
/// candidate equal to HEAD is skipped and `ORIG_HEAD` (the pre-rebase tip) wins. Other moves that keep the commit
/// (`checkout -b`, `reset --hard HEAD`, `stash`) keep `HEAD@{1}` and its empty diff; falling back to a stale
/// `ORIG_HEAD` there would re-run commands for an old pull. `HEAD~1` covers fresh or shallow clones.
const IMPLICIT_BASE_CANDIDATES: [&str; 3] = ["HEAD@{1}", "ORIG_HEAD", "HEAD~1"];

fn resolve_base<'repo>(
	repo: &'repo gix::Repository,
	explicit: Option<&str>,
	debug_enabled: bool,
) -> Result<ResolvedBase<'repo>, PullhookError> {
	if let Some(base) = explicit {
		let (id, tree) = try_resolve_tree(repo, base)?.ok_or_else(|| PullhookError::BaseRevisionNotFound {
			revision: base.to_owned(),
		})?;

		if debug_enabled {
			debug!(%base, "using explicit base revision");
		}
		// An annotated tag names a tag object; report the commit it points at.
		let commit_id = repo
			.rev_parse_single(format!("{base}^{{commit}}").as_str())
			.map_or(id, gix::Id::detach);
		return Ok(ResolvedBase {
			name: base.to_owned(),
			id: commit_id,
			tree,
		});
	}

	let head_id = repo.head_id().ok().map(gix::Id::detach);
	let just_rebased = newest_head_reflog_entry(repo).is_some_and(|entry| is_rebase_finish(&entry.message));
	for candidate in IMPLICIT_BASE_CANDIDATES {
		let (id, tree) = match try_resolve_tree(repo, candidate) {
			Ok(Some(resolved)) => resolved,
			Ok(None) => continue,
			Err(error) => {
				if debug_enabled {
					debug!(base = candidate, %error, "skipping unreadable diff base");
				}
				continue;
			}
		};

		if just_rebased && head_id == Some(id) {
			if debug_enabled {
				debug!(base = candidate, "skipping diff base that equals HEAD after a rebase");
			}
			continue;
		}

		if debug_enabled {
			debug!(base = candidate, "selected diff base");
		}
		return Ok(ResolvedBase {
			name: candidate.to_owned(),
			id,
			tree,
		});
	}

	Err(PullhookError::DiffBaseUnavailable)
}

fn newest_head_reflog_entry(repo: &gix::Repository) -> Option<ReflogEntry> {
	let head = repo.find_reference("HEAD").ok()?;
	let mut log = head.log_iter();
	let mut newest_first = log.rev().ok()??;
	let line = newest_first.next()?.ok()?;
	Some(ReflogEntry {
		message: line.message.to_str_lossy().into_owned(),
		seconds: line.signature.time.seconds,
	})
}

/// Resolve `revision` to the object it names and the tree it peels to.
fn try_resolve_tree<'repo>(
	repo: &'repo gix::Repository,
	revision: &str,
) -> Result<Option<(gix::ObjectId, gix::Tree<'repo>)>, PullhookError> {
	let Ok(spec) = repo.rev_parse(revision) else {
		return Ok(None);
	};
	let id = spec.single().ok_or_else(|| PullhookError::BaseRevisionNotFound {
		revision: revision.to_owned(),
	})?;
	let object = id.object().map_err(|source| PullhookError::GitRevision {
		revision: revision.to_owned(),
		source: Box::new(source),
	})?;

	object
		.peel_to_tree()
		.map(|tree| Some((id.detach(), tree)))
		.map_err(|source| PullhookError::GitRevision {
			revision: revision.to_owned(),
			source: Box::new(source),
		})
}

fn diff_changes(
	repo: &gix::Repository,
	base: &ResolvedBase<'_>,
) -> Result<Vec<gix::object::tree::diff::ChangeDetached>, PullhookError> {
	let head_tree = repo.head_tree().map_err(|source| PullhookError::GitDiff {
		base: base.name.clone(),
		source: Box::new(source),
	})?;

	repo.diff_tree_to_tree(Some(&base.tree), Some(&head_tree), None)
		.map(|changes| {
			changes
				.into_iter()
				.filter(|change| !change.entry_mode().is_tree())
				.collect()
		})
		.map_err(|source| PullhookError::GitDiff {
			base: base.name.clone(),
			source: Box::new(source),
		})
}

fn relative_path_from_bstr(path: &BStr) -> PathBuf {
	PathBuf::from(String::from_utf8_lossy(path.as_ref()).into_owned())
}

#[cfg(test)]
mod tests {
	use std::fs;
	use std::path::{Path, PathBuf};
	use std::process::Command as ProcessCommand;

	use tempfile::TempDir;

	use crate::error::PullhookError;
	use crate::matcher;

	use super::{Changes, GitRepo};

	#[test]
	fn discovers_repo_root_from_subdirectory() {
		let temp = setup_repo_with_merge();
		let repo_root = temp.path();
		let subdirectory = repo_root.join("packages/a");

		let repo = GitRepo::discover(&subdirectory, false).expect("discover repo");

		assert_eq!(repo.root(), repo_root);
	}

	#[test]
	fn resolves_head_reflog_base_first() {
		let temp = setup_repo_with_merge();
		let repo = GitRepo::discover(temp.path(), false).expect("discover repo");

		let Changes {
			base,
			files: changed_files,
			..
		} = repo.changes(None, false).expect("resolve changed files");

		assert_eq!(base, "HEAD@{1}");
		assert_eq!(
			changed_files,
			vec![
				PathBuf::from("packages/a/package-lock.json"),
				PathBuf::from("packages/b/package-lock.json"),
			]
		);
	}

	#[test]
	fn falls_back_to_orig_head_when_head_reflog_is_unavailable() {
		let temp = setup_repo_with_merge();
		let repo_root = temp.path();
		clear_head_reflog(repo_root);
		let repo = GitRepo::discover(repo_root, false).expect("discover repo");

		let Changes {
			base,
			files: changed_files,
			..
		} = repo.changes(None, false).expect("resolve changed files");

		assert_eq!(base, "ORIG_HEAD");
		assert_eq!(changed_files.len(), 2);
	}

	#[test]
	fn falls_back_to_head_parent_when_reflog_and_orig_head_are_unavailable() {
		let temp = setup_repo_with_merge();
		let repo_root = temp.path();
		clear_head_reflog(repo_root);
		let _ = fs::remove_file(repo_root.join(".git/ORIG_HEAD"));
		let repo = GitRepo::discover(repo_root, false).expect("discover repo");

		let Changes {
			base,
			files: changed_files,
			..
		} = repo.changes(None, false).expect("resolve changed files");

		assert_eq!(base, "HEAD~1");
		assert_eq!(changed_files.len(), 2);
	}

	#[test]
	fn invalid_explicit_base_returns_user_message() {
		let temp = setup_repo_with_merge();
		let repo = GitRepo::discover(temp.path(), false).expect("discover repo");

		let error = repo
			.changes(Some("definitely-not-a-ref"), false)
			.expect_err("invalid base should fail");

		assert!(matches!(
			error,
			PullhookError::BaseRevisionNotFound { revision }
			if revision == "definitely-not-a-ref"
		));
	}

	#[test]
	fn filtered_match_collection_uses_full_relative_path_matching() {
		let temp = setup_repo_with_nested_manifest_change();
		let repo = GitRepo::discover(temp.path(), false).expect("discover repo");
		let matcher = matcher::compile("+(package.json|package-lock.json)").expect("compile matcher");

		let changes = repo.changes(None, false).expect("resolve changed files");
		let matched_files: Vec<PathBuf> = changes
			.files
			.iter()
			.filter(|path| matcher.is_match(path))
			.cloned()
			.collect();
		let (base, changed_count) = (changes.base, changes.files.len());

		assert_eq!(base, "HEAD@{1}");
		assert_eq!(changed_count, 1);
		assert_eq!(matched_files, Vec::<PathBuf>::new());
	}

	#[test]
	fn filtered_match_collection_matches_repo_root_manifest_changes() {
		let temp = setup_repo_with_root_manifest_change();
		let repo = GitRepo::discover(temp.path(), false).expect("discover repo");
		let matcher = matcher::compile("+(package.json|package-lock.json)").expect("compile matcher");

		let changes = repo.changes(None, false).expect("resolve changed files");
		let matched_files: Vec<PathBuf> = changes
			.files
			.iter()
			.filter(|path| matcher.is_match(path))
			.cloned()
			.collect();
		let (base, changed_count) = (changes.base, changes.files.len());

		assert_eq!(base, "HEAD@{1}");
		assert_eq!(changed_count, 1);
		assert_eq!(matched_files, vec![PathBuf::from("package-lock.json")]);
	}

	#[test]
	fn rebase_pull_uses_pre_rebase_tip_instead_of_head_reflog() {
		for local_commits in [1, 2] {
			let temp = setup_rebase_pull(local_commits);
			let repo = GitRepo::discover(&temp.path().join("local"), false).expect("discover repo");

			let Changes {
				base,
				files: changed_files,
				..
			} = repo.changes(None, false).expect("resolve changed files");

			assert_eq!(base, "ORIG_HEAD", "{local_commits} local commit(s)");
			assert_eq!(
				changed_files,
				vec![PathBuf::from("package-lock.json")],
				"{local_commits} local commit(s)"
			);
		}
	}

	#[test]
	fn head_moves_that_keep_the_commit_report_no_changes() {
		for args in [&["checkout", "-b", "new-branch"][..], &["reset", "--hard", "HEAD"][..]] {
			let temp = setup_repo_with_merge();
			run_git(temp.path(), args);
			let repo = GitRepo::discover(temp.path(), false).expect("discover repo");

			let Changes {
				base,
				files: changed_files,
				..
			} = repo.changes(None, false).expect("resolve changed files");

			assert_eq!(base, "HEAD@{1}", "git {}", args.join(" "));
			assert!(changed_files.is_empty(), "git {}: {changed_files:?}", args.join(" "));
		}
	}

	#[test]
	fn explicit_base_equal_to_head_is_respected() {
		let temp = setup_repo_with_merge();
		let repo = GitRepo::discover(temp.path(), false).expect("discover repo");

		let Changes {
			base,
			files: changed_files,
			..
		} = repo.changes(Some("HEAD"), false).expect("resolve changed files");

		assert_eq!(base, "HEAD");
		assert!(changed_files.is_empty(), "{changed_files:?}");
	}

	#[test]
	fn unreadable_implicit_candidate_falls_through_to_next() {
		let temp = setup_repo_with_merge();
		let repo_root = temp.path();
		clear_head_reflog(repo_root);
		fs::write(
			repo_root.join(".git/ORIG_HEAD"),
			"1111111111111111111111111111111111111111\n",
		)
		.expect("write dangling ORIG_HEAD");
		let repo = GitRepo::discover(repo_root, false).expect("discover repo");

		let Changes {
			base,
			files: changed_files,
			..
		} = repo.changes(None, false).expect("resolve changed files");

		assert_eq!(base, "HEAD~1");
		assert_eq!(changed_files.len(), 2);
	}

	/// Clone `upstream`, add local commits, advance upstream, then `git pull` with `pull.rebase=true`.
	fn setup_rebase_pull(local_commits: usize) -> TempDir {
		let temp = tempfile::tempdir().expect("create temp dir");
		let upstream = temp.path().join("upstream");
		let local = temp.path().join("local");
		fs::create_dir_all(&upstream).expect("create upstream dir");

		run_git(&upstream, &["init"]);
		configure_identity(&upstream);
		write_file(&upstream, Path::new("package-lock.json"), "{\"version\":1}\n");
		run_git(&upstream, &["add", "."]);
		run_git(&upstream, &["commit", "-m", "initial"]);

		run_git(
			temp.path(),
			&["clone", "--quiet", upstream.to_str().expect("utf-8 path"), "local"],
		);
		configure_identity(&local);
		for index in 0..local_commits {
			let name = format!("local-{index}.txt");
			write_file(&local, Path::new(&name), "local\n");
			run_git(&local, &["add", "."]);
			run_git(&local, &["commit", "-m", &name]);
		}

		write_file(&upstream, Path::new("package-lock.json"), "{\"version\":2}\n");
		run_git(&upstream, &["commit", "-am", "bump lockfile"]);
		run_git(&local, &["-c", "pull.rebase=true", "pull", "--quiet"]);

		temp
	}

	fn configure_identity(repo_root: &Path) {
		run_git(repo_root, &["config", "user.email", "pullhook@example.com"]);
		run_git(repo_root, &["config", "user.name", "Pullhook Test"]);
	}

	fn clear_head_reflog(repo_root: &Path) {
		let branch = current_branch(repo_root);
		let _ = fs::remove_file(repo_root.join(".git/logs/HEAD"));
		let _ = fs::remove_file(repo_root.join(".git/logs/refs/heads").join(branch));
	}

	fn setup_repo_with_merge() -> TempDir {
		let temp = tempfile::tempdir().expect("create temp dir");
		let repo_root = temp.path();

		run_git(repo_root, &["init"]);
		run_git(repo_root, &["config", "user.email", "pullhook@example.com"]);
		run_git(repo_root, &["config", "user.name", "Pullhook Test"]);

		write_file(
			repo_root,
			Path::new("packages/a/package-lock.json"),
			"{\"name\":\"a\",\"version\":1}\n",
		);
		write_file(
			repo_root,
			Path::new("packages/b/package-lock.json"),
			"{\"name\":\"b\",\"version\":1}\n",
		);

		run_git(repo_root, &["add", "."]);
		run_git(repo_root, &["commit", "-m", "initial"]);

		let branch = current_branch(repo_root);
		run_git(repo_root, &["checkout", "-b", "feature/update-locks"]);

		write_file(
			repo_root,
			Path::new("packages/a/package-lock.json"),
			"{\"name\":\"a\",\"version\":2}\n",
		);
		write_file(
			repo_root,
			Path::new("packages/b/package-lock.json"),
			"{\"name\":\"b\",\"version\":2}\n",
		);

		run_git(repo_root, &["add", "."]);
		run_git(repo_root, &["commit", "-m", "update locks"]);
		run_git(repo_root, &["checkout", &branch]);
		run_git(
			repo_root,
			&["merge", "--no-ff", "feature/update-locks", "-m", "merge feature"],
		);

		temp
	}

	fn setup_repo_with_nested_manifest_change() -> TempDir {
		let temp = tempfile::tempdir().expect("create temp dir");
		let repo_root = temp.path();

		run_git(repo_root, &["init"]);
		run_git(repo_root, &["config", "user.email", "pullhook@example.com"]);
		run_git(repo_root, &["config", "user.name", "Pullhook Test"]);

		write_file(repo_root, Path::new("package.json"), "{\"name\":\"root\"}\n");
		write_file(
			repo_root,
			Path::new("package-lock.json"),
			"{\"name\":\"root\",\"lockfileVersion\":3}\n",
		);
		write_file(
			repo_root,
			Path::new("packages/a/package.json"),
			"{\"name\":\"a\",\"version\":\"1.0.0\"}\n",
		);

		run_git(repo_root, &["add", "."]);
		run_git(repo_root, &["commit", "-m", "initial"]);

		let branch = current_branch(repo_root);
		run_git(repo_root, &["checkout", "-b", "feature/update-manifest"]);

		write_file(
			repo_root,
			Path::new("packages/a/package.json"),
			"{\"name\":\"a\",\"version\":\"2.0.0\"}\n",
		);

		run_git(repo_root, &["add", "."]);
		run_git(repo_root, &["commit", "-m", "update nested package"]);
		run_git(repo_root, &["checkout", &branch]);
		run_git(
			repo_root,
			&["merge", "--no-ff", "feature/update-manifest", "-m", "merge feature"],
		);

		temp
	}

	fn setup_repo_with_root_manifest_change() -> TempDir {
		let temp = tempfile::tempdir().expect("create temp dir");
		let repo_root = temp.path();

		run_git(repo_root, &["init"]);
		run_git(repo_root, &["config", "user.email", "pullhook@example.com"]);
		run_git(repo_root, &["config", "user.name", "Pullhook Test"]);

		write_file(repo_root, Path::new("package.json"), "{\"name\":\"root\"}\n");
		write_file(
			repo_root,
			Path::new("package-lock.json"),
			"{\"name\":\"root\",\"lockfileVersion\":3}\n",
		);

		run_git(repo_root, &["add", "."]);
		run_git(repo_root, &["commit", "-m", "initial"]);

		let branch = current_branch(repo_root);
		run_git(repo_root, &["checkout", "-b", "feature/update-lockfile"]);

		write_file(
			repo_root,
			Path::new("package-lock.json"),
			"{\"name\":\"root\",\"lockfileVersion\":4}\n",
		);

		run_git(repo_root, &["add", "."]);
		run_git(repo_root, &["commit", "-m", "update root lockfile"]);
		run_git(repo_root, &["checkout", &branch]);
		run_git(
			repo_root,
			&["merge", "--no-ff", "feature/update-lockfile", "-m", "merge feature"],
		);

		temp
	}

	fn current_branch(repo_root: &Path) -> String {
		let output = ProcessCommand::new("git")
			.current_dir(repo_root)
			.args(["branch", "--show-current"])
			.output()
			.expect("read current branch");

		assert!(output.status.success(), "failed to detect current branch");
		String::from_utf8_lossy(&output.stdout).trim().to_owned()
	}

	fn write_file(repo_root: &Path, relative_path: &Path, contents: &str) {
		let path = repo_root.join(relative_path);
		if let Some(parent) = path.parent() {
			fs::create_dir_all(parent).expect("create parent directories");
		}

		fs::write(path, contents).expect("write file");
	}

	fn run_git(repo_root: &Path, args: &[&str]) {
		let status = ProcessCommand::new("git")
			.current_dir(repo_root)
			.args(args)
			.status()
			.expect("run git command");

		assert!(status.success(), "git command failed: git {}", args.join(" "));
	}
}
