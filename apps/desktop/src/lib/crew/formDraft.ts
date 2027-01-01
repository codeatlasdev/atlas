/**
 * What was typed in a form and never sent, kept while the app runs. Memory only, never a storage or a file: a secret's
 * value passes through here.
 */
const kept = new Map<string, unknown>();

export const draftOf = <T>(key: string) => kept.get(key) as T | undefined;

/** `undefined`: nothing to keep. */
export function keepDraft(key: string, value: unknown) {
	if (value === undefined) kept.delete(key);
	else kept.set(key, value);
}
