import schema from "../../../schema.json";

interface SchemaNode {
	readonly $ref?: string;
	readonly default?: boolean | string;
	readonly enum?: ReadonlyArray<string>;
	readonly items?: SchemaNode;
	readonly type?: string;
}

interface SchemaObject {
	readonly properties: Readonly<Record<string, SchemaNode>>;
	readonly required: ReadonlyArray<string>;
}

export type ConfigObject = "group" | "root" | "rule";

export interface ConfigField {
	readonly name: string;
	readonly description: string;
	readonly fallback: string;
	readonly isRequired: boolean;
	readonly type: string;
}

const OBJECTS: Readonly<Record<ConfigObject, SchemaObject>> = {
	group: schema.$defs.group,
	root: schema,
	rule: schema.$defs.rule,
};

const REFERENCE_TYPES = new Map([
	["#/$defs/entry", "rule or group"],
	["#/$defs/patternList", "string or list of strings"],
	["#/$defs/rule", "rule"],
]);

// The schema carries no prose, so it lives here. A property without a
// description fails the build.
const DESCRIPTIONS: Readonly<Record<ConfigObject, Readonly<Record<string, string>>>> = {
	group: {
		name: "Selector for --rule, and the label in output.",
		failText: "Printed when the group fails.",
		jobs: "How many of the group's rules run at once, capped at the number of rules.",
		parallel: "The rules that run concurrently.",
	},
	root: {
		$schema: "Points editors at the JSON Schema.",
		onFailure: "Whether later entries still run after one fails.",
		rules: "Rules and parallel groups, run in order.",
	},
	rule: {
		name: "Selector for --rule, and the label in output.",
		changed: "Globs that make the rule run. Entries starting with ! exclude. Required unless install is true.",
		exclude: "Globs that stop a changed path from counting.",
		failText: "Printed when the rule fails.",
		install: "Run the detected package manager's install when its files change.",
		run: "Command to run from the repository root. Required unless install is true.",
		runIfBaseMissing: "Run the rule when there is no diff base, as in a fresh clone.",
	},
};

function describeType(node: SchemaNode): string {
	if (node.enum !== undefined) return node.enum.join(" or ");

	if (node.$ref !== undefined) {
		const referenced = REFERENCE_TYPES.get(node.$ref);
		if (referenced === undefined) {
			throw new Error(`schema.json uses an undocumented reference: ${node.$ref}`);
		}

		return referenced;
	}

	if (node.items !== undefined) return `list of ${describeType(node.items)} entries`;

	if (node.type === undefined) {
		throw new Error("schema.json has a property without a type");
	}

	return node.type;
}

/**
 * Lists the fields of one config object as `schema.json` defines them.
 *
 * @param object - The top level, a rule, or a parallel group.
 * @returns One row per property, in schema order.
 */
export function getConfigFields(object: ConfigObject): ReadonlyArray<ConfigField> {
	const { properties, required } = OBJECTS[object];

	return Object.entries(properties).map(([name, node]) => {
		const description = DESCRIPTIONS[object][name];
		if (description === undefined) {
			throw new Error(`Describe the ${object} config field "${name}"`);
		}

		return {
			name,
			description,
			fallback: node.default === undefined ? "none" : String(node.default),
			isRequired: required.includes(name),
			type: describeType(node),
		};
	});
}
