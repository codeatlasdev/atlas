import { docs } from "#lib/editor/docs.svelte.ts";

/** Start the page over. Edits that are not on disk live only in this page: they are asked about first. */
export async function reloadWindow() {
	if ([...docs.values()].some((d) => d.dirty)) {
		const { settle } = await import("./closeGuard.ts");
		if (!(await settle([...docs.keys()]))) return;
	}
	location.reload();
}
