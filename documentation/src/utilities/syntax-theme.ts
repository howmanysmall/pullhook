import type { ThemeRegistration } from "shiki";

interface SyntaxTones {
	readonly comment: string;
	readonly ink: string;
	readonly string: string;
	readonly well: string;
}

/**
 * Code stays in ink so a terminal transcript never reads as a measurement: the
 * data colors belong to the file map alone. Keep the tones in step with
 * `custom.css`.
 *
 * @param name - The Shiki theme name.
 * @param type - Whether the theme is for the light or dark scheme.
 * @param tones - The colors for each token kind.
 * @returns A Shiki theme registration.
 */
function createSyntaxTheme(name: string, type: "dark" | "light", tones: SyntaxTones): ThemeRegistration {
	return {
		name,
		colors: { "editor.background": tones.well, "editor.foreground": tones.ink },
		settings: [
			{ settings: { foreground: tones.ink } },
			{
				scope: ["comment", "punctuation.definition.comment"],
				settings: { fontStyle: "italic", foreground: tones.comment },
			},
			{
				// Unquoted shell arguments are strings to Shiki, so only quoted
				// ones dim.
				scope: ["string.quoted", "punctuation.definition.string"],
				settings: { foreground: tones.string },
			},
		],
		type,
	};
}

export const syntaxLightTheme = createSyntaxTheme("pullhook-light", "light", {
	comment: "#6b7079",
	ink: "#1a1c20",
	string: "#555a63",
	well: "#ffffff",
});

export const syntaxDarkTheme = createSyntaxTheme("pullhook-dark", "dark", {
	comment: "#8c9199",
	ink: "#eeeeec",
	string: "#a9adb4",
	well: "#171a1d",
});
