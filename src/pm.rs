//! Package manager detection for `--install`.

use std::path::Path;

use crate::error::PullhookError;

struct PackageManagerSpec {
	name: &'static str,
	lock_files: &'static [&'static str],
	config_files: &'static [&'static str],
	watched_files: &'static [&'static str],
}

const NPM_SPEC: PackageManagerSpec = PackageManagerSpec {
	name: "npm",
	lock_files: &["package-lock.json", "npm-shrinkwrap.json"],
	config_files: &["package.json"],
	watched_files: &["package.json", "package-lock.json", "npm-shrinkwrap.json"],
};

const YARN_SPEC: PackageManagerSpec = PackageManagerSpec {
	name: "yarn",
	lock_files: &["yarn.lock"],
	config_files: &[],
	watched_files: &["package.json", "yarn.lock"],
};

const PNPM_SPEC: PackageManagerSpec = PackageManagerSpec {
	name: "pnpm",
	lock_files: &["pnpm-lock.yaml"],
	config_files: &[],
	watched_files: &["package.json", "pnpm-lock.yaml"],
};

const BUN_SPEC: PackageManagerSpec = PackageManagerSpec {
	name: "bun",
	lock_files: &["bun.lock", "bun.lockb"],
	config_files: &[],
	watched_files: &["package.json", "bun.lock", "bun.lockb"],
};

const AUBE_SPEC: PackageManagerSpec = PackageManagerSpec {
	name: "aube",
	lock_files: &["aube-lock.yaml"],
	config_files: &[],
	watched_files: &[
		"aube-lock.yaml",
		"bun.lock",
		"npm-shrinkwrap.json",
		"package.json",
		"package-lock.json",
		"pnpm-lock.yaml",
		"yarn.lock",
	],
};

const DENO_SPEC: PackageManagerSpec = PackageManagerSpec {
	name: "deno",
	lock_files: &["deno.lock"],
	config_files: &["deno.json", "deno.jsonc"],
	watched_files: &["package.json", "deno.json", "deno.jsonc", "deno.lock"],
};

const VLT_SPEC: PackageManagerSpec = PackageManagerSpec {
	name: "vlt",
	lock_files: &["vlt-lock.json"],
	config_files: &[],
	watched_files: &["package.json", "vlt-lock.json"],
};

const LOCKFILE_DETECTION_PRIORITY: [PackageManager; 7] = [
	PackageManager::Bun,
	PackageManager::Npm,
	PackageManager::Yarn,
	PackageManager::Pnpm,
	PackageManager::Deno,
	PackageManager::Vlt,
	PackageManager::Aube,
];

const CONFIG_DETECTION_PRIORITY: [PackageManager; 2] = [PackageManager::Deno, PackageManager::Npm];

/// Supported package managers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
	/// npm
	Npm,
	/// yarn
	Yarn,
	/// pnpm
	Pnpm,
	/// bun
	Bun,
	/// deno
	Deno,
	/// vlt
	Vlt,
	/// aube
	Aube,
}

impl PackageManager {
	const fn spec(self) -> &'static PackageManagerSpec {
		match self {
			Self::Npm => &NPM_SPEC,
			Self::Yarn => &YARN_SPEC,
			Self::Pnpm => &PNPM_SPEC,
			Self::Bun => &BUN_SPEC,
			Self::Deno => &DENO_SPEC,
			Self::Vlt => &VLT_SPEC,
			Self::Aube => &AUBE_SPEC,
		}
	}

	/// Binary name.
	#[must_use]
	pub const fn name(self) -> &'static str {
		self.spec().name
	}

	/// Lock files that uniquely identify the package manager.
	#[must_use]
	pub const fn lock_files(self) -> &'static [&'static str] {
		self.spec().lock_files
	}

	/// Config files used when no lock file is present.
	#[must_use]
	pub const fn config_files(self) -> &'static [&'static str] {
		self.spec().config_files
	}

	/// Files that should trigger `--install`.
	#[must_use]
	pub const fn watched_files(self) -> &'static [&'static str] {
		self.spec().watched_files
	}

	/// Install command used by `--install`.
	#[must_use]
	pub fn install_command(self) -> String {
		format!("{} install", self.name())
	}

	/// Pattern used by `--install`.
	#[must_use]
	pub fn install_pattern(self) -> String {
		format!("+({})", self.watched_files().join("|"))
	}
}

