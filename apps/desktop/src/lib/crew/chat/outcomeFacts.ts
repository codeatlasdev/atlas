/** Owns: the two facts the line under a finished task reads from it: its tools and its pull request. Pure. */

/** The distinct tools a task used, most used first: the first `max` names and how many more there are. */
export function toolsUsed(tools: readonly string[], max = 3): { names: string[]; more: number } {
	const count = new Map<string, number>();
	for (const name of tools) count.set(name, (count.get(name) ?? 0) + 1);
	const names = [...count.entries()].sort((a, b) => b[1] - a[1]).map(([n]) => n);
	return { names: names.slice(0, max), more: Math.max(0, names.length - max) };
}

/** The pull request a result names: the review's own link, else the first GitHub pull request URL in the reply. */
export function prLink(result: string | undefined, reviewUrl?: string): string | undefined {
	if (reviewUrl) return reviewUrl;
	return /https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+/.exec(result ?? "")?.[0];
}
