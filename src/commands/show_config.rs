//! The `config` subcommand.

use anyhow::{Result, anyhow};
use serde_json::json;

use super::{discover_repo_from_cwd_for_output, effective_render_mode, ensure_json_without_debug, resolve_config_path};
use crate::cli::ConfigArgs;
use crate::config;
use crate::json_error::print_json_error;
use crate::output::Renderer;

pub fn config_command(args: &ConfigArgs) -> Result<()> {
	ensure_json_without_debug(args.json, args.debug)?;

	let (cwd, repo) = discover_repo_from_cwd_for_output(args.debug, args.json)?;
	let repo_root = repo.root().to_path_buf();
	let path = resolve_config_path_for_output(&cwd, &repo_root, args.config.as_deref(), args.json)?;
	let format = config_format_from_path_for_output(&path, args.json)?;
	let explicit = args.config.is_some();
	let source = if explicit { "explicit" } else { "discovered" };
	let exists = path.is_file();
	if args.require_existing && !exists {
		if args.json {
			outln!(
				"{}",
				serde_json::to_string_pretty(&json!({
					"status": "error",
					"code": "config_path_missing",
					"path": path.display().to_string(),
					"format": format.label(),
					"exists": false,
					"explicit": explicit,
					"source": source,
					"repoRoot": repo_root.display().to_string(),
					"error": "resolved config file does not exist",
					"details": [
						format!("resolved path: {}", path.display()),
						format!("create it with `pullhook init --output {}`", path.display()),
					],
				}))?
			);
		}
		return Err(anyhow!("resolved config file does not exist: {}", path.display()));
	}

	if args.json {
		outln!(
			"{}",
			serde_json::to_string_pretty(&json!({
				"status": "ok",
				"code": null,
				"path": path.display().to_string(),
				"format": format.label(),
				"exists": exists,
				"explicit": explicit,
				"source": source,
				"repoRoot": repo_root.display().to_string(),
				"error": null,
			}))?
		);
		return Ok(());
	}

	let renderer = Renderer::new(effective_render_mode(args.render, args.no_color));
	renderer.render_message_stage(&format!("config: {}", path.display()));
	renderer.render_message_stage(&format!("format: {}", format.label()));
	renderer.render_message_stage(if exists { "exists: yes" } else { "exists: no" });
	renderer.render_message_stage(if explicit {
		"source: explicit"
	} else {
		"source: discovered"
	});
	Ok(())
}

fn resolve_config_path_for_output(
	cwd: &std::path::Path,
	repo_root: &std::path::Path,
	explicit_config: Option<&std::path::Path>,
	json_output: bool,
) -> Result<std::path::PathBuf> {
	match resolve_config_path(cwd, repo_root, explicit_config) {
		Ok(path) => Ok(path),
		Err(error) => {
			if json_output {
				print_json_error(&error)?;
			}
			Err(error)
		}
	}
}

fn config_format_from_path_for_output(path: &std::path::Path, json_output: bool) -> Result<config::ConfigFormat> {
	match config::ConfigFormat::from_path(path) {
		Ok(format) => Ok(format),
		Err(error) => {
			let error = anyhow!(error);
			if json_output {
				print_json_error(&error)?;
			}
			Err(error)
		}
	}
}
