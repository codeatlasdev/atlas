/** `Run on` of one project, as it is now. Only what is loaded on demand uses it: none of this is in the startup bundle. */
import { useNow } from "#lib/clock.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { computers } from "./computers.svelte.ts";
import { cannotStart, runOn } from "./runOn.ts";

export function useRunOn(project: () => string) {
	const clock = useNow(1000);
	const r = $derived(runOn(project(), store.projects, computers.list, computers.remembered, clock.now));
	const problem = $derived(cannotStart(r));
	return {
		/** Set only when there is a question to show. */
		get r() {
			return r.shown ? r : undefined;
		},
		/** The project new work goes to; undefined while it cannot start, never this computer by default. */
		get target() {
			if (problem) return undefined;
			return r.shown ? r.chosen?.project?.id : project();
		},
		get problem() {
			return problem;
		},
	};
}
