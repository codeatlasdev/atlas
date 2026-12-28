/**
 * Owns: the object URLs the crew chat makes of pictures' bytes: one per picture, the oldest released past a bound, all
 * released with the chat. A picture already drawn stays drawn; one asked for again gets a new URL.
 */
const MAX = 48;

export function pictureUrls() {
	const held = new Map<string, { blob: Promise<Blob>; url: Promise<string> }>();
	const release = ({ url }: { url: Promise<string> }) => void url.then(URL.revokeObjectURL, () => {});
	type Read = () => Promise<{ bytes: Uint8Array; mime: string }>;
	/** The one read of a key, shared by its URL and its bytes. */
	const entryOf = (key: string, read: Read) => {
		let entry = held.get(key);
		if (entry) held.delete(key);
		else {
			const blob = read().then((got) => new Blob([got.bytes.slice()], { type: got.mime }));
			entry = { blob, url: blob.then((b) => URL.createObjectURL(b)) };
			// A read that failed is tried again the next time.
			entry.url.catch(() => held.delete(key));
		}
		held.set(key, entry);
		if (held.size > MAX) {
			const [oldest, gone] = held.entries().next().value!;
			held.delete(oldest);
			release(gone);
		}
		return entry;
	};
	return {
		of: (key: string, read: Read): Promise<string> => entryOf(key, read).url,
		/** The bytes themselves, without a second read while they are held. */
		blob: (key: string, read: Read): Promise<Blob> => entryOf(key, read).blob,
		clear() {
			for (const entry of held.values()) release(entry);
			held.clear();
		},
	};
}
