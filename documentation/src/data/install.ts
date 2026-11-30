import { REPOSITORY_URL } from "./site.ts";

const RELEASE_DOWNLOAD = `${REPOSITORY_URL}/releases/latest/download`;

export interface InstallMethod {
	readonly command: string;
	readonly label: string;
	readonly language: string;
}

/** Every supported way to install pullhook, in the order the tabs show them. */
export const installMethods: ReadonlyArray<InstallMethod> = [
	{
		command: `curl --proto '=https' --tlsv1.2 -LsSf ${RELEASE_DOWNLOAD}/pullhook-installer.sh | sh`,
		label: "Shell",
		language: "bash",
	},
	{
		command: `irm ${RELEASE_DOWNLOAD}/pullhook-installer.ps1 | iex`,
		label: "PowerShell",
		language: "powershell",
	},
	{ command: "mise use -g github:howmanysmall/pullhook", label: "mise", language: "bash" },
	{ command: `cargo install --locked --git ${REPOSITORY_URL}`, label: "Cargo", language: "bash" },
];
