/** The crewmate open when the app last ran, kept in localStorage so the workspace opens on it again. */
const KEY = "crew:last-open";

export interface LastOpen {
	hostKey: string;
	crewmateId: string;
}

export function saveLastOpen(storage: Pick<Storage, "setItem">, sel: LastOpen): void {
	try {
		storage.setItem(KEY, JSON.stringify({ hostKey: sel.hostKey, crewmateId: sel.crewmateId }));
	} catch {
		/* storage full or unavailable */
	}
}

export function loadLastOpen(storage: Pick<Storage, "getItem">): LastOpen | null {
	try {
		const v = JSON.parse(storage.getItem(KEY) ?? "null");
		return typeof v?.hostKey === "string" && typeof v?.crewmateId === "string" ? v : null;
	} catch {
		return null;
	}
}
