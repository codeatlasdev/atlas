/**
 * Owns: the people of the servers a project's crew lives on. A server with one member is the person alone, not a team.
 */
import { sharedPeople } from "#lib/crew/people/people.svelte.ts";

export function peopleOf(hostKeys: readonly string[]) {
	return hostKeys.flatMap((hostKey) => {
		const s = sharedPeople(hostKey)?.people;
		return s && s.members.length > 1
			? s.members.map((person) => ({ hostKey, person, me: person.id === s.me }))
			: [];
	});
}
