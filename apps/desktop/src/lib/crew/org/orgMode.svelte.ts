/** How the organization view is shown, persisted: the graph, or the list a screen reader and the keyboard get (#698). */

const LS_KEY = "atlas.crewOrgMode";

type OrgMode = "graph" | "list";

class OrgModeStore {
	#value = $state<OrgMode>(
		typeof localStorage !== "undefined" && localStorage.getItem(LS_KEY) === "list" ? "list" : "graph",
	);

	get value(): OrgMode {
		return this.#value;
	}

	set value(v: OrgMode) {
		this.#value = v;
		try {
			localStorage.setItem(LS_KEY, v);
		} catch {
			/* storage full */
		}
	}
}

export const orgMode = new OrgModeStore();
