//! `--hook`: run only when the git hook that invoked pullhook actually brought in commits.

use clap::ValueEnum;
use serde_json::json;

use crate::git::{GitRepo, ReflogEntry, is_rebase_finish};

/// Git hooks pullhook knows how to guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Hook {
	/// `post-merge`: runs after `git pull` (merge or fast-forward, including a rebase pull with no local commits) and
	/// `git merge`. Skips squash merges, which do not move HEAD.
	PostMerge,
	/// `post-rewrite`: runs after a rebase, including `git pull --rebase` with local commits. Skips
	/// `git commit --amend`.
	PostRewrite,
}

impl Hook {
	/// Hook name as git spells it.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::PostMerge => "post-merge",
			Self::PostRewrite => "post-rewrite",
		}
	}
}

/// Whether a hook invocation brought in commits, and why not when it didn't.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookCheck {
	/// The hook that was checked.
	pub hook: Hook,
	/// Why there is nothing to do, or `None` when the hook should run.
	pub skip_reason: Option<String>,
}

impl HookCheck {
	/// Check whether the operation that fired `hook` brought in commits.
	///
	/// The newest HEAD reflog entry names that operation. Git's own hook arguments would say the same, but hook
	/// managers such as hk drop them. A squash merge fires `post-merge` without moving HEAD, so the reflog still shows
	/// whatever moved HEAD last; a `SQUASH_MSG` written since then gives it away. Without a readable reflog the hook
	/// runs, as it would without `--hook`.
	#[must_use]
	pub fn run(hook: Hook, repo: &GitRepo) -> Self {
		let skip_reason = skip_reason(
			hook,
			repo.squash_message_written_at(),
			repo.newest_head_reflog_entry().as_ref(),
		);
		Self { hook, skip_reason }
	}

	/// Whether the hook found nothing pulled.
	#[must_use]
	pub const fn skipped(&self) -> bool {
		self.skip_reason.is_some()
	}

	/// JSON `hook` object.
	#[must_use]
	pub fn to_json(&self) -> serde_json::Value {
		json!({
			"name": self.hook.name(),
			"skipped": self.skipped(),
			"reason": self.skip_reason,
		})
	}
}

/// JSON `hook` value for an optional check (`null` without `--hook`).
#[must_use]
pub fn hook_json(check: Option<&HookCheck>) -> serde_json::Value {
	check.map_or(serde_json::Value::Null, HookCheck::to_json)
}

fn skip_reason(hook: Hook, squash_written_at: Option<i64>, newest: Option<&ReflogEntry>) -> Option<String> {
	// An abandoned squash merge leaves `SQUASH_MSG` behind, so only one written since HEAD last moved counts.
	let squashing = squash_written_at.is_some_and(|written| newest.is_none_or(|entry| written >= entry.seconds));
	if hook == Hook::PostMerge && squashing {
		return Some("a squash merge does not move HEAD".to_owned());
	}

	let message = &newest?.message;
	let pulled = match hook {
		Hook::PostMerge => message.starts_with("pull") || message.starts_with("merge"),
		Hook::PostRewrite => is_rebase_finish(message),
	};
	let expected = match hook {
		Hook::PostMerge => "a pull or merge",
		Hook::PostRewrite => "a rebase",
	};
	(!pulled).then(|| format!("the last HEAD move was `{message}`, not {expected}"))
}

#[cfg(test)]
mod tests {
	use super::{Hook, skip_reason};
	use crate::git::ReflogEntry;

	const MOVED_AT: i64 = 1_000;

	fn entry(message: &str) -> ReflogEntry {
		ReflogEntry {
			message: message.to_owned(),
			seconds: MOVED_AT,
		}
	}

	fn reason(hook: Hook, reflog: Option<&str>) -> Option<String> {
		skip_reason(hook, None, reflog.map(entry).as_ref())
	}

	#[test]
	fn post_merge_runs_after_pulls_and_merges() {
		for message in [
			"pull: Fast-forward",
			"pull --rebase: Fast-forward",
			"pull --no-rebase: Merge made by the 'ort' strategy.",
			"merge feature: Fast-forward",
		] {
			assert_eq!(reason(Hook::PostMerge, Some(message)), None, "{message}");
		}
	}

	#[test]
	fn post_merge_skips_when_head_did_not_move_for_a_merge() {
		let skipped = reason(Hook::PostMerge, Some("checkout: moving from feature to main"));

		assert!(skipped.is_some_and(|reason| reason.contains("checkout: moving from feature to main")));
	}

	#[test]
	fn post_rewrite_runs_after_a_rebase_and_skips_an_amend() {
		assert_eq!(
			reason(
				Hook::PostRewrite,
				Some("pull --rebase (finish): returning to refs/heads/main")
			),
			None
		);
		assert!(reason(Hook::PostRewrite, Some("commit (amend): message")).is_some());
	}

	#[test]
	fn post_merge_skips_a_squash_merge_even_right_after_a_pull() {
		let skipped = skip_reason(Hook::PostMerge, Some(MOVED_AT), Some(&entry("pull: Fast-forward")));

		assert!(skipped.is_some_and(|reason| reason.contains("squash")));
	}

	#[test]
	fn post_merge_ignores_a_squash_message_older_than_the_last_head_move() {
		let abandoned = skip_reason(Hook::PostMerge, Some(MOVED_AT - 60), Some(&entry("pull: Fast-forward")));

		assert_eq!(abandoned, None);
	}

	#[test]
	fn runs_when_the_reflog_is_unreadable() {
		assert_eq!(reason(Hook::PostRewrite, None), None);
		assert_eq!(reason(Hook::PostMerge, None), None);
	}
}
