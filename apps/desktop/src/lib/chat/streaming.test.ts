// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * What a streaming reply costs the page (atlas#1544): paced words are drawn a few times per arrival, never on every
 * frame (one commit per frame held 0.1 of a core), and all of it is there at the end.
 */
import "../../../test/setup.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { expect, test } from "bun:test";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("./test/StreamHarness.svelte");

test("an arrival is drawn in a few steps and ends complete", async () => {
	const view = mount(Harness, { target: document.body, props: {} });
	flushSync();
	let commits = 0;
	const watch = new MutationObserver(() => commits++);
	watch.observe(document.body, { childList: true, subtree: true, characterData: true });
	view.say("word ".repeat(120));
	flushSync();
	await new Promise((done) => setTimeout(done, 600));
	expect(document.body.textContent.match(/word/g)).toHaveLength(120);
	// 350 ms of pacing in steps of 50 ms.
	expect(commits).toBeGreaterThan(1);
	expect(commits).toBeLessThanOrEqual(9);
	watch.disconnect();
	unmount(view);
});
