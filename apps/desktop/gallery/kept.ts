/**
 * A long answer keeps its start, measured with the browser's own heights: followed until its first line reaches the top,
 * then the reader stays; scrolled by hand, they are never moved. Runs in the page of a scene that can write its answer
 * (`window.__write`).
 */
import type { Moved } from "./notice.ts";

function pause(ms: number) {
	const { promise, resolve } = Promise.withResolvers<void>();
	setTimeout(resolve, ms);
	return promise;
}

export async function keptStart(): Promise<Moved[]> {
	// The scene's own hook (`ChatKept.svelte`): no type of `window` knows it.
	const page = window as { __write?: (paragraphs: number) => void };
	const write = page.__write;
	if (!write) return [];
	const view = document.querySelector<HTMLElement>("[data-corner-scroll]")!;
	const found: Moved[] = [];
	const say = async (paragraphs: number) => {
		write(paragraphs);
		await window.__gallery.settle();
		await pause(300);
	};
	/** How far below the top of the view the answer's first line is. */
	const start = () => {
		const row = view.querySelector('[data-key="kept:m:live"]');
		return row ? Math.round(row.getBoundingClientRect().top - view.getBoundingClientRect().top) : undefined;
	};
	const rest = () => Math.round(view.scrollHeight - view.scrollTop - view.clientHeight);
	const expect = (holds: boolean, detail: string) => {
		if (!holds)
			found.push({ selector: "answer", detail: `${detail} (start ${start()}, to the end ${rest()})` });
	};

	await say(1);
	expect(rest() <= 1, "a short answer is not followed to its end");
	await say(30);
	expect(Math.abs(start() ?? 99) <= 2, "a long answer does not keep its first line at the top");
	await say(40);
	expect(Math.abs(start() ?? 99) <= 2, "more words moved the reader off the start");
	view.scrollTop += 120;
	await pause(100);
	const at = view.scrollTop;
	await say(50);
	expect(Math.abs(view.scrollTop - at) <= 1, "a reader who scrolled was moved");
	view.scrollTop = view.scrollHeight;
	await pause(100);
	await say(60);
	expect(rest() <= 1, "back at the end, the answer is not followed again");
	return found;
}
