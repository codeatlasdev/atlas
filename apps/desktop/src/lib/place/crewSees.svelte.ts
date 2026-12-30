/**
 * Owns: which crew servers see the person's agents of a project, and the switch of each (`mail_crew_sees` on this
 * computer's hostd). Read while a project page shows it.
 */
import { invokeHost } from "#lib/host.ts";

/** Why a server is not told. `off`: the person's own switch. */
export type SeesWhy = "off" | "members" | "no_link" | "older" | "no_crewmate" | "unreachable";

export interface SeesServer {
	server: string;
	name: string;
	on: boolean;
	why: SeesWhy | null;
}

interface Answer {
	project: string | null;
	servers?: SeesServer[];
}

class CrewSees {
	#by = $state.raw<Record<string, SeesServer[]>>({});

	/** Empty while unread, for a project with no repository key and for a hostd that does not know the command. */
	of(dir: string): SeesServer[] {
		return this.#by[dir] ?? [];
	}

	#keep(dir: string, a: Answer) {
		this.#by = { ...this.#by, [dir]: a?.project ? (a.servers ?? []) : [] };
	}

	async load(dir: string): Promise<void> {
		try {
			this.#keep(dir, await invokeHost<Answer>("mail_crew_sees", { cwd: dir }));
		} catch {
			// What was last read stays.
		}
	}

	async set(dir: string, server: string, on: boolean): Promise<void> {
		this.#keep(dir, await invokeHost<Answer>("mail_crew_sees", { cwd: dir, server, on }));
	}
}

export const crewSees = new CrewSees();
