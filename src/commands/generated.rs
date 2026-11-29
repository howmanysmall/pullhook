//! The `schema` and `completion` subcommands.

use std::io::Write as _;

use anyhow::{Context, Result, anyhow};
use clap::ValueEnum;
use serde_json::json;

use crate::cli::{Cli, CompletionArgs, SchemaArgs};
use crate::config;

pub fn completion_command(args: &CompletionArgs) -> Result<()> {
	match &args.output {
		Some(path) => {
			let completion = Cli::completion_string(args.shell);
			if args.check {
				return check_completion_output(path, args.shell, &completion, args.json, args.quiet);
			}

			if let Some(parent) = path.parent()
				&& !parent.as_os_str().is_empty()
			{
				std::fs::create_dir_all(parent)
					.with_context(|| format!("failed to create completion output directory `{}`", parent.display()))?;
			}
			let mut file = std::fs::File::create(path)
				.with_context(|| format!("failed to create completion output file `{}`", path.display()))?;
			file.write_all(completion.as_bytes())
				.with_context(|| format!("failed to write completion output file `{}`", path.display()))?;
			file.flush()
				.with_context(|| format!("failed to flush completion output file `{}`", path.display()))?;
		}
		None => Cli::write_completion(args.shell, &mut std::io::stdout()),
	}

	Ok(())
}

fn check_completion_output(
	path: &std::path::Path,
	shell: clap_complete::Shell,
	expected_completion: &str,
	json_output: bool,
	quiet: bool,
) -> Result<()> {
	let shell_label = completion_shell_label(shell);
	let existing_completion = match std::fs::read_to_string(path) {
		Ok(completion) => completion,
		Err(error) => {
			if json_output {
				outln!(
					"{}",
					serde_json::to_string_pretty(&generated_file_check_json(
						path,
						Some(&shell_label),
						false,
						false,
						Some(&format!("failed to read completion file: {error}")),
						&completion_check_details(path, &shell_label),
					))?
				);
			}
			return Err(anyhow!("failed to read completion file `{}`: {error}", path.display()));
		}
	};
	let matches = existing_completion == expected_completion;
	if json_output {
		let error = if matches {
			None
		} else {
			Some("completion output is out of date")
		};
		let details = error.map_or_else(Vec::new, |_| completion_check_details(path, &shell_label));
		outln!(
			"{}",
			serde_json::to_string_pretty(&generated_file_check_json(
				path,
				Some(&shell_label),
				true,
				matches,
				error,
				&details,
			))?
		);
	}
	if matches {
		if !json_output && !quiet {
			outln!("completion up to date: {}", path.display());
		}
		return Ok(());
	}

	Err(anyhow!(
		"completion out of date: {} (rerun `pullhook completion {} --output {}`)",
		path.display(),
		shell_label,
		path.display()
	))
}

pub fn schema_command(args: &SchemaArgs) -> Result<()> {
	if let Some(path) = args.output.as_deref() {
		if args.check {
			return check_schema_output(path, args.json, args.quiet);
		}

		if let Some(parent) = path.parent()
			&& !parent.as_os_str().is_empty()
		{
			std::fs::create_dir_all(parent)
				.with_context(|| format!("failed to create schema directory `{}`", parent.display()))?;
		}
		std::fs::write(path, config::CONFIG_SCHEMA_JSON)
			.with_context(|| format!("failed to write schema `{}`", path.display()))?;
		return Ok(());
	}

	out!("{}", config::CONFIG_SCHEMA_JSON);
	Ok(())
}

/// Compare as JSON values, not bytes, so a JSON formatter re-indenting or re-sorting keys is not "out of date".
fn schema_matches(existing_schema: &str) -> bool {
	let Ok(existing) = serde_json::from_str::<serde_json::Value>(existing_schema) else {
		return false;
	};
	serde_json::from_str::<serde_json::Value>(config::CONFIG_SCHEMA_JSON).is_ok_and(|expected| existing == expected)
}

fn check_schema_output(path: &std::path::Path, json_output: bool, quiet: bool) -> Result<()> {
	let existing_schema = match std::fs::read_to_string(path) {
		Ok(schema) => schema,
		Err(error) => {
			if json_output {
				outln!(
					"{}",
					serde_json::to_string_pretty(&schema_check_json(
						path,
						false,
						false,
						Some(&format!("failed to read schema file: {error}")),
						&schema_check_details(path),
					))?
				);
			}
			return Err(anyhow!("failed to read schema file `{}`: {error}", path.display()));
		}
	};
	let matches = schema_matches(&existing_schema);
	if json_output {
		let error = if matches {
			None
		} else {
			Some("schema output is out of date")
		};
		let details = error.map_or_else(Vec::new, |_| schema_check_details(path));
		outln!(
			"{}",
			serde_json::to_string_pretty(&schema_check_json(path, true, matches, error, &details))?
		);
	}
	if matches {
		if !json_output && !quiet {
			outln!("schema up to date: {}", path.display());
		}
		return Ok(());
	}

	Err(anyhow!(
		"schema out of date: {} (rerun `pullhook schema --output {}`)",
		path.display(),
		path.display()
	))
}

fn schema_check_json(
	path: &std::path::Path,
	exists: bool,
	matches: bool,
	error: Option<&str>,
	details: &[String],
) -> serde_json::Value {
	json!({
		"status": if error.is_some() { "error" } else { "ok" },
		"code": generated_file_check_code("schema", exists, matches, error),
		"error": error,
		"path": path.display().to_string(),
		"exists": exists,
		"matches": matches,
		"details": details,
	})
}

fn generated_file_check_json(
	path: &std::path::Path,
	shell: Option<&str>,
	exists: bool,
	matches: bool,
	error: Option<&str>,
	details: &[String],
) -> serde_json::Value {
	json!({
		"status": if error.is_some() { "error" } else { "ok" },
		"code": generated_file_check_code("completion", exists, matches, error),
		"error": error,
		"path": path.display().to_string(),
		"shell": shell,
		"exists": exists,
		"matches": matches,
		"details": details,
	})
}

fn generated_file_check_code(
	kind: &'static str,
	exists: bool,
	matches: bool,
	error: Option<&str>,
) -> serde_json::Value {
	if error.is_none() {
		return serde_json::Value::Null;
	}

	let suffix = if !exists {
		"missing"
	} else if !matches {
		"out_of_date"
	} else {
		"error"
	};

	format!("{kind}_{suffix}").into()
}

fn schema_check_details(path: &std::path::Path) -> Vec<String> {
	vec![format!("rerun `pullhook schema --output {}`", path.display())]
}

fn completion_check_details(path: &std::path::Path, shell: &str) -> Vec<String> {
	vec![format!(
		"rerun `pullhook completion {shell} --output {}`",
		path.display()
	)]
}

fn completion_shell_label(shell: clap_complete::Shell) -> String {
	shell
		.to_possible_value()
		.map_or_else(|| "unknown".to_owned(), |value| value.get_name().to_owned())
}
