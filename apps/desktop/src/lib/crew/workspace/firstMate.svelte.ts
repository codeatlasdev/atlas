/**
 * Owns: which crewmate is the first mate (the face at the top of the sidebar). One store, so the sidebar, the hero's
 * menu and the chat header's menu read and change the same choice, saved in localStorage.
 */
import { crew } from "#lib/stores/crew.svelte.ts";
import {
	favoriteOf,
	loadFavorites,
	saveFavorites,
	withFavorite,
	withoutFavorite,
} from "#lib/crew/sidebar.ts";

class FirstMate {
	#picks = $state(loadFavorites());

	/** The hero: the person's pick that still exists, else the first crewmate, or nobody once the first mate was removed. */
	get hero() {
		return favoriteOf(this.#picks, crew.activeCrewmates);
	}

	/** Whether this crewmate is the hero on screen (a fallback hero counts: it shows as the first mate). */
	is(hostKey: string, crewmateId: string): boolean {
		const hero = this.hero;
		return hero?.hostKey === hostKey && hero.crewmate.id === crewmateId;
	}

	/** Make it the first mate when it is not; when it is, nobody is. */
	toggle(hostKey: string, crewmateId: string): void {
		this.#picks = this.is(hostKey, crewmateId)
			? withoutFavorite()
			: withFavorite(this.#picks, hostKey, crewmateId);
		saveFavorites(this.#picks);
	}

	/** Read the saved choice again (a cleared storage). */
	reload(): void {
		this.#picks = loadFavorites();
	}
}

export const firstMate = new FirstMate();