/// Pattern matching every file that can make some package manager's install necessary.
///
/// Used to decide whether `--install` has anything to do before detecting the package manager, so a stale second
/// lock file only matters when a relevant file actually changed.
#[must_use]
pub fn any_install_pattern() -> String {
	let mut files: Vec<&str> = LOCKFILE_DETECTION_PRIORITY
		.into_iter()
		.flat_map(PackageManager::watched_files)
		.copied()
		.collect();
	files.sort_unstable();
	files.dedup();
	format!("+({})", files.join("|"))
}

/// Detect the package manager for `--install`.
///
/// A manager declared in `package.json` (`devEngines.packageManager`, then `packageManager`) wins when pullhook
/// supports it. Otherwise lock files decide (several distinct ones are ambiguous), then config files.
pub fn detect_package_manager(repo_root: &Path) -> Result<PackageManager, PullhookError> {
	if let Some(declared) = declared_package_manager(repo_root) {
		return Ok(declared);
	}

	let detected_by_lock: Vec<_> = LOCKFILE_DETECTION_PRIORITY
		.into_iter()
		.filter(|package_manager| any_file_exists(repo_root, package_manager.lock_files()))
		.collect();

	if detected_by_lock.len() > 1 {
		return Err(PullhookError::AmbiguousPackageManagers {
			found: detected_by_lock.into_iter().map(PackageManager::name).collect(),
		});
	}

	if let Some(found) = detected_by_lock.first().copied() {
		return Ok(found);
	}

	if let Some(found) = CONFIG_DETECTION_PRIORITY
		.into_iter()
		.find(|package_manager| any_file_exists(repo_root, package_manager.config_files()))
	{
		return Ok(found);
	}

	Err(PullhookError::PackageManagerNotFound {
		root: repo_root.display().to_string(),
	})
}

/// Manager declared in `package.json`.
///
/// `devEngines.packageManager` comes first: an object, or an array of objects, with a `name`, where pnpm records
/// every manager except Yarn. Then the `packageManager` field, e.g. `"pnpm@9.12.0+sha512.…"`, which Yarn and corepack
/// use. Names pullhook doesn't support are skipped.
fn declared_package_manager(repo_root: &Path) -> Option<PackageManager> {
	let text = std::fs::read_to_string(repo_root.join("package.json")).ok()?;
	let manifest: serde_json::Value = serde_json::from_str(&text).ok()?;

	let dev_engines = match manifest.pointer("/devEngines/packageManager") {
		Some(serde_json::Value::Array(entries)) => entries.as_slice(),
		Some(entry) => std::slice::from_ref(entry),
		None => &[],
	};
	let dev_engines_names = dev_engines.iter().filter_map(|entry| entry.get("name")?.as_str());
	let package_manager_name = manifest
		.get("packageManager")
		.and_then(serde_json::Value::as_str)
		.and_then(|declared| declared.split('@').next());

	dev_engines_names
		.chain(package_manager_name)
		.find_map(|name| supported_package_manager(name.trim()))
}

fn supported_package_manager(name: &str) -> Option<PackageManager> {
	LOCKFILE_DETECTION_PRIORITY
		.into_iter()
		.find(|package_manager| package_manager.name() == name)
}

fn any_file_exists(root: &Path, names: &[&str]) -> bool {
	names.iter().any(|name| root.join(name).is_file())
}

#[cfg(test)]
mod tests {
	use std::fs;

