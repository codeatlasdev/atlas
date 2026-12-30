/**
 * The height a project's people and crewmates took the last time, kept until they are read again: the person's own
 * terminals below would otherwise move under the pointer when they arrive.
 */
const key = (projectId: string) => `atlas.place.peopleRoom.${projectId}`;

export const peopleRoom = (projectId: string): number => Number(localStorage.getItem(key(projectId))) || 0;

export const keepPeopleRoom = (projectId: string, px: number): void =>
	localStorage.setItem(key(projectId), String(px));
