//! The `init` subcommand.

use anyhow::{Context, Result, anyhow};
use serde_json::json;

use super::{discover_repo_from_cwd_for_output, effective_render_mode, ensure_json_without_debug};
use crate::cli::{self, InitArgs};
use crate::config;
use crate::json_error::print_json_error;
use crate::output::Renderer;

pub fn init_config_command(args: &InitArgs) -> Result<()> {
	ensure_json_without_debug(args.json, args.debug)?;

	let requested_format = args.format.map_or(config::ConfigFormat::Json, Into::into);
	if args.stdout {
		out!("{}", requested_format.starter_config());
		return Ok(());
	}

	let (cwd, repo) = discover_repo_from_cwd_for_output(args.debug, args.json)?;
	let repo_root = repo.root();

	let renderer = Renderer::new(effective_render_mode(args.render, args.no_color));
	let path_and_format = args.output.as_deref().map_or_else(
		|| resolve_default_init_output(repo_root, args.format, requested_format, args.force),
		|output| resolve_init_output_path(&cwd, output, args.format),
	);
	let (path, format) = match path_and_format {
		Ok(resolved) => resolved,
		Err(error) => {
			if args.json {
				print_json_error(&error)?;
			}
			return Err(error);
		}
	};
	let exists = path.exists();

	if exists && !args.force {
		let error = format!(
			"refusing to overwrite existing file `{}`; rerun with `pullhook init --force`",
			path.display()
		);
		if args.json {
			outln!(
				"{}",
				serde_json::to_string_pretty(&init_plan_json(
					&path,
					format,
					exists,
					args.force,
					args.dry_run,
					Some(&error)
				))?
			);
		}
		return Err(anyhow!(error));
	}

	if args.dry_run {
		if args.json {
			outln!(
				"{}",
				serde_json::to_string_pretty(&init_plan_json(&path, format, exists, args.force, true, None))?
			);
		} else {
			renderer.render_message_stage(&format!(
				"would {} {}",
				if exists { "overwrite" } else { "create" },
				path.display()
			));
			renderer.render_message_stage(&format!("format: {}", format.label()));
		}
		return Ok(());
	}

	if let Some(parent) = path.parent()
		&& !parent.as_os_str().is_empty()
	{
		std::fs::create_dir_all(parent)
			.with_context(|| format!("failed to create config directory `{}`", parent.display()))?;
	}

	std::fs::write(&path, format.starter_config())
		.with_context(|| format!("failed to write config `{}`", path.display()))?;
	if args.json {
		outln!(
			"{}",
			serde_json::to_string_pretty(&init_plan_json(&path, format, exists, args.force, false, None))?
		);
	} else {
		renderer.render_message_stage(&format!(
			"{} {}",
			if exists { "overwrote" } else { "created" },
			path.display()
		));
	}
	Ok(())
}

fn resolve_default_init_output(
	repo_root: &std::path::Path,
	format_arg: Option<cli::InitFormat>,
	requested_format: config::ConfigFormat,
	force: bool,
) -> Result<(std::path::PathBuf, config::ConfigFormat)> {
	let existing_path = config::discover(repo_root)?;
	let output = if let Some(path) = existing_path {
		let existing_format = config::ConfigFormat::from_path(&path)?;
		let format = format_arg.map_or(existing_format, Into::into);
		if force && format != existing_format {
			return Err(anyhow!(
				"existing config `{}` is {}; rerun without `--format` to overwrite it in place or remove it first",
				path.display(),
				existing_format.default_name()
			));
		}
		(path, format)
	} else {
		let path = repo_root.join(requested_format.default_name());
		(path, requested_format)
	};
	Ok(output)
}

fn resolve_init_output_path(
	cwd: &std::path::Path,
	output: &std::path::Path,
	format_arg: Option<cli::InitFormat>,
) -> Result<(std::path::PathBuf, config::ConfigFormat)> {
	let path = if output.is_absolute() {
		output.to_path_buf()
	} else {
		cwd.join(output)
	};
	let extension_format = config::ConfigFormat::from_path(&path)?;
	let format = format_arg.map_or(extension_format, Into::into);
	if format != extension_format {
		return Err(anyhow!(
			"output path `{}` uses {}; choose a matching `--format` or file extension",
			path.display(),
			extension_format.default_name()
		));
	}
	Ok((path, format))
}

fn init_plan_json(
	path: &std::path::Path,
	format: config::ConfigFormat,
	existed: bool,
	force: bool,
	dry_run: bool,
	error: Option<&str>,
) -> serde_json::Value {
	let details = init_plan_details(path, format, dry_run, error);
	let code = if error.is_some() {
		json!("init_refusing_overwrite")
	} else {
		serde_json::Value::Null
	};
	json!({
		"status": if error.is_some() { "error" } else { "ok" },
		"code": code,
		"path": path.display().to_string(),
		"format": format.label(),
		"existed": existed,
		"force": force,
		"dryRun": dry_run,
		"action": if existed { "overwrite" } else { "create" },
		"written": !dry_run && error.is_none(),
		"error": error,
		"details": details,
	})
}

fn init_plan_details(
	path: &std::path::Path,
	format: config::ConfigFormat,
	dry_run: bool,
	error: Option<&str>,
) -> Vec<String> {
	if let Some(error) = error {
		return vec![error.to_owned()];
	}
	if dry_run {
		return vec![format!(
			"rerun `pullhook init --output {} --format {}` without `--dry-run` to write config",
			path.display(),
			format.label()
		)];
	}
	Vec::new()
}
