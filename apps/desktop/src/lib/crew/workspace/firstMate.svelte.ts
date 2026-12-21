/**
 * Owns: which crewmate is the first mate (the face at the top of the sidebar, and the one that takes what names no crewmate).
 * The choice lives on the crew server (`crewmate_set_first_mate`, `first_mate` on a listed crewmate), so every client and
 * Telegram agree: one per crew group and one for the crewmates in no group. A server from before the capability keeps the
 * old per-computer pin in localStorage (`crew:favorite`); the first time a server with the capability is seen, that pin is
 * handed to it and dropped here (`adopt`).
 */
import { crew } from "#lib/stores/crew.svelte.ts";
import {
	NO_FIRST_MATE,
	favoriteOf,
	loadFavorites,
	saveFavorites,
	withFavorite,
	withoutFavorite,
} from "#lib/crew/sidebar.ts";
import { hostCall } from "#lib/host.ts";

const hostArgs = (key: string): Record<string, unknown> => (key ? { host: key } : {});

class FirstMate {
	/** The old per-computer pins: read for a server without the capability, and until a server takes its pin over. */
	#picks = $state(loadFavorites());
	#adopting = new Set<string>();

	#cap(hostKey: string): boolean {
		return crew.servers.find((h) => h.key === hostKey)?.firstMateCap === true;
	}

	/**
	 * The hero: the first crewmate a server marks as its first mate; with none marked, the pick of this computer on a server that
	 * cannot keep one (else the first crewmate, unless the first mate was removed on purpose). Nobody when none applies.
	 */
	get hero() {
		const all = crew.activeCrewmates;
		const marked = all.find((e) => e.crewmate.first_mate === true);
		if (marked) return marked;
		return favoriteOf(
			this.#picks,
			all.filter((e) => !this.#cap(e.hostKey)),
		);
	}

	/** Whether this crewmate is the first mate: the server's word, or the hero of a server that cannot say. */
	is(hostKey: string, crewmateId: string): boolean {
		if (this.#cap(hostKey)) {
			return (
				crew.servers.find((h) => h.key === hostKey)?.crewmates.find((c) => c.id === crewmateId)
					?.first_mate === true
			);
		}
		const hero = this.hero;
		return hero?.hostKey === hostKey && hero.crewmate.id === crewmateId;
	}

	/** Make it the first mate when it is not; when it is, nobody is. The server decides: a refusal rejects. */
	async toggle(hostKey: string, crewmateId: string): Promise<void> {
		const was = this.is(hostKey, crewmateId);
		if (!this.#cap(hostKey)) {
			this.#picks = was ? withoutFavorite() : withFavorite(this.#picks, hostKey, crewmateId);
			saveFavorites(this.#picks);
			return;
		}
		const group = crew.servers
			.find((h) => h.key === hostKey)
			?.crewmates.find((c) => c.id === crewmateId)?.group;
		await hostCall("crewmate_set_first_mate", {
			...hostArgs(hostKey),
			id: was ? null : crewmateId,
			...(was ? { group: group ?? null } : {}),
		});
		await crew.refreshHost(hostKey);
	}

	/**
	 * Hand this computer's pin of a server that now keeps the first mate to it (when it has none yet), then forget the pin.
	 * Safe to call again: a pin is dropped once the server has an answer, and a refusal (a role that may not choose) leaves
	 * the pin for the next time.
	 */
	async adopt(): Promise<void> {
		for (const server of crew.servers) {
			const key = server.key;
			if (!server.ok || !server.firstMateCap || this.#adopting.has(key) || !this.#picks.has(key)) continue;
			const id = this.#picks.get(key)!;
			const drop = () => {
				const next = new Map(this.#picks);
				next.delete(key);
				// The marker of a first mate removed on purpose has nothing left to say once no pin does.
				if ([...next.keys()].every((k) => k === NO_FIRST_MATE)) next.clear();
				this.#picks = next;
				saveFavorites(next);
			};
			const marked = server.crewmates.some((c) => c.first_mate === true);
			const stillThere = server.crewmates.some((c) => c.id === id && c.status !== "archived");
			if (marked || !stillThere) {
				drop();
				continue;
			}
			this.#adopting.add(key);
			try {
				await hostCall("crewmate_set_first_mate", { ...hostArgs(key), id });
				drop();
				await crew.refreshHost(key);
			} catch {
				/* a role that may not choose: the pin stays until an owner opens this computer */
			} finally {
				this.#adopting.delete(key);
			}
		}
	}

	/** Read the saved choice again (a cleared storage). */
	reload(): void {
		this.#picks = loadFavorites();
	}
}

export const firstMate = new FirstMate();
