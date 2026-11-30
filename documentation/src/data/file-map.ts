/** One directory in the home page's example pull. */
export interface ChangedDirectory {
	readonly directory: string;
	/**
	 * One entry per changed path, in pull order; `true` when it matched a glob.
	 */
	readonly paths: ReadonlyArray<boolean>;
}

/** An illustrative pull, not a measurement of any real repository. */
export const examplePull: ReadonlyArray<ChangedDirectory> = [
	{ directory: "apps/web", paths: [false, true, false, true] },
	{ directory: "packages/api", paths: [true, true, true] },
	{ directory: "packages/ui", paths: [false, false, true, true] },
	{ directory: "docs", paths: [false] },
];

const allPaths = examplePull.flatMap(({ paths }) => paths);

export const examplePullTotals = {
	changed: allPaths.length,
	directoriesRun: examplePull.filter(({ paths }) => paths.includes(true)).length,
	matched: allPaths.filter(Boolean).length,
};
