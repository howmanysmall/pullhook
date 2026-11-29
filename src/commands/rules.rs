//! The `rules` subcommand.

use std::collections::BTreeSet;

use anyhow::Result;
use serde_json::json;

use super::{
	count_config_groups, effective_render_mode, ensure_json_without_debug, load_config_from_cwd_for_output,
	on_failure_label,
};
use crate::cli::{RulesArgs, RulesKind};
use crate::config::{self, Config, Entry};
use crate::json_error::{UnknownSelectorError, print_json_error};
use crate::output::Renderer;

pub fn rules_command(args: &RulesArgs) -> Result<()> {
	ensure_json_without_debug(args.json, args.debug)?;

	let renderer = Renderer::new(effective_render_mode(args.render, args.no_color));
	let (_, _, config) = load_config_from_cwd_for_output(args.debug, args.config.as_deref(), args.json)?;
	let config = filter_config_rules_for_output(config, &args.rules, args.json)?;
	let config = filter_config_rules_by_search(config, args.search.as_deref());

	if args.json {
		outln!(
			"{}",
			serde_json::to_string_pretty(&config_rules_json(
				&config,
				args.kind,
				&args.rules,
				args.search.as_deref()
			))?
		);
		return Ok(());
	}

	renderer.render_message_stage(&format!("config: {}", config.path.display()));
	renderer.render_message_stage(&format!(
		"entries: {} | rules: {} | parallel groups: {}",
		config.entries.len(),
		count_config_rules_for_kind(&config, args.kind),
		count_config_groups_for_kind(&config, args.kind)
	));
	outln!();
	outln!("Rules");
	for entry in &config.entries {
		match entry {
			Entry::Rule(rule) => {
				if rules_kind_matches_rule(args.kind, rule) {
					render_config_rule_inventory(rule);
				}
			}
			Entry::Group(group) => render_config_group_inventory(group, args.kind),
		}
	}

	Ok(())
}

fn filter_config_rules_for_output(config: Config, selectors: &[String], json_output: bool) -> Result<Config> {
	match filter_config_rules(config, selectors) {
		Ok(config) => Ok(config),
		Err(error) => {
			if json_output {
				print_json_error(&error)?;
			}
			Err(error)
		}
	}
}

fn filter_config_rules(mut config: Config, selectors: &[String]) -> Result<Config> {
	if selectors.is_empty() {
		return Ok(config);
	}

	let available = collect_config_selectors(&config);
	let available_set = available.iter().map(String::as_str).collect::<BTreeSet<_>>();
	let requested = selectors.iter().map(String::as_str).collect::<BTreeSet<_>>();
	let unknown = selectors
		.iter()
		.filter(|selector| !available_set.contains(selector.as_str()))
		.cloned()
		.collect::<Vec<_>>();
	if !unknown.is_empty() {
		return Err(UnknownSelectorError::new(unknown, available, false).into());
	}

	config.entries = filter_config_entries_by_selectors(&config.entries, &requested);
	Ok(config)
}

fn filter_config_entries_by_selectors(entries: &[Entry], requested: &BTreeSet<&str>) -> Vec<Entry> {
	entries
		.iter()
		.filter_map(|entry| match entry {
			Entry::Rule(rule) if requested.contains(rule.name.as_str()) => Some(Entry::Rule(rule.clone())),
			Entry::Rule(_) => None,
			Entry::Group(group) if requested.contains(group.name.as_str()) => Some(Entry::Group(group.clone())),
			Entry::Group(group) => {
				let rules = group
					.rules
					.iter()
					.filter(|rule| requested.contains(rule.name.as_str()))
					.cloned()
					.collect::<Vec<_>>();
				(!rules.is_empty()).then(|| {
					Entry::Group(config::Group {
						name: group.name.clone(),
						jobs: group.jobs,
						rules,
						fail_text: group.fail_text.clone(),
					})
				})
			}
		})
		.collect()
}

fn filter_config_rules_by_search(mut config: Config, search: Option<&str>) -> Config {
	let Some(search) = search.map(str::to_ascii_lowercase) else {
		return config;
	};

	config.entries = filter_config_entries_by_search(&config.entries, &search);
	config
}

