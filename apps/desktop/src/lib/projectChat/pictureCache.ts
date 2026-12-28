/**
 * Owns: the object URLs made of pictures' bytes: one per key, the least recently asked revoked past a byte bound. A
 * picture already drawn stays drawn; one asked for again is read again.
 */
export function createPictureCache(max: number) {
	const held = new Map<string, { blob: Promise<Blob>; url: Promise<string>; bytes: number }>();
	let total = 0;

	const drop = (key: string) => {
		const entry = held.get(key);
		if (!entry) return;
		held.delete(key);
		total -= entry.bytes;
		void entry.url.then(URL.revokeObjectURL, () => {});
	};

	/** The one read of a key, shared by its URL and its bytes. */
	const entryOf = (key: string, read: () => Promise<Blob>) => {
		const found = held.get(key);
		if (found) {
			held.delete(key);
			held.set(key, found);
			return found;
		}
		const blob = read();
		const entry = { blob, url: Promise.resolve(""), bytes: 0 };
		held.set(key, entry);
		entry.url = blob.then((read) => {
			const url = URL.createObjectURL(read);
			if (held.get(key) !== entry) return url;
			total += entry.bytes = read.size;
			for (const oldest of held.keys()) {
				if (total <= max || oldest === key) break;
				drop(oldest);
			}
			return url;
		});
		// A read that failed is tried again the next time.
		entry.url.catch(() => held.get(key) === entry && held.delete(key));
		return entry;
	};

	return {
		get: (key: string, read: () => Promise<Blob>): Promise<string> => entryOf(key, read).url,
		/** The bytes themselves, without a second read while they are held. */
		blob: (key: string, read: () => Promise<Blob>): Promise<Blob> => entryOf(key, read).blob,
		release(prefix: string) {
			for (const key of [...held.keys()]) if (key.startsWith(prefix)) drop(key);
		},
	};
}
