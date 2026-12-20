/**
 * Owns: what **Show me** does on "What's new in the Crew". A deep link, not a tour: it opens the screen the headline is
 * about and stops there. The ids are the `<!-- show: id -->` markers of CHANGELOG.md (`scripts/crew-news-data.ts` lists them and
 * refuses an unknown one); `news.ts` says on which platform each exists.
 *
 * A screen that belongs to a crew server (its People page, its settings) needs one: with none yet, the person lands on
 * **Add a crew server**, which is where that screen starts.
 */
import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { canShow } from "#lib/crew/news.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { updates } from "#lib/stores/updates.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/** Open the screen `id` names; false when it is not one this platform has (nothing happens). */
export function showMe(id: string): boolean {
	if (!canShow(id, "desktop")) return false;
	if (id === "join-server") {
		crewOnboarding.openAt("connect", "join");
		return true;
	}
	const section = { "server-people": "people", "server-settings": "overview" }[id];
	if (section === undefined) return false;
	if (!crew.servers.some((h) => h.key !== "")) {
		crewOnboarding.openAt("connect");
		return true;
	}
	ws.appMode = "crew";
	updates.openCrewServer({ section });
	return true;
}