fn filter_config_entries_by_search(entries: &[Entry], search: &str) -> Vec<Entry> {
	entries
		.iter()
		.filter_map(|entry| match entry {
			Entry::Rule(rule) if config_rule_matches_search(rule, search) => Some(Entry::Rule(rule.clone())),
			Entry::Rule(_) => None,
			Entry::Group(group) if config_group_matches_search(group, search) => Some(Entry::Group(group.clone())),
			Entry::Group(group) => {
				let rules = group
					.rules
					.iter()
					.filter(|rule| config_rule_matches_search(rule, search))
					.cloned()
					.collect::<Vec<_>>();
				(!rules.is_empty()).then(|| {
					Entry::Group(config::Group {
						name: group.name.clone(),
						jobs: group.jobs,
						rules,
						fail_text: group.fail_text.clone(),
					})
				})
			}
		})
		.collect()
}

fn config_group_matches_search(group: &config::Group, search: &str) -> bool {
	text_matches_search(&group.name, search)
		|| group
			.fail_text
			.as_ref()
			.is_some_and(|fail_text| text_matches_search(fail_text.as_str(), search))
}

fn config_rule_matches_search(rule: &config::Rule, search: &str) -> bool {
	text_matches_search(&rule.name, search)
		|| text_matches_search(config_rule_kind_label(rule), search)
		|| rule
			.run
			.as_ref()
			.is_some_and(|command| text_matches_search(command, search))
		|| rule
			.changed
			.iter()
			.any(|pattern| text_matches_search(pattern.as_str(), search))
		|| rule
			.exclude
			.iter()
			.any(|pattern| text_matches_search(pattern.as_str(), search))
		|| rule
			.fail_text
			.as_ref()
			.is_some_and(|fail_text| text_matches_search(fail_text.as_str(), search))
}

fn text_matches_search(value: &str, search: &str) -> bool {
	value.to_ascii_lowercase().contains(search)
}

fn config_rules_json(
	config: &Config,
	kind: RulesKind,
	selectors: &[String],
	search: Option<&str>,
) -> serde_json::Value {
	let requested_selectors = selectors;
	let output_selectors = collect_rules_output_selectors(config, kind, requested_selectors, search);
	let commands = collect_config_rule_commands_for_kind(config, kind);
	let patterns = collect_config_rule_patterns_for_kind(config, kind);
	let exclude_patterns = collect_config_rule_exclude_patterns_for_kind(config, kind);
	let fail_text = collect_config_fail_text_for_kind(config, kind);
	let entries = config
		.entries
		.iter()
		.filter_map(|entry| config_rule_inventory_json(entry, kind))
		.collect::<Vec<_>>();
	let rules = count_config_rules_for_kind(config, kind);
	let parallel_groups = count_config_groups_for_kind(config, kind);
	let entry_count = entries.len();
	let selector_count = output_selectors.len();
	let command_count = commands.len();
	let pattern_count = patterns.len();
	let exclude_pattern_count = exclude_patterns.len();
	let fail_text_count = fail_text.len();

	json!({
		"status": "ok",
		"code": serde_json::Value::Null,
		"error": serde_json::Value::Null,
		"path": config.path.display().to_string(),
		"onFailure": on_failure_label(config.on_failure),
		"kind": rules_kind_label(kind),
		"filters": {
			"kind": rules_kind_label(kind),
			"rules": requested_selectors,
			"search": search,
		},
		"searchFields": ["name", "kind", "command", "changed", "exclude", "failText"],
		"selectors": output_selectors,
		"commands": commands,
		"patterns": patterns,
		"excludePatterns": exclude_patterns,
		"failText": fail_text,
		"entries": entries,
		"rules": rules,
		"parallelGroups": parallel_groups,
		"summary": {
			"entries": entry_count,
			"rules": rules,
			"parallelGroups": parallel_groups,
			"selectors": selector_count,
			"commands": command_count,
			"patterns": pattern_count,
			"excludePatterns": exclude_pattern_count,
			"failText": fail_text_count,
		},
	})
}