	use tempfile::tempdir;

	use super::{PackageManager, any_install_pattern, detect_package_manager};

	#[test]
	fn package_manager_field_resolves_ambiguous_lock_files() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("package-lock.json"), "{}").expect("write npm lock file");
		fs::write(dir.path().join("pnpm-lock.yaml"), "").expect("write pnpm lock file");
		fs::write(
			dir.path().join("package.json"),
			r#"{"packageManager": "pnpm@9.12.0+sha512.abc"}"#,
		)
		.expect("write package json");

		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Pnpm
		);
	}

	#[test]
	fn dev_engines_package_manager_resolves_ambiguous_lock_files() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("package-lock.json"), "{}").expect("write npm lock file");
		fs::write(dir.path().join("pnpm-lock.yaml"), "").expect("write pnpm lock file");
		fs::write(
			dir.path().join("package.json"),
			r#"{"devEngines": {"packageManager": {"name": "pnpm", "version": ">=12.0.0 <13.0.0", "onFail": "download"}}}"#,
		)
		.expect("write package json");

		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Pnpm
		);
	}

	#[test]
	fn dev_engines_package_manager_without_lock_file_beats_the_npm_fallback() {
		let dir = tempdir().expect("tempdir");
		fs::write(
			dir.path().join("package.json"),
			r#"{"devEngines": {"packageManager": {"name": "bun", "version": "^1.3.0"}}}"#,
		)
		.expect("write package json");

		assert_eq!(detect_package_manager(dir.path()).expect("detect"), PackageManager::Bun);
	}

	#[test]
	fn dev_engines_package_manager_array_uses_the_first_supported_entry() {
		let dir = tempdir().expect("tempdir");
		fs::write(
			dir.path().join("package.json"),
			r#"{"devEngines": {"packageManager": [{"name": "cnpm"}, {"name": "yarn", "version": "^4"}, {"name": "pnpm"}]}}"#,
		)
		.expect("write package json");

		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Yarn
		);
	}

	#[test]
	fn unsupported_dev_engines_package_manager_falls_back_to_package_manager_field() {
		let dir = tempdir().expect("tempdir");
		fs::write(
			dir.path().join("package.json"),
			r#"{"devEngines": {"packageManager": {"name": "cnpm"}}, "packageManager": "pnpm@9.12.0"}"#,
		)
		.expect("write package json");

		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Pnpm
		);
	}

	#[test]
	fn unsupported_package_manager_field_falls_back_to_lock_files() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("yarn.lock"), "").expect("write yarn lock file");
		fs::write(dir.path().join("package.json"), r#"{"packageManager": "cnpm@9.0.0"}"#).expect("write package json");

		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Yarn
		);
	}

	#[test]
	fn any_install_pattern_covers_every_manager() {
		let pattern = any_install_pattern();
		let matcher = crate::matcher::compile(&pattern).expect("pattern compiles");

		for file in [
			"package.json",
			"package-lock.json",
			"yarn.lock",
			"pnpm-lock.yaml",
			"bun.lockb",
			"deno.lock",
			"vlt-lock.json",
			"aube-lock.yaml",
		] {
			assert!(
				matcher.is_match(std::path::Path::new(file)),
				"{file} should match {pattern}"
			);
		}
		assert!(!matcher.is_match(std::path::Path::new("packages/a/package.json")));
	}

	#[test]
	fn install_pattern_matches_current_npm_contract() {
		assert_eq!(
			PackageManager::Npm.install_pattern(),
			"+(package.json|package-lock.json|npm-shrinkwrap.json)"
		);
	}

	#[test]
	fn install_pattern_matches_current_yarn_contract() {
		assert_eq!(PackageManager::Yarn.install_pattern(), "+(package.json|yarn.lock)");
	}

	#[test]
	fn install_pattern_matches_current_pnpm_contract() {
		assert_eq!(PackageManager::Pnpm.install_pattern(), "+(package.json|pnpm-lock.yaml)");
	}

	#[test]
	fn install_pattern_matches_current_bun_contract() {
		assert_eq!(
			PackageManager::Bun.install_pattern(),
			"+(package.json|bun.lock|bun.lockb)"
		);
	}

	#[test]
	fn install_pattern_matches_current_deno_contract() {
		assert_eq!(
			PackageManager::Deno.install_pattern(),
			"+(package.json|deno.json|deno.jsonc|deno.lock)"
		);
	}

	#[test]
	fn install_pattern_matches_current_vlt_contract() {
		assert_eq!(PackageManager::Vlt.install_pattern(), "+(package.json|vlt-lock.json)");
	}

	#[test]
	fn install_pattern_matches_current_aube_contract() {
		assert_eq!(
			PackageManager::Aube.install_pattern(),
			"+(aube-lock.yaml|bun.lock|npm-shrinkwrap.json|package.json|package-lock.json|pnpm-lock.yaml|yarn.lock)"
		);
	}

	#[test]
	fn detects_aube_from_aube_lock_file() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("aube-lock.yaml"), "").expect("write aube lock file");
		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Aube
		);
	}

	#[test]
	fn detects_npm_from_lock_file() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("package-lock.json"), "{}").expect("write lock file");
		assert_eq!(detect_package_manager(dir.path()).expect("detect"), PackageManager::Npm);
	}

	#[test]
	fn detects_npm_from_shrinkwrap_lock_file() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("npm-shrinkwrap.json"), "{}").expect("write lock file");
		assert_eq!(detect_package_manager(dir.path()).expect("detect"), PackageManager::Npm);
	}

	#[test]
	fn detects_yarn_from_lock_file() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("yarn.lock"), "").expect("write lock file");
		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Yarn
		);
	}

	#[test]
	fn detects_pnpm_from_lock_file() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("pnpm-lock.yaml"), "").expect("write lock file");
		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Pnpm
		);
	}

	#[test]
	fn detects_bun_from_lockb_file() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("bun.lockb"), "").expect("write lock file");
		assert_eq!(detect_package_manager(dir.path()).expect("detect"), PackageManager::Bun);
	}

	#[test]
	fn detects_deno_from_config_file() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("deno.json"), "{}").expect("write deno config");
		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Deno
		);
	}

	#[test]
	fn prefers_deno_config_over_package_json_when_no_lock_file_exists() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("deno.jsonc"), "{}").expect("write deno config");
		fs::write(dir.path().join("package.json"), "{}").expect("write package json");
		assert_eq!(
			detect_package_manager(dir.path()).expect("detect"),
			PackageManager::Deno
		);
	}

	#[test]
	fn detects_vlt_from_lock_file() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("vlt-lock.json"), "{}").expect("write lock file");
		assert_eq!(detect_package_manager(dir.path()).expect("detect"), PackageManager::Vlt);
	}

	#[test]
	fn falls_back_to_npm_with_package_json_only() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("package.json"), "{}").expect("write package json");
		assert_eq!(detect_package_manager(dir.path()).expect("detect"), PackageManager::Npm);
	}

	#[test]
	fn errors_on_ambiguous_lock_files() {
		let dir = tempdir().expect("tempdir");
		fs::write(dir.path().join("package-lock.json"), "{}").expect("write npm lock file");
		fs::write(dir.path().join("yarn.lock"), "").expect("write yarn lock file");

		let error = detect_package_manager(dir.path()).expect_err("must be ambiguous");
		let message = error.to_string();
		assert!(message.contains("multiple package managers"));
	}

	#[test]
	fn errors_when_no_files_are_present() {
		let dir = tempdir().expect("tempdir");
		let error = detect_package_manager(dir.path()).expect_err("must fail");
		let message = error.to_string();
		assert!(message.contains("no supported package manager files"));
	}
}
