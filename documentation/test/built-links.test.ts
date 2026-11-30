import { existsSync, readdirSync, readFileSync } from "node:fs";
import nodePath from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

import { SITE_BASE } from "../src/data/site.ts";

const OUTPUT = fileURLToPath(new URL("../dist", import.meta.url));
const ATTRIBUTE_LINK = /\s(?:href|src)="(?<target>[^"]*)"/gu;
const ELEMENT_ID = /\sid="(?<id>[^"]+)"/gu;

// Anything with a scheme or a protocol-relative prefix leaves the site.
const EXTERNAL_LINK = /^(?:[a-z][a-z0-9+.-]*:|\/\/)/iu;

function getPages(): ReadonlyArray<string> {
	if (!existsSync(OUTPUT)) {
		throw new Error("Build the documentation before testing its links.");
	}

	return readdirSync(OUTPUT, { encoding: "utf8", recursive: true }).filter((file) => file.endsWith(".html"));
}

function getPagePath(file: string): string {
	return `${SITE_BASE}/${file
		.split(nodePath.sep)
		.join("/")
		.replace(/index\.html$/u, "")}`;
}

function getOutputFile(pathname: string): string {
	const relative = decodeURIComponent(pathname.slice(SITE_BASE.length + 1));
	const file = relative.length === 0 || relative.endsWith("/") ? `${relative}index.html` : relative;
	return nodePath.join(OUTPUT, file);
}

function findBrokenLinks(file: string): ReadonlyArray<string> {
	const html = readFileSync(nodePath.join(OUTPUT, file), "utf8");
	const pageUrl = new URL(getPagePath(file), "https://site.invalid");
	const broken: Array<string> = [];

	for (const { groups } of html.matchAll(ATTRIBUTE_LINK)) {
		const target = groups?.target ?? "";
		if (target.length === 0 || EXTERNAL_LINK.test(target)) continue;

		const url = new URL(target, pageUrl);
		const isInsideBase = url.pathname === SITE_BASE || url.pathname.startsWith(`${SITE_BASE}/`);
		const outputFile = getOutputFile(url.pathname);
		if (!isInsideBase || !existsSync(outputFile)) {
			broken.push(`${file}: ${target}`);
			continue;
		}

		const fragment = decodeURIComponent(url.hash.slice(1));
		if (fragment.length === 0) continue;

		const ids = readFileSync(outputFile, "utf8")
			.matchAll(ELEMENT_ID)
			.map((match) => match.groups?.id);

		if (![...ids].includes(fragment)) {
			broken.push(`${file}: ${target}`);
		}
	}

	return broken;
}

describe("the built site", () => {
	it("links only to pages, files, and headings that exist under the base path", () => {
		expect(getPages().flatMap(findBrokenLinks)).toStrictEqual([]);
	});
});