fn collect_rules_output_selectors(
	config: &Config,
	kind: RulesKind,
	selectors: &[String],
	search: Option<&str>,
) -> Vec<String> {
	if selectors.is_empty() {
		return search.map_or_else(
			|| collect_rule_selectors_for_kind(config, kind),
			|search| collect_rule_selectors_for_kind_and_search(config, kind, search),
		);
	}

	let available = collect_rule_selectors_for_kind(config, kind)
		.into_iter()
		.collect::<BTreeSet<_>>();
	selectors
		.iter()
		.filter(|selector| available.contains(selector.as_str()))
		.cloned()
		.collect::<BTreeSet<_>>()
		.into_iter()
		.collect()
}

fn config_rule_inventory_json(entry: &Entry, kind: RulesKind) -> Option<serde_json::Value> {
	match entry {
		Entry::Rule(rule) if rules_kind_matches_rule(kind, rule) => Some(json!({
			"type": "rule",
			"name": rule.name,
			"kind": if rule.install { "install" } else { "run" },
			"changed": rule.changed.iter().map(config::Pattern::as_str).collect::<Vec<_>>(),
			"exclude": rule.exclude.iter().map(config::Pattern::as_str).collect::<Vec<_>>(),
			"command": rule.run,
			"runIfBaseMissing": rule.run_if_base_missing,
			"failText": rule.fail_text.as_ref().map(config::FailText::as_str),
		})),
		Entry::Rule(_) => None,
		Entry::Group(group) if kind == RulesKind::All || kind == RulesKind::Group => Some(json!({
			"type": "group",
			"name": group.name,
			"jobs": group.jobs,
			"failText": group.fail_text.as_ref().map(config::FailText::as_str),
			"rules": group.rules.iter().map(|rule| json!({
				"name": rule.name,
				"kind": if rule.install { "install" } else { "run" },
				"changed": rule.changed.iter().map(config::Pattern::as_str).collect::<Vec<_>>(),
				"exclude": rule.exclude.iter().map(config::Pattern::as_str).collect::<Vec<_>>(),
				"command": rule.run,
				"runIfBaseMissing": rule.run_if_base_missing,
				"failText": rule.fail_text.as_ref().map(config::FailText::as_str),
			})).collect::<Vec<_>>(),
		})),
		Entry::Group(group) => {
			let rules = group
				.rules
				.iter()
				.filter(|rule| rules_kind_matches_rule(kind, rule))
				.map(|rule| {
					json!({
						"name": rule.name,
						"kind": if rule.install { "install" } else { "run" },
						"changed": rule.changed.iter().map(config::Pattern::as_str).collect::<Vec<_>>(),
						"exclude": rule.exclude.iter().map(config::Pattern::as_str).collect::<Vec<_>>(),
						"command": rule.run,
						"runIfBaseMissing": rule.run_if_base_missing,
						"failText": rule.fail_text.as_ref().map(config::FailText::as_str),
					})
				})
				.collect::<Vec<_>>();
			if rules.is_empty() {
				None
			} else {
				Some(json!({
					"type": "group",
					"name": group.name,
					"jobs": group.jobs,
					"failText": group.fail_text.as_ref().map(config::FailText::as_str),
					"rules": rules,
				}))
			}
		}
	}
}

fn count_config_rules_for_kind(config: &Config, kind: RulesKind) -> usize {
	config
		.entries
		.iter()
		.map(|entry| match entry {
			Entry::Rule(rule) => usize::from(rules_kind_matches_rule(kind, rule)),
			Entry::Group(group) => group
				.rules
				.iter()
				.filter(|rule| rules_kind_matches_rule(kind, rule))
				.count(),
		})
		.sum()
}

fn collect_rule_selectors_for_kind(config: &Config, kind: RulesKind) -> Vec<String> {
	let mut selectors = BTreeSet::new();
	for entry in &config.entries {
		match entry {
			Entry::Rule(rule) => {
				if rules_kind_matches_rule(kind, rule) {
					selectors.insert(rule.name.clone());
				}
			}
			Entry::Group(group) => {
				if kind == RulesKind::All || kind == RulesKind::Group {
					selectors.insert(group.name.clone());
				}
				for rule in &group.rules {
					if rules_kind_matches_rule(kind, rule) {
						selectors.insert(rule.name.clone());
					}
				}
			}
		}
	}
	selectors.into_iter().collect()
}

