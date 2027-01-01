/** Whether there was a crewmate the last time: what the sidebar shows for it is there before the crew is read. */
const HAD = "atlas.crew.had";

/**
 * How many crewmates need the person, for the sidebar's badge. The crew store writes it (`crew.svelte.ts`) once the
 * session has loaded it, so the startup bundle carries this number and not the store.
 */
export const crewWaiting = $state({
	count: 0,
	any: globalThis.localStorage?.getItem(HAD) === "1",
	/** The crewmates that are not archived, as far as ⌘K needs to name them. */
	mates: [] as {
		hostKey: string;
		id: string;
		name: string;
		role: string;
		look?: unknown;
		/** When what it waits for began (ms). */
		since?: number;
		/** 0 needs the person, 1 works, 2 neither. */
		rank: 0 | 1 | 2;
	}[],
});

/** The crew was read. */
export function keepCrewAny(any: boolean): void {
	crewWaiting.any = any;
	globalThis.localStorage?.setItem(HAD, any ? "1" : "0");
}
