//! The `doctor` subcommand.

use anyhow::{Result, anyhow};
use serde_json::json;

use super::{
	count_config_groups, count_config_rules, discover_repo_from_cwd_for_output, ensure_json_without_debug,
	resolve_config_path,
};
use crate::cli::DoctorArgs;
use crate::config;
use crate::error;
use crate::git::GitRepo;
use crate::json_error::config_load_error_details;
use crate::pm::detect_package_manager;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DoctorLevel {
	Ok,
	Warn,
	Error,
}

impl DoctorLevel {
	const fn label(self) -> &'static str {
		match self {
			Self::Ok => "ok",
			Self::Warn => "warn",
			Self::Error => "error",
		}
	}
}

#[derive(Debug, Clone)]
struct DoctorCheck {
	name: &'static str,
	code: &'static str,
	level: DoctorLevel,
	summary: String,
	details: Vec<String>,
	hint: Option<String>,
}

pub fn doctor_command(args: &DoctorArgs) -> Result<()> {
	ensure_json_without_debug(args.json, args.debug)?;

	let (_, repo) = discover_repo_from_cwd_for_output(args.debug, args.json)?;
	let repo_root = repo.root().to_path_buf();
	let checks = build_doctor_checks(&repo, &repo_root, args.config.as_deref());
	let blocking_error = checks.iter().any(|check| check.level == DoctorLevel::Error);
	let strict_warning = args.strict && checks.iter().any(|check| check.level == DoctorLevel::Warn);
	let error = if blocking_error {
		Some("doctor found blocking issues")
	} else if strict_warning {
		Some("doctor found warnings in strict mode")
	} else {
		None
	};

	if args.json {
		outln!(
			"{}",
			serde_json::to_string_pretty(&doctor_report_json(&repo_root, &checks, error, args.strict))?
		);
	} else if !args.quiet || checks.iter().any(|check| check.level != DoctorLevel::Ok) {
		render_doctor_checks(&checks, &repo_root);
	}

	if let Some(error) = error {
		return Err(anyhow!(error));
	}
	Ok(())
}

fn build_doctor_checks(
	repo: &GitRepo,
	repo_root: &std::path::Path,
	explicit_config: Option<&std::path::Path>,
) -> Vec<DoctorCheck> {
	let cwd = std::env::current_dir().unwrap_or_else(|_| repo_root.to_path_buf());
	vec![
		doctor_repository_check(repo_root),
		doctor_config_check(&cwd, repo_root, explicit_config),
		doctor_diff_base_check(repo),
		doctor_install_check(repo_root),
	]
}

fn doctor_repository_check(repo_root: &std::path::Path) -> DoctorCheck {
	DoctorCheck {
		name: "repository",
		code: "repository_ok",
		level: DoctorLevel::Ok,
		summary: format!("repo root resolved to {}", repo_root.display()),
		details: vec![format!("cwd scope is inside `{}`", repo_root.display())],
		hint: Some("run pullhook commands from anywhere inside this repository".to_owned()),
	}
}

fn doctor_config_check(
	cwd: &std::path::Path,
	repo_root: &std::path::Path,
	explicit_config: Option<&std::path::Path>,
) -> DoctorCheck {
	match resolve_config_path(cwd, repo_root, explicit_config) {
		Ok(path) => match config::load(&path) {
			Ok(config) => {
				let config_label = if explicit_config.is_some() {
					format!("loaded {} from --config", path.display())
				} else {
					format!("loaded {}", path.display())
				};
				DoctorCheck {
					name: "config",
					code: "config_ok",
					level: DoctorLevel::Ok,
					summary: config_label,
					details: vec![
						format!("entries: {}", config.entries.len()),
						format!("rules: {}", count_config_rules(&config)),
						format!("parallel groups: {}", count_config_groups(&config)),
					],
					hint: Some("run `pullhook explain --all-matches` to preview rule matches".to_owned()),
				}
			}
			Err(error) => DoctorCheck {
				name: "config",
				code: "config_invalid",
				level: DoctorLevel::Error,
				summary: format!("config is invalid: {}", path.display()),
				details: config_load_error_details(&error),
				hint: Some("run `pullhook validate` after editing the config".to_owned()),
			},
		},
		Err(error) if explicit_config.is_none() && error.to_string().contains("no pullhook config found") => {
			DoctorCheck {
				name: "config",
				code: "config_missing",
				level: DoctorLevel::Warn,
				summary: "no pullhook config found".to_owned(),
				details: vec!["run `pullhook init` to create pullhook.json".to_owned()],
				hint: Some("run `pullhook init` to create a starter config".to_owned()),
			}
		}
		Err(error) => DoctorCheck {
			name: "config",
			code: "config_discovery_failed",
			level: DoctorLevel::Error,
			summary: "config discovery failed".to_owned(),
			details: vec![format!("{error:#}")],
			hint: Some("fix the config path or pass `--config <path>` explicitly".to_owned()),
		},
	}
}

