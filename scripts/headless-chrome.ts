// Which Chromium a repo script starts, and its command line.
//
// `--use-mock-keychain` and `--password-store=basic` keep it off the login keychain: without them every launch of Chrome
// for Testing on macOS asks for "Chromium Safe Storage" with a password dialog on the person's screen, and "Always Allow"
// does not hold across versions (2026-12-21: four dialogs per gate run, from pager-restyle-probe.ts). A script that
// spawns Chromium builds its command line here.

import { existsSync } from "node:fs";
import { join } from "node:path";
import { browserDir } from "./browser.ts";

/**
 * The Chromium a repo script starts, or null. `CHROME` when set (null if that file is missing); else the pinned headless
 * shell (`bun scripts/browser.ts`), which has no keychain at all.
 */
export function findChrome(env: Record<string, string | undefined> = process.env): string | null {
	const chrome = env.CHROME || join(browserDir(env.HOME ?? ""), "chrome-headless-shell");
	return existsSync(chrome) ? chrome : null;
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
