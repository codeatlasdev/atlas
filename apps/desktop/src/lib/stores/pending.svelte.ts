/**
 * One slow action at a time per key (`git:<worktree>`, `pr:<worktree>`): the button says so at once and a second press
 * does nothing. Kept outside the components, so an action still counts as running after its panel was closed and reopened.
 */
const running = $state<Record<string, string>>({});

export const pending = {
	/** What runs under `key` (the label `run` was given), or null. */
	label: (key: string): string | null => running[key] ?? null,
	/** Runs `fn`, unless something already runs under `key`: then it does nothing and answers undefined. */
	async run<T>(key: string, label: string, fn: () => Promise<T>): Promise<T | undefined> {
		if (key in running) return;
		running[key] = label;
		try {
			return await fn();
		} finally {
			delete running[key];
		}
	},
};
