/**
 * Owns: what a message box holds that must survive a restart: the draft and its pictures (contract §5). The draft is
 * written at every key, so it names its pictures; their bytes are written once, in a store with room for them. The queue
 * is the place's: hostd keeps it.
 */

export interface Attachment {
	id: string;
	name: string;
	/** A data URL; "" for a picture of a stored draft not read back yet (`hydrateDraft`). */
	url: string;
	/** Known only for one added in this window. */
	width?: number;
	height?: number;
}
export interface Draft {
	text: string;
	images: Attachment[];
}

export interface PictureStore {
	get(key: string): Promise<string | undefined>;
	put(key: string, url: string): Promise<unknown>;
	delete(key: string): Promise<unknown>;
}

const PREFIX = "atlas.chat.draft.";
const TABLE = "pictures";

let db: Promise<IDBDatabase> | undefined;
function request<T>(mode: IDBTransactionMode, make: (table: IDBObjectStore) => IDBRequest<T>): Promise<T> {
	db ??= new Promise((done, failed) => {
		const open = indexedDB.open("atlas.chat", 1);
		open.onupgradeneeded = () => open.result.createObjectStore(TABLE);
		open.onsuccess = () => done(open.result);
		open.onerror = () => failed(open.error);
	});
	return db.then(
		(opened) =>
			new Promise((done, failed) => {
				const transaction = opened.transaction(TABLE, mode);
				const made = make(transaction.objectStore(TABLE));
				transaction.oncomplete = () => done(made.result);
				transaction.onabort = () => failed(transaction.error);
			}),
	);
}

let store: PictureStore = {
	get: (key) => request<string | undefined>("readonly", (t) => t.get(key)),
	put: (key, url) => request("readwrite", (t) => t.put(url, key)),
	delete: (key) => request("readwrite", (t) => t.delete(key)),
};
/** The bytes this window has: what is stored, or on its way there. */
const seen = new Map<string, string>();

/** Another store, with nothing of it in memory: as a window just opened. */
export function usePictureStore(next: PictureStore): void {
	store = next;
	seen.clear();
}

const bytesKey = (draft: string, id: string) => `${draft}\n${id}`;

function stored(key: string): { text: string; images: { id: string; name: string }[] } {
	try {
		const held = JSON.parse(localStorage.getItem(PREFIX + key) ?? "null") as Partial<Draft> | null;
		if (held) return { text: held.text ?? "", images: held.images ?? [] };
	} catch {
		// Unreadable or written by another version: start clean.
	}
	return { text: "", images: [] };
}

export function loadDraft(key: string): Draft {
	const { text, images } = stored(key);
	return {
		text,
		images: images.map(({ id, name }) => ({ id, name, url: seen.get(bytesKey(key, id)) ?? "" })),
	};
}

/** The draft with its pictures' bytes. One whose bytes are gone is left out. */
export async function hydrateDraft(key: string): Promise<Draft> {
	const { text, images } = loadDraft(key);
	const read = await Promise.all(
		images.map(async (image) => {
			if (image.url) return image;
			const url = await store.get(bytesKey(key, image.id)).catch(() => undefined);
			if (url) seen.set(bytesKey(key, image.id), url);
			return { ...image, url: url ?? "" };
		}),
	);
	return { text, images: read.filter((image) => image.url) };
}

export function saveDraft(key: string, draft: Draft): void {
	const kept = new Set(draft.images.map((image) => image.id));
	for (const { id } of stored(key).images) {
		if (kept.has(id)) continue;
		seen.delete(bytesKey(key, id));
		// Left behind, it costs room and nothing else.
		void store.delete(bytesKey(key, id)).catch(() => {});
	}
	for (const { id, url } of draft.images) {
		const at = bytesKey(key, id);
		if (!url || seen.get(at) === url) continue;
		seen.set(at, url);
		// Not stored (no room): the picture lasts as long as this window, the words still survive.
		void store.put(at, url).catch(() => {});
	}
	if (!draft.text && !draft.images.length) return localStorage.removeItem(PREFIX + key);
	const images = draft.images.map(({ id, name }) => ({ id, name }));
	localStorage.setItem(PREFIX + key, JSON.stringify({ text: draft.text, images }));
}
