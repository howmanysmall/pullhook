import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { beforeAll, describe, expect, it } from "vitest";

import { commandFlags } from "../src/data/cli.ts";

const REPOSITORY_ROOT = fileURLToPath(new URL("../..", import.meta.url));

// Every command has these two, so no table lists them.
const UNLISTED_FLAGS = new Set(["--help", "--version"]);
const OPTION_LINE = /^ {2,}(?:-\w, )?(?<flag>--[a-z-]+)/gmu;
const BUILD_TIMEOUT = 600_000;

function compareText(left: string, right: string): number {
	return left.localeCompare(right);
}

function runCargo(parameters: ReadonlyArray<string>): string {
	return execFileSync("cargo", parameters, { cwd: REPOSITORY_ROOT, encoding: "utf8" });
}

function getHelpFlags(command: string): ReadonlyArray<string> {
	const subcommand = command === "pullhook" ? [] : [command];
	const help = runCargo(["run", "--quiet", "--locked", "--", ...subcommand, "--help"]);
	const flags = help.matchAll(OPTION_LINE).map(({ groups }) => groups?.flag ?? "");

	return [...flags].filter((flag) => !UNLISTED_FLAGS.has(flag)).toSorted(compareText);
}

describe("the command reference", () => {
	beforeAll(() => {
		runCargo(["build", "--quiet", "--locked"]);
	}, BUILD_TIMEOUT);

	it.for(Object.entries(commandFlags))("lists exactly the flags `%s --help` prints", ([command, flags]) => {
		expect(flags.map(({ flag }) => flag).toSorted(compareText)).toStrictEqual(getHelpFlags(command));
	});
});
