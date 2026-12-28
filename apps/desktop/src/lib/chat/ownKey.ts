/**
 * Owns: whether a key press is this conversation's. Tabs stay mounted when hidden and panes stand side by side, so a
 * window listener of the chat acts only on a key pressed inside the conversation it is part of, while that one shows.
 */
export function ownsKey(e: KeyboardEvent, part: Element | undefined): boolean {
	const chat = part?.closest("[data-chat]");
	return (
		!!chat &&
		e.target instanceof Node &&
		chat.contains(e.target) &&
		getComputedStyle(chat).visibility !== "hidden"
	);
}
