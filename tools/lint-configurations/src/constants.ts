export const baseIgnores = [
	"**/*.{js,cjs,mjs}",
	".mise/**",
	".github/workflows/release.yml",
	"schema.json",
	"target/**",
	"tests/**",
] satisfies ReadonlyArray<string>;

export const projectType: "app" | "game" | "package" = "package";
