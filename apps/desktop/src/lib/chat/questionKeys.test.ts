// @ts-nocheck bun test runtime types are not part of the app tsconfig
// A crewmate can wait on several questions at once: one key press answers one of them, never all.
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
const { flushSync, mount, unmount } = await import("svelte");
const { default: QuestionCard } = await import("./QuestionCard.svelte");

test("with two questions open, a key answers only one", () => {
	const chat = document.createElement("div");
	chat.dataset.chat = "";
	document.body.append(chat);
	const picked = [];
	const ask = (question) => ({ question, options: [{ key: "a", title: "A" }] });
	const cards = ["First?", "Second?"].map((question) =>
		flushSync(() =>
			mount(QuestionCard, {
				target: chat,
				props: { ask: ask(question), letters: true, onpick: () => picked.push(question) },
			}),
		),
	);
	try {
		chat.dispatchEvent(new KeyboardEvent("keydown", { key: "a", bubbles: true, cancelable: true }));
		expect(picked).toHaveLength(1);
	} finally {
		for (const card of cards) unmount(card);
		chat.remove();
	}
});
