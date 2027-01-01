/** Scroll to the row a search result or a deep link names, and flash it, once its page is shown (`PageGate`). */
import { tick } from "svelte";

export async function revealSetting(pane: () => HTMLElement | undefined, id: string, wanted: () => boolean) {
	await tick();
	// A held page is out of sight and may not have the row yet. The gate's own limit ends the wait.
	do await new Promise((r) => requestAnimationFrame(r));
	while (pane()?.querySelector("[data-held]"));
	if (!wanted()) return;
	const row = pane()?.querySelector<HTMLElement>(`[data-setting="${id}"]`);
	if (!row) return;
	row.closest("details")?.setAttribute("open", "");
	row.scrollIntoView({ block: "center", behavior: "smooth" });
	row.classList.add("flash");
	setTimeout(() => row.classList.remove("flash"), 1500);
}