fn collect_rule_selectors_for_kind_and_search(config: &Config, kind: RulesKind, search: &str) -> Vec<String> {
	let search = search.to_ascii_lowercase();
	let mut selectors = BTreeSet::new();
	for entry in &config.entries {
		match entry {
			Entry::Rule(rule) => {
				if rules_kind_matches_rule(kind, rule) && config_rule_matches_search(rule, &search) {
					selectors.insert(rule.name.clone());
				}
			}
			Entry::Group(group) => {
				if (kind == RulesKind::All || kind == RulesKind::Group) && config_group_matches_search(group, &search) {
					selectors.insert(group.name.clone());
				}
				for rule in &group.rules {
					if rules_kind_matches_rule(kind, rule) && config_rule_matches_search(rule, &search) {
						selectors.insert(rule.name.clone());
					}
				}
			}
		}
	}
	selectors.into_iter().collect()
}

fn collect_config_selectors(config: &Config) -> Vec<String> {
	collect_rule_selectors_for_kind(config, RulesKind::All)
}

fn collect_config_rule_commands_for_kind(config: &Config, kind: RulesKind) -> Vec<&str> {
	let mut commands = Vec::new();
	for entry in &config.entries {
		match entry {
			Entry::Rule(rule) => collect_config_rule_command_for_kind(rule, kind, &mut commands),
			Entry::Group(group) => {
				for rule in &group.rules {
					collect_config_rule_command_for_kind(rule, kind, &mut commands);
				}
			}
		}
	}
	commands
}

fn collect_config_rule_patterns_for_kind(config: &Config, kind: RulesKind) -> Vec<&str> {
	let mut patterns = Vec::new();
	for entry in &config.entries {
		match entry {
			Entry::Rule(rule) => collect_config_rule_patterns_for_rule_kind(rule, kind, &mut patterns),
			Entry::Group(group) => {
				for rule in &group.rules {
					collect_config_rule_patterns_for_rule_kind(rule, kind, &mut patterns);
				}
			}
		}
	}
	patterns
}

fn collect_config_rule_exclude_patterns_for_kind(config: &Config, kind: RulesKind) -> Vec<&str> {
	let mut patterns = Vec::new();
	for entry in &config.entries {
		match entry {
			Entry::Rule(rule) => collect_config_rule_exclude_patterns_for_rule_kind(rule, kind, &mut patterns),
			Entry::Group(group) => {
				for rule in &group.rules {
					collect_config_rule_exclude_patterns_for_rule_kind(rule, kind, &mut patterns);
				}
			}
		}
	}
	patterns
}

fn collect_config_fail_text_for_kind(config: &Config, kind: RulesKind) -> Vec<&str> {
	let mut fail_text = Vec::new();
	for entry in &config.entries {
		match entry {
			Entry::Rule(rule) => collect_config_rule_fail_text_for_kind(rule, kind, &mut fail_text),
			Entry::Group(group) => {
				if (kind == RulesKind::All || kind == RulesKind::Group)
					&& let Some(group_fail_text) = group.fail_text.as_ref()
				{
					fail_text.push(group_fail_text.as_str());
				}
				for rule in &group.rules {
					collect_config_rule_fail_text_for_kind(rule, kind, &mut fail_text);
				}
			}
		}
	}
	fail_text
}

fn collect_config_rule_patterns_for_rule_kind<'a>(
	rule: &'a config::Rule,
	kind: RulesKind,
	patterns: &mut Vec<&'a str>,
) {
	if rules_kind_matches_rule(kind, rule) {
		patterns.extend(rule.changed.iter().map(config::Pattern::as_str));
	}
}

fn collect_config_rule_exclude_patterns_for_rule_kind<'a>(
	rule: &'a config::Rule,
	kind: RulesKind,
	patterns: &mut Vec<&'a str>,
) {
	if rules_kind_matches_rule(kind, rule) {
		patterns.extend(rule.exclude.iter().map(config::Pattern::as_str));
	}
}

