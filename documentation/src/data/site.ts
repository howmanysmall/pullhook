/** Origin the documentation is published on. */
export const SITE_ORIGIN = "https://docs.howmanysmall.com";

/** Path the documentation is served under, without a trailing slash. */
export const SITE_BASE = "/pullhook";

/** The pullhook source repository. */
export const REPOSITORY_URL = "https://github.com/howmanysmall/pullhook";

/**
 * Prefixes a site path with the base the documentation is served under.
 *
 * @param path - A path that starts at the site root, such as `/install/`.
 * @returns The path including the base.
 */
export function addBase(path: string): string {
	return `${SITE_BASE}${path}`;
}
