/**
 * Owns: "What's new in the Crew" of the footer menu: it opens the app's own release notes (the What's new sheet of
 * `updates`, the same notes as the site changelog), and the one dot that says there is
 * news after the app's version changed. The version last seen is kept in localStorage (`crew:whats-new:seen`, the
 * way the Crew keeps `crew:seen:*`); the dot shows while the running version (`updates.info`) is not that one and
 * goes when the item is opened. A storage that throws (private mode) only costs the memory across restarts.
 */
import { updates } from "#lib/stores/updates.svelte.ts";

const KEY = "crew:whats-new:seen";

function read(): string | null {
	try {
		return localStorage.getItem(KEY);
	} catch {
		return null;
	}
}

class WhatsNew {
	#seen = $state<string | null>(read());

	/** The running version is not the one whose news was opened. False while the version is not known. */
	get unseen(): boolean {
		const version = updates.info?.app.version;
		return !!version && version !== this.#seen;
	}

	/** Read the saved version again (a new window, tests). */
	reload(): void {
		this.#seen = read();
	}

	/** Open the release notes of the running version and take the dot away. */
	open(): void {
		const version = updates.info?.app.version;
		if (version) {
			this.#seen = version;
			try {
				localStorage.setItem(KEY, version);
			} catch {
				/* storage full */
			}
		}
		updates.showWhatsNew();
	}
}

export const whatsNew = new WhatsNew();
