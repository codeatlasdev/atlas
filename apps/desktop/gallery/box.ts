/** The message box of a chat on the page with the keys in it: the chat reads its record first, and the box comes after. */
export async function writeInBox(): Promise<void> {
	for (let tries = 0; tries < 300; tries++) {
		const box = document.querySelector("textarea");
		if (box) return box.focus();
		await new Promise((next) => setTimeout(next, 20));
	}
}
