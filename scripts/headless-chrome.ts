// Which Chromium a repo script starts by itself (not through Playwright), and its command line.
//
// `--use-mock-keychain` and `--password-store=basic` keep it off the login keychain: without them every launch of Chrome
// for Testing on macOS asks for "Chromium Safe Storage" with a password dialog on the person's screen, and "Always Allow"
// does not hold across the Playwright revisions in the cache (2026-12-21: four dialogs per gate run, from
// pager-restyle-probe.ts). Playwright's own launches pass the same two flags; a script that spawns Chromium directly
// builds its command line here.

import { existsSync } from "node:fs";
import { join } from "node:path";

/**
 * The Chromium a repo script starts, or null. `CHROME` when set (null if that file is missing); else the newest one in
 * Playwright's macOS cache, the headless shell first: it has no keychain at all, and its style metrics match the full
 * browser's (measured for scripts/pager-restyle-probe.ts, #1415).
 */
export function findChrome(env: Record<string, string | undefined> = process.env): string | null {
	if (env.CHROME) return existsSync(env.CHROME) ? env.CHROME : null;
	const cache = join(env.HOME ?? "", "Library/Caches/ms-playwright");
	if (!existsSync(cache)) return null;
	for (const pattern of ["chromium_headless_shell-*/*/chrome-headless-shell", "chromium-*/chrome-mac-arm64/*.app/Contents/MacOS/*"]) {
		const newest = [...new Bun.Glob(pattern).scanSync({ cwd: cache, absolute: true })].sort().at(-1);
		if (newest) return newest;
	}
	return null;
}

/** `chrome` headless with DevTools on `port` and its profile in `userDataDir`, plus `extra` flags. */
export function chromeArgs(chrome: string, port: number, userDataDir: string, extra: string[] = []): string[] {
	return [
		chrome,
		`--remote-debugging-port=${port}`,
		"--headless=new",
		"--no-first-run",
		"--use-mock-keychain",
		"--password-store=basic",
		`--user-data-dir=${userDataDir}`,
		...extra,
	];
}
