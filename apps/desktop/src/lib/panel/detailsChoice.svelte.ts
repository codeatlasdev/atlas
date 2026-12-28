/** The panel's "Details": open or closed once the person has said, for every project. Null until then. */
const KEY = "atlas.panel.details";

export const detailsChoice = $state<{ value: "open" | "closed" | null }>({
	value: ((typeof localStorage !== "undefined" && localStorage.getItem(KEY)) || null) as
		"open" | "closed" | null,
});

export function chooseDetails(open: boolean) {
	detailsChoice.value = open ? "open" : "closed";
	localStorage.setItem(KEY, detailsChoice.value);
}
