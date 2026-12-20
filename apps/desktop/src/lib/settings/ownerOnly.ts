/**
 * The context a section of a crew server's page sets when the person who reads it is not the server's owner: the sentence
 * that says who can change its settings. `Row` shows it under its own text, so every row says why its control is off
 * ("Only the owner of north can change this") and none is hidden. Set by `Frozen`.
 */
export const OWNER_ONLY = Symbol("owner-only");

/** What `Frozen` puts in the context: a getter, so the reason follows the role as it is read. */
export interface OwnerOnly {
	readonly reason: string | null;
}
