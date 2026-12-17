/**
 * Arrow-key navigation for a `role="radiogroup"` (a Svelte action). As in the ARIA pattern the arrow keys move focus
 * to the next radio and check it (a click), Home and End go to the ends, and the radios carry a roving `tabindex` set by
 * their owner. In a wrapped grid Up and Down jump a whole row, found from the radios' positions, so the same action serves
 * a row of swatches and a grid of tiles.
 */
export function roving(node: HTMLElement) {
	function onkeydown(e: KeyboardEvent) {
		if (e.altKey || e.ctrlKey || e.metaKey) return;
		const radios = [...node.querySelectorAll<HTMLElement>('[role="radio"]:not([disabled])')];
		const at = radios.indexOf(document.activeElement as HTMLElement);
		if (at < 0) return;
		const row = radios.filter((r) => r.offsetTop === radios[0].offsetTop).length || 1;
		const step: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: row, ArrowUp: -row };
		let next: number;
		if (e.key === "Home") next = 0;
		else if (e.key === "End") next = radios.length - 1;
		else if (e.key in step) {
			next = at + step[e.key];
			// Up and Down past either end stay put; Left and Right wrap around.
			if (e.key.endsWith("Down") || e.key.endsWith("Up")) {
				if (next < 0 || next >= radios.length) return void e.preventDefault();
			} else next = (next + radios.length) % radios.length;
		} else return;
		e.preventDefault();
		radios[next].focus();
		radios[next].click();
	}
	node.addEventListener("keydown", onkeydown);
	return { destroy: () => node.removeEventListener("keydown", onkeydown) };
}
