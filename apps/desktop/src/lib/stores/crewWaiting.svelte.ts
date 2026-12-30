/**
 * How many crewmates need the person, for the sidebar's badge. The crew store writes it (`crew.svelte.ts`) once the
 * session has loaded it, so the startup bundle carries this number and not the store.
 */
export const crewWaiting = $state({
	count: 0,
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
