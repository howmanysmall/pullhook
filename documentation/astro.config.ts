import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";

import { REPOSITORY_URL, SITE_BASE, SITE_ORIGIN } from "./src/data/site.ts";
import { syntaxDarkTheme, syntaxLightTheme } from "./src/utilities/syntax-theme.ts";

export default defineConfig({
	base: SITE_BASE,
	integrations: [
		starlight({
			components: {
				Header: "./src/components/overrides/header.astro",
				PageTitle: "./src/components/overrides/page-title.astro",
			},
			credits: false,
			customCss: [
				"@fontsource-variable/ibm-plex-sans",
				"@fontsource-variable/newsreader/opsz.css",
				"@fontsource-variable/newsreader/opsz-italic.css",
				"@fontsource/ibm-plex-mono/400.css",
				"@fontsource/ibm-plex-mono/500.css",
				"./src/styles/palette.css",
				"./src/styles/custom.css",
			],
			description: "Run commands after git pull, but only when the pull touched the files they depend on.",
			editLink: { baseUrl: `${REPOSITORY_URL}/edit/main/documentation/` },
			expressiveCode: {
				styleOverrides: {
					borderColor: "var(--rule)",
					borderRadius: "0",
					borderWidth: "1px",
					codeFontFamily: "var(--font-mono)",
					frames: {
						editorActiveTabIndicatorTopColor: "var(--ink)",
						frameBoxShadowCssValue: "none",
						terminalBackground: "var(--well)",
						terminalTitlebarBackground: "var(--well)",
						terminalTitlebarBorderBottomColor: "var(--rule)",
						terminalTitlebarDotsOpacity: "0",
						terminalTitlebarForeground: "var(--ink-3)",
					},
					uiFontFamily: "var(--font-sans)",
				},
				themes: [syntaxLightTheme, syntaxDarkTheme],
			},
			favicon: "/favicon.svg",
			lastUpdated: true,
			sidebar: [
				{
					items: ["introduction", "install", "hook-setup", "first-run"],
					label: "Start",
				},
				{
					items: [
						"guide/changes",
						"guide/patterns",
						"guide/environment",
						"guide/output",
						"guide/package-managers",
					],
					label: "Guide",
				},
				{
					items: ["config", "config/reference"],
					label: "Config",
				},
				{
					items: [
						"reference/pullhook",
						"reference/run",
						"reference/validate",
						"reference/doctor",
						"reference/config",
						"reference/rules",
						"reference/schema",
						"reference/init",
						"reference/completion",
						"reference/json-output",
						"reference/exit-codes",
					],
					label: "Reference",
				},
				{
					items: [
						{ label: "Changelog", link: "/changelog/" },
						"upgrading",
						{ label: "Contributing", link: `${REPOSITORY_URL}/blob/main/CONTRIBUTING.md` },
					],
					label: "More",
				},
			],
			social: [{ href: REPOSITORY_URL, icon: "github", label: "GitHub" }],
			title: "pullhook",
		}),
	],
	site: SITE_ORIGIN,
	trailingSlash: "always",
});
