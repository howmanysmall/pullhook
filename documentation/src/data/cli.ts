/** One flag of a pullhook command, as its reference table shows it. */
export interface CliFlag {
	readonly description: string;
	readonly fallback?: string;
	readonly flag: string;
	readonly short?: string;
	readonly value?: string;
}

const config: CliFlag = {
	description: "Load this config instead of discovering one at the repository root",
	fallback: "discovered",
	flag: "--config",
	value: "<path>",
};
const base: CliFlag = {
	description: "Diff against this revision",
	fallback: "automatic",
	flag: "--base",
	value: "<rev>",
};
const hook: CliFlag = {
	description: "Skip unless the git hook (post-merge or post-rewrite) brought in commits",
	fallback: "off",
	flag: "--hook",
	value: "<name>",
};
const jobs: CliFlag = {
	description: "Max concurrent jobs",
	fallback: "min(CPUs, 8)",
	flag: "--jobs",
	value: "<n>",
};
const dryRun: CliFlag = { description: "Print the planned commands and exit", fallback: "off", flag: "--dry-run" };
const json: CliFlag = { description: "Print one JSON document instead of text", fallback: "off", flag: "--json" };

const display: ReadonlyArray<CliFlag> = [
	{ description: "Enable debug logging, written to stderr", fallback: "off", flag: "--debug", short: "-d" },
	{ description: "ANSI styling: auto, always, or never", fallback: "auto", flag: "--render", value: "<mode>" },
	{ description: "Disable ANSI styling", fallback: "off", flag: "--no-color" },
];

const evaluationInput: ReadonlyArray<CliFlag> = [
	config,
	base,
	{ description: "Evaluate as if this file changed; repeatable", flag: "--changed-file", value: "<path>" },
	{
		description: "Read changed paths from a file, one per line (- for stdin)",
		flag: "--changed-files-file",
		value: "<path>",
	},
	{ description: "Read changed paths from stdin, one per line", fallback: "off", flag: "--changed-files-stdin" },
];

const ruleSelection: ReadonlyArray<CliFlag> = [
	{ description: "Show skipped rules as well as matched ones", fallback: "off", flag: "--all-matches" },
	{ description: "Exit non-zero when no rule matches", fallback: "off", flag: "--require-match" },
	{
		description: "Only these rules or parallel groups; repeatable",
		fallback: "all",
		flag: "--rule",
		value: "<name>",
	},
];

const generatedCheck: ReadonlyArray<CliFlag> = [
	{ description: "Fail when the --output file is out of date", fallback: "off", flag: "--check" },
	{ description: "Print the --check result as JSON", fallback: "off", flag: "--json" },
	{ description: "Print nothing when --check passes", fallback: "off", flag: "--quiet" },
];

/**
 * Every command's flags, keyed by subcommand; `pullhook` is the form without
 * one.
 */
export const commandFlags = {
	completion: [
		{
			description: "Write the script to a file",
			fallback: "stdout",
			flag: "--output",
			value: "<path>",
		},
		...generatedCheck,
	],
	config: [
		config,
		json,
		{ description: "Exit non-zero if the config file does not exist", fallback: "off", flag: "--require-existing" },
		...display,
	],
	doctor: [
		config,
		json,
		{ description: "Print nothing when every check passes", fallback: "off", flag: "--quiet" },
		{ description: "Exit non-zero on warnings as well as errors", fallback: "off", flag: "--strict" },
		...display,
	],
	explain: [...evaluationInput, ...ruleSelection, json, ...display],
	init: [
		{ description: "json, jsonc, yaml, or toml", fallback: "json", flag: "--format", value: "<format>" },
		{ description: "Print the starter config instead of writing it", fallback: "off", flag: "--stdout" },
		{ description: "Write to this path", fallback: "repo root", flag: "--output", value: "<path>" },
		{ description: "Print what would be written, without writing", fallback: "off", flag: "--dry-run" },
		json,
		{ description: "Overwrite an existing config in place", fallback: "off", flag: "--force" },
		...display,
	],
	pullhook: [
		{ description: "Glob that changed files must match", flag: "--pattern", short: "-p", value: "<glob>" },
		{ description: "Command to run in each matched directory", flag: "--command", short: "-c", value: "<command>" },
		{
			description: "npm script to run in each matched directory",
			flag: "--script",
			short: "-s",
			value: "<script>",
		},
		{
			description: "Detect the package manager and run its install once",
			fallback: "off",
			flag: "--install",
			short: "-i",
		},
		{ description: "Message to print when anything matches", flag: "--message", short: "-m", value: "<message>" },
		{ description: "Run once, from the repository root", fallback: "per directory", flag: "--once", short: "-o" },
		base,
		jobs,
		{ description: "Run --command through a shell", fallback: "off", flag: "--shell" },
		dryRun,
		json,
		hook,
		...display,
	],
	rules: [
		config,
		{ description: "Print the inventory as JSON", fallback: "off", flag: "--json" },
		{ description: "all, rule, group, run, or install", fallback: "all", flag: "--kind", value: "<kind>" },
		{
			description: "Only these rules or parallel groups; repeatable",
			fallback: "all",
			flag: "--rule",
			value: "<name>",
		},
		{ description: "Only entries whose fields contain this text", flag: "--search", value: "<text>" },
		...display,
	],
	run: [
		...evaluationInput,
		hook,
		jobs,
		dryRun,
		json,
		{ description: "Print only failures", fallback: "off", flag: "--quiet" },
		...ruleSelection,
		...display,
	],
	schema: [
		{ description: "Write the schema to a file", fallback: "stdout", flag: "--output", value: "<path>" },
		...generatedCheck,
	],
	validate: [
		config,
		json,
		{ description: "Print nothing when the config is valid", fallback: "off", flag: "--quiet" },
		...display,
	],
} satisfies Readonly<Record<string, ReadonlyArray<CliFlag>>>;

export type CommandName = keyof typeof commandFlags;
