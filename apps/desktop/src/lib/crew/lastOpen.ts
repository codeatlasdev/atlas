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

/** The conversation was closed: the next launch opens on the crew's start. */
export function forgetLastOpen(storage: Pick<Storage, "removeItem">): void {
	try {
		storage.removeItem(KEY);
	} catch {
		/* storage unavailable */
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
