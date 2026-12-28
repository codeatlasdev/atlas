/** Owns: how this person likes to read the chat, kept on this computer. */

const KEEP_OPEN = "atlas.chatKeepStepsOpen";

function saved(): boolean {
	try {
		return localStorage.getItem(KEEP_OPEN) === "1";
	} catch {
		return false;
	}
}

class Prefs {
	#keepOpen = $state(saved());

	/** "Keep steps open" (T6): a settled turn's steps never fold. */
	get keepOpen() {
		return this.#keepOpen;
	}
	set keepOpen(keep: boolean) {
		this.#keepOpen = keep;
		try {
			localStorage.setItem(KEEP_OPEN, keep ? "1" : "0");
		} catch {
			// private mode: the choice lasts for the session
		}
	}
}

export const prefs = new Prefs();
