/**
 * Owns: the people of one project: of the servers its crew lives on, whoever sees the whole server and whoever is there
 * for this project (one of `groups`). A server with one such person is the person alone, not a team.
 */
import { sharedPeople } from "#lib/crew/people/people.svelte.ts";
import type { CrewRef } from "#lib/place/projectCrew.ts";

export function peopleOf(hostKeys: readonly string[], groups: readonly CrewRef[]) {
	return hostKeys.flatMap((hostKey) => {
		const s = sharedPeople(hostKey)?.people;
		if (!s) return [];
		const here = new Set(groups.filter((g) => g.hostKey === hostKey).map((g) => g.id));
		const members = s.members.filter((p) => !p.projects || p.projects.some((x) => here.has(x.group)));
		return members.length > 1 ? members.map((person) => ({ hostKey, person, me: person.id === s.me })) : [];
	});
}
