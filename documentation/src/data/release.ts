import { parseTOML } from "confbox";

import cargoManifest from "../../../Cargo.toml?raw";
import distanceWorkspaceToml from "../../../dist-workspace.toml?raw";
import { describeTargets } from "./targets.ts";

interface CargoManifest {
	readonly package: { readonly version: string };
}

interface WorkspaceManifest {
	readonly dist: { readonly targets: ReadonlyArray<string> };
}

const { targets } = parseTOML<WorkspaceManifest>(distanceWorkspaceToml).dist;

/** The version in `Cargo.toml` when the site was built. */
export const { version } = parseTOML<CargoManifest>(cargoManifest).package;

/** How many targets cargo-dist builds a release for. */
export const targetCount = targets.length;

/** The same targets, spelled out by operating system. */
export const targetSummary = describeTargets(targets);