fn doctor_diff_base_check(repo: &GitRepo) -> DoctorCheck {
	match repo.resolve_base_and_changed_files(None, false) {
		Ok((base, changed_files)) => DoctorCheck {
			name: "diff base",
			code: "diff_base_ok",
			level: DoctorLevel::Ok,
			summary: format!("resolved {base}"),
			details: vec![format!("changed files: {}", changed_files.len())],
			hint: Some("pass `--base <rev>` to compare against a specific revision".to_owned()),
		},
		Err(error::PullhookError::DiffBaseUnavailable) => DoctorCheck {
			name: "diff base",
			code: "diff_base_unavailable",
			level: DoctorLevel::Warn,
			summary: "no automatic diff base available".to_owned(),
			details: vec!["use `--base <rev>` or rely on `runIfBaseMissing` rules".to_owned()],
			hint: Some("run with `--base <rev>` or add `runIfBaseMissing: true` to recovery rules".to_owned()),
		},
		Err(error) => DoctorCheck {
			name: "diff base",
			code: "diff_base_error",
			level: DoctorLevel::Error,
			summary: "failed to inspect git history".to_owned(),
			details: vec![error::chain_message(&error)],
			hint: Some("check git history or pass `--base <rev>` explicitly".to_owned()),
		},
	}
}

fn doctor_install_check(repo_root: &std::path::Path) -> DoctorCheck {
	match detect_package_manager(repo_root) {
		Ok(package_manager) => DoctorCheck {
			name: "install detection",
			code: "package_manager_ok",
			level: DoctorLevel::Ok,
			summary: format!("detected {}", package_manager.name()),
			details: vec![
				format!("command: {}", package_manager.install_command()),
				format!("pattern: {}", package_manager.install_pattern()),
			],
			hint: Some("use `install: true` for dependency-recovery rules".to_owned()),
		},
		Err(error::PullhookError::PackageManagerNotFound { .. }) => DoctorCheck {
			name: "install detection",
			code: "package_manager_missing",
			level: DoctorLevel::Warn,
			summary: "no supported package manager files found".to_owned(),
			details: vec!["`pullhook --install` would not work in this repo yet".to_owned()],
			hint: Some("add a supported lockfile or use explicit `run` commands instead".to_owned()),
		},
		Err(error::PullhookError::AmbiguousPackageManagers { found }) => DoctorCheck {
			name: "install detection",
			code: "package_manager_ambiguous",
			level: DoctorLevel::Error,
			summary: "multiple package managers detected".to_owned(),
			details: vec![format!("found: {}", found.join(", "))],
			hint: Some("remove extra lockfiles so package-manager detection is unambiguous".to_owned()),
		},
		Err(error) => DoctorCheck {
			name: "install detection",
			code: "package_manager_error",
			level: DoctorLevel::Error,
			summary: "package-manager detection failed".to_owned(),
			details: vec![error.to_string()],
			hint: Some("fix package-manager files or avoid `install: true` rules".to_owned()),
		},
	}
}

fn render_doctor_checks(checks: &[DoctorCheck], repo_root: &std::path::Path) {
	outln!("Doctor");
	outln!("repo: {}", repo_root.display());
	outln!();

	for check in checks {
		outln!("[{}] {}", check.level.label(), check.name);
		outln!("summary: {}", check.summary);
		for detail in &check.details {
			outln!("detail: {detail}");
		}
		if let Some(hint) = &check.hint {
			outln!("hint: {hint}");
		}
		outln!();
	}

	let summary = doctor_summary_json(checks);
	outln!("Summary");
	outln!("ok: {}", summary["ok"]);
	outln!("warn: {}", summary["warn"]);
	outln!("error: {}", summary["error"]);
}

fn doctor_check_json(check: &DoctorCheck) -> serde_json::Value {
	json!({
		"name": check.name,
		"code": check.code,
		"level": check.level.label(),
		"summary": check.summary,
		"details": check.details,
		"hint": check.hint,
	})
}

fn doctor_summary_json(checks: &[DoctorCheck]) -> serde_json::Value {
	let ok = checks.iter().filter(|check| check.level == DoctorLevel::Ok).count();
	let warn = checks.iter().filter(|check| check.level == DoctorLevel::Warn).count();
	let error = checks.iter().filter(|check| check.level == DoctorLevel::Error).count();

	json!({
		"ok": ok,
		"warn": warn,
		"error": error,
		"allOk": warn == 0 && error == 0,
		"hasWarnings": warn > 0,
		"hasErrors": error > 0,
	})
}

fn doctor_report_json(
	repo_root: &std::path::Path,
	checks: &[DoctorCheck],
	error: Option<&str>,
	strict: bool,
) -> serde_json::Value {
	let code = match error {
		Some("doctor found blocking issues") => json!("doctor_blocking_issues"),
		Some("doctor found warnings in strict mode") => json!("doctor_warnings"),
		Some(_) => json!("doctor_error"),
		None => serde_json::Value::Null,
	};
	json!({
		"status": if error.is_some() { "error" } else { "ok" },
		"code": code,
		"repoRoot": repo_root.display().to_string(),
		"strict": strict,
		"checks": checks.iter().map(doctor_check_json).collect::<Vec<_>>(),
		"summary": doctor_summary_json(checks),
		"error": error,
	})
}
