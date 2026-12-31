/** Whether typed words are still there, for the rule `text-lost`. */
import { setTimeout as sleep } from "node:timers/promises";
import type { Tab } from "./browser.ts";

/** Words that are not back after this are lost: a box may read them from the browser's database, which `settle` misses. */
const BACK_MS = 2_000;

/** In a field; with `shown`, anywhere on the page too: a refused message is kept in its conversation, with a Retry. */
export async function isKept(page: Tab, text: string, shown: boolean): Promise<boolean> {
	const until = Date.now() + BACK_MS;
	for (;;) {
		const there = await page.evaluate(
			([text, shown]) =>
				window.__gallery.fields().some((e) => (e as HTMLInputElement).value === text) ||
				(shown && document.body.innerText.includes(text)),
			[text, shown] as const,
		);
		if (there || Date.now() > until) return there;
		await sleep(100);
	}
}
