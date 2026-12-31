/** A `localStorage` of one page: empty at its start, and nobody else's. */
export function ownStorage(): Storage {
	const kept = new Map<string, string>();
	return {
		get length() {
			return kept.size;
		},
		key: (i) => [...kept.keys()][i] ?? null,
		getItem: (key) => kept.get(String(key)) ?? null,
		setItem: (key, value) => void kept.set(String(key), String(value)),
		removeItem: (key) => void kept.delete(String(key)),
		clear: () => kept.clear(),
	};
}
