/**
 * How many crewmates need the person, for the sidebar's badge. The crew store writes it (`crew.svelte.ts`) once the
 * session has loaded it, so the startup bundle carries this number and not the store.
 */
export const crewWaiting = $state({ count: 0 });
