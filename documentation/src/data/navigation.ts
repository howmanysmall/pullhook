/** A header link and the path prefixes that count as being inside it. */
export interface HeaderLink {
	readonly label: string;
	readonly path: string;
	readonly sections: ReadonlyArray<string>;
}

export const headerLinks: ReadonlyArray<HeaderLink> = [
	{
		label: "Guide",
		path: "/guide/changes/",
		sections: ["/introduction/", "/install/", "/hook-setup/", "/first-run/", "/guide/"],
	},
	{ label: "Reference", path: "/reference/pullhook/", sections: ["/reference/"] },
	{ label: "Config", path: "/config/", sections: ["/config/"] },
	{ label: "Changelog", path: "/changelog/", sections: ["/changelog/", "/upgrading/"] },
];
