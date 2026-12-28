/**
 * A card of the corner that comes or goes moves nothing under the person's fingers: the message box, the buttons and
 * the lines of the conversation stay where they are, with the reader at the end and scrolled up. Runs in the page of a
 * scene that can take its card away (`window.__notice`).
 */
export interface Moved {
	selector: string;
	detail: string;
}

export async function movedByNotice(): Promise<Moved[]> {
	const toggle = (window as { __notice?: (on: boolean) => void }).__notice;
	if (!toggle) return [];
	const settle = async () => {
		await window.__gallery.settle();
		await new Promise((done) => setTimeout(done, 300));
	};
	/** What a person reads, writes or presses in a chat, where it is drawn now; nothing that scrolled out of view. */
	const spots = () =>
		[
			...document.querySelectorAll<HTMLElement>(
				"[data-corner-room] :is(textarea, button, .bubble, .md-result, .card, pre)",
			),
		].flatMap((el) => {
			const r = el.getBoundingClientRect();
			const view = el.closest("[data-corner-scroll]")?.getBoundingClientRect();
			const seen = r.height > 0 && (!view || (r.top >= view.top && r.bottom <= view.bottom));
			return seen ? [{ el, top: r.top, left: r.left }] : [];
		});
	/** How far each conversation is from its end, and how much of its last row is below what can be seen. */
	const ends = () =>
		[...document.querySelectorAll<HTMLElement>("[data-corner-scroll]")].map((view) => {
			const last = [...view.querySelectorAll(".row")].at(-1)?.getBoundingClientRect().bottom ?? 0;
			const under = Math.round(last - view.getBoundingClientRect().bottom);
			return `${Math.round(view.scrollHeight - view.scrollTop - view.clientHeight)}/${under}`;
		});
	const found = new Map<string, Moved>();
	const same = async (when: string, on: boolean) => {
		const before = spots();
		const stood = ends();
		(window as any).__say?.(`toggle ${on} ${when}`);
		toggle(on);
		await settle();
		(window as any).__say?.(`toggled ${on}`);
		for (const { el, top, left } of before) {
			if (!el.isConnected) continue;
			const r = el.getBoundingClientRect();
			const [down, across] = [Math.round(r.top - top), Math.round(r.left - left)];
			if (Math.abs(down) <= 1 && Math.abs(across) <= 1) continue;
			const name = `${el.tagName.toLowerCase()} "${(el.getAttribute("aria-label") ?? el.textContent ?? "").trim().slice(0, 30)}"`;
			if (!found.has(name))
				found.set(name, {
					selector: name,
					detail: `${when}, a card that ${on ? "came" : "went"} moved it ${down} px down and ${across} px across (px to the end / last row under the edge: ${stood} before, ${ends()} after)`,
				});
		}
	};
	document.querySelector("textarea")?.focus();
	await settle();
	for (const [i, end] of ends().entries())
		if (!/^[01]\//.test(end))
			found.set(`conversation ${i + 1}`, {
				selector: `conversation ${i + 1}`,
				detail: `opened away from its end (px to the end / last row under the edge: ${end})`,
			});
	await same("at the end", false);
	await same("at the end", true);
	for (const view of document.querySelectorAll("[data-corner-scroll]")) view.scrollTop -= 260;
	await settle();
	await same("scrolled up", false);
	await same("scrolled up", true);
	return [...found.values()];
}
