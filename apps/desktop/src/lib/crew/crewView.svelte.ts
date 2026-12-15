/**
 * Crew view switcher state: 'chat' (default), 'board', 'attention' (what needs a person, across every crewmate) or
 * 'organization' (groups, teams, who reports to whom and what each is doing, #698).
 * Persisted in localStorage so the chosen view survives reloads.
 */

const LS_KEY = "atlas.crewView";

export type CrewView = "chat" | "board" | "attention" | "organization";

const VIEWS: CrewView[] = ["chat", "board", "attention", "organization"];

class CrewViewStore {
	// Only known views: a stale saved value (the removed "office") would render an empty panel.
	#value = $state<CrewView>(
		VIEWS.find((v) => typeof localStorage !== "undefined" && localStorage.getItem(LS_KEY) === v) ?? "chat",
	);

	get value(): CrewView {
		return this.#value;
	}

	set value(v: CrewView) {
		this.#value = v;
		try {
			localStorage.setItem(LS_KEY, v);
		} catch {
			/* storage full */
		}
	}
}

export const crewView = new CrewViewStore();
