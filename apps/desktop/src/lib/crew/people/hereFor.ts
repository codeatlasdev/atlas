/**
 * Somebody who is on a crew server for some of its projects only: what is about the whole server is refused to them, reading
 * included, so a screen leaves it out instead of showing a refusal.
 */
import { sharedPeople } from "#lib/crew/people/people.svelte.ts";
import type { People } from "#lib/crew/people/people.ts";

export const ofSomeProjects = (p: People | null | undefined): boolean =>
	!!p?.members.find((x) => x.id === p.me)?.projects;

/** Whether the person at this computer is that on `hostKey`; `false` until its people were read. */
export const hereForProjects = (hostKey: string): boolean => ofSomeProjects(sharedPeople(hostKey)?.people);
