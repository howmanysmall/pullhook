const SYSTEM_NAMES: ReadonlyArray<readonly [fragment: string, name: string]> = [
	["apple-darwin", "macOS"],
	["linux", "Linux"],
	["windows", "Windows"],
];

/**
 * Describes Rust target triples as architectures grouped by operating system.
 *
 * @param targets - Target triples such as `aarch64-apple-darwin`.
 * @returns A phrase such as `macOS (aarch64, x86_64) and Windows (x86_64)`.
 */
export function describeTargets(targets: ReadonlyArray<string>): string {
	const systems: Array<string> = [];

	for (const [fragment, name] of SYSTEM_NAMES) {
		const architectures: Array<string> = [];
		for (const target of targets) {
			if (target.includes(fragment)) {
				architectures.push(target.slice(0, target.indexOf("-")));
			}
		}

		if (architectures.length > 0) {
			systems.push(`${name} (${architectures.join(", ")})`);
		}
	}

	return new Intl.ListFormat("en", { style: "long", type: "conjunction" }).format(systems);
}