fn collect_config_rule_fail_text_for_kind<'a>(rule: &'a config::Rule, kind: RulesKind, fail_text: &mut Vec<&'a str>) {
	if rules_kind_matches_rule(kind, rule)
		&& let Some(rule_fail_text) = rule.fail_text.as_ref()
	{
		fail_text.push(rule_fail_text.as_str());
	}
}

fn collect_config_rule_command_for_kind<'a>(rule: &'a config::Rule, kind: RulesKind, commands: &mut Vec<&'a str>) {
	if rules_kind_matches_rule(kind, rule)
		&& let Some(command) = rule.run.as_deref()
	{
		commands.push(command);
	}
}

fn render_config_rule_inventory(rule: &config::Rule) {
	outln!("[rule] {}", rule.name);
	outln!("kind: {}", if rule.install { "install" } else { "run" });
	render_rule_patterns(rule, "");
	if let Some(command) = &rule.run {
		outln!("command: {command}");
	}
	if rule.run_if_base_missing {
		outln!("runIfBaseMissing: true");
	}
	render_fail_text(rule.fail_text.as_ref(), "");
	outln!();
}

fn render_config_group_inventory(group: &config::Group, kind: RulesKind) {
	if kind == RulesKind::Group {
		outln!("[group] {}", group.name);
		match group.jobs {
			Some(jobs) => outln!("jobs: {jobs}"),
			None => outln!("jobs: default"),
		}
		render_fail_text(group.fail_text.as_ref(), "");
		outln!();
		return;
	}

	let rules = group
		.rules
		.iter()
		.filter(|rule| rules_kind_matches_rule(kind, rule))
		.collect::<Vec<_>>();
	if rules.is_empty() {
		return;
	}

	outln!("[group] {}", group.name);
	match group.jobs {
		Some(jobs) => outln!("jobs: {jobs}"),
		None => outln!("jobs: default"),
	}
	render_fail_text(group.fail_text.as_ref(), "");
	for rule in rules {
		outln!("- {}", rule.name);
		outln!("  kind: {}", if rule.install { "install" } else { "run" });
		render_rule_patterns(rule, "  ");
		if let Some(command) = &rule.run {
			outln!("  command: {command}");
		}
		if rule.run_if_base_missing {
			outln!("  runIfBaseMissing: true");
		}
		render_fail_text(rule.fail_text.as_ref(), "  ");
	}
	outln!();
}

fn render_rule_patterns(rule: &config::Rule, indent: &str) {
	if !rule.changed.is_empty() {
		outln!("{indent}changed: {}", render_pattern_list(&rule.changed));
	}
	if !rule.exclude.is_empty() {
		outln!("{indent}exclude: {}", render_pattern_list(&rule.exclude));
	}
}

fn render_fail_text(fail_text: Option<&config::FailText>, indent: &str) {
	if let Some(fail_text) = fail_text {
		outln!("{indent}failText: {}", fail_text.as_str());
	}
}

fn render_pattern_list(patterns: &[config::Pattern]) -> String {
	patterns
		.iter()
		.map(config::Pattern::as_str)
		.collect::<Vec<_>>()
		.join(", ")
}

fn count_config_groups_for_kind(config: &Config, kind: RulesKind) -> usize {
	if kind != RulesKind::All && kind != RulesKind::Group {
		return 0;
	}
	count_config_groups(config)
}

const fn rules_kind_matches_rule(kind: RulesKind, rule: &config::Rule) -> bool {
	match kind {
		RulesKind::All | RulesKind::Rule => true,
		RulesKind::Group => false,
		RulesKind::Run => !rule.install,
		RulesKind::Install => rule.install,
	}
}

const fn config_rule_kind_label(rule: &config::Rule) -> &'static str {
	if rule.install { "install" } else { "run" }
}

const fn rules_kind_label(kind: RulesKind) -> &'static str {
	match kind {
		RulesKind::All => "all",
		RulesKind::Rule => "rule",
		RulesKind::Group => "group",
		RulesKind::Run => "run",
		RulesKind::Install => "install",
	}
}
