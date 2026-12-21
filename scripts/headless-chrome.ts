// The command line of a Chromium a repo script starts by itself (not through Playwright).
//
// `--use-mock-keychain` and `--password-store=basic` keep it off the login keychain: without them every launch of Chrome
// for Testing on macOS asks for "Chromium Safe Storage" with a password dialog on the person's screen, and "Always Allow"
// does not hold across the Playwright revisions in the cache (2026-12-21: four dialogs per gate run, from
// pager-restyle-probe.ts). Playwright's own launches pass the same two flags; a script that spawns Chromium directly
// builds its command line here.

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
