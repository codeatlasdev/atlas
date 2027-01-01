/** Presses the row of the helper `at`, once the conversation is drawn. */
export function openHelper(at: number, tries = 100) {
	const row = document.querySelectorAll<HTMLButtonElement>("button.child")[at];
	if (row) row.click();
	else if (tries) setTimeout(() => openHelper(at, tries - 1), 50);
}
