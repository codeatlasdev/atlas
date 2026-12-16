/** Owns: the words of a crew server's retry countdown. */

/** Whole seconds until the next automatic read at `retryAt` (ms), at least 1 while one is pending; `undefined` when none is. */
export function retryInSeconds(retryAt: number | undefined, now: number): number | undefined {
	if (retryAt === undefined) return undefined;
	return Math.max(1, Math.ceil((retryAt - now) / 1000));
}
