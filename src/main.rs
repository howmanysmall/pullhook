//! Pullhook CLI entry point.

#[macro_use]
mod stdio;

mod cli;
mod command_env;
mod commands;
mod config;
mod error;
mod git;
mod hook;
mod json_error;
mod matcher;
mod output;
mod pm;
mod runner;

use clap::Parser;
use tracing_subscriber::EnvFilter;

use crate::cli::{Cli, Commands};
use crate::commands::{
	completion_command, config_command, doctor_command, explain_config_command, init_config_command, rules_command,
	run_config_command, run_legacy, schema_command, validate_config_command,
};

fn main() {
	let cli = Cli::parse();

	let result = match cli.command.as_ref() {
		Some(Commands::Completion(args)) => completion_command(args),
		Some(Commands::Run(args)) => {
			init_tracing(args.debug);
			run_config_command(args)
		}
		Some(Commands::Explain(args)) => {
			init_tracing(args.debug);
			explain_config_command(args)
		}
		Some(Commands::Validate(args)) => {
			init_tracing(args.debug);
			validate_config_command(args)
		}
		Some(Commands::Doctor(args)) => {
			init_tracing(args.debug);
			doctor_command(args)
		}
		Some(Commands::Config(args)) => {
			init_tracing(args.debug);
			config_command(args)
		}
		Some(Commands::Rules(args)) => {
			init_tracing(args.debug);
			rules_command(args)
		}
		Some(Commands::Schema(args)) => {
			init_tracing(false);
			schema_command(args)
		}
		Some(Commands::Init(args)) => {
			init_tracing(args.debug);
			init_config_command(args)
		}
		None => {
			init_tracing(cli.run.debug);
			run_legacy(&cli.run)
		}
	};

	if let Err(error) = result {
		errln!("error: {error:#}");
		std::process::exit(1);
	}
}

fn init_tracing(debug_enabled: bool) {
	if !debug_enabled && std::env::var_os("RUST_LOG").is_none() {
		return;
	}

	let fallback = if debug_enabled { "debug" } else { "error" };
	let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(fallback));

	// Logs go to stderr so `--debug` never corrupts stdout that a script or pipe is reading.
	tracing_subscriber::fmt()
		.with_writer(std::io::stderr)
		.with_env_filter(filter)
		.with_target(debug_enabled)
		.with_level(debug_enabled)
		.without_time()
		.init();
}
