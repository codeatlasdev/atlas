/** Owns: whether a stack is reached by name. Its own module: the sidebar asks at startup, before any panel is open. */

/** An address that is a name (`web.shop.localhost`), not `localhost:<port>`. */
function isNamed(url: string | null | undefined): boolean {
	try {
		return !!url && new URL(url).hostname !== "localhost";
	} catch {
		return false;
	}
}

/**
 * The services of the project are reached by name. The `+100` port shift only explained why a worktree's ports moved, so
 * it is hidden then; it stays while any service still answers on `localhost:<port>`.
 */
export function hasNamedUrls(...lists: (readonly { url?: string | null }[] | undefined)[]): boolean {
	return lists.some((l) => l?.some((s) => isNamed(s.url)));
}
