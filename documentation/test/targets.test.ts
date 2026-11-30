import { describe, expect, it } from "vitest";

import { describeTargets } from "../src/data/targets.ts";

// biome-ignore lint/nursery/useValidTestTitle: isentinel-lint asks for the function itself as the title.
describe(describeTargets, () => {
	it("groups architectures under each operating system", () => {
		expect(describeTargets(["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-musl"])).toBe(
			"macOS (aarch64, x86_64) and Linux (x86_64)",
		);
	});
});
