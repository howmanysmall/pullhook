//! The `validate` subcommand.

use anyhow::{Result, anyhow};
use serde_json::json;

use super::{
	count_config_groups, count_config_rules, discover_repo_from_cwd_for_output, effective_render_mode,
	ensure_json_without_debug, load_config_from_cwd, on_failure_label, resolve_config_path,
};
use crate::cli::ValidateArgs;
use crate::config::{self, Config};
use crate::json_error::{
	config_load_error_details, config_validation_error_json, find_pullhook_error, json_error_details,
};
use crate::output::Renderer;

pub fn validate_config_command(args: &ValidateArgs) -> Result<()> {
	ensure_json_without_debug(args.json, args.debug)?;

	let renderer = Renderer::new(effective_render_mode(args.render, args.no_color));

	if args.json {
		let (cwd, repo) = discover_repo_from_cwd_for_output(args.debug, args.json)?;
		let repo_root = repo.root().to_path_buf();
		let path = match resolve_config_path(&cwd, &repo_root, args.config.as_deref()) {
			Ok(path) => path,
			Err(error) => {
				let config_error = find_pullhook_error(&error);
				outln!(
					"{}",
					serde_json::to_string_pretty(&config_validation_error_json(
						None,
						&error.to_string(),
						&json_error_details(&error),
						config_error,
					))?
				);
				return Err(error);
			}
		};
		let config = match config::load(&path) {
			Ok(config) => config,
			Err(error) => {
				outln!(
					"{}",
					serde_json::to_string_pretty(&config_validation_error_json(
						Some(&path),
						&error.to_string(),
						&config_load_error_details(&error),
						Some(&error),
					))?
				);
				return Err(anyhow!("config invalid"));
			}
		};
		outln!("{}", serde_json::to_string_pretty(&config_summary_json(&config))?);
		return Ok(());
	}

	let (_, _, config) = load_config_from_cwd(args.debug, args.config.as_deref())?;
	if args.quiet {
		return Ok(());
	}

	renderer.render_message_stage(&format!("config valid: {}", config.path.display()));
	renderer.render_message_stage(&format!(
		"entries: {} | rules: {} | parallel groups: {}",
		config.entries.len(),
		count_config_rules(&config),
		count_config_groups(&config)
	));
	Ok(())
}

fn config_summary_json(config: &Config) -> serde_json::Value {
	json!({
		"status": "ok",
		"code": null,
		"valid": true,
		"path": config.path.display().to_string(),
		"onFailure": on_failure_label(config.on_failure),
		"entries": config.entries.len(),
		"rules": count_config_rules(config),
		"parallelGroups": count_config_groups(config),
		"error": null,
	})
}
