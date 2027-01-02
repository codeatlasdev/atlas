// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { moreBelow } from "./moreBelow.ts";

test("content says there is more below only until the dialog's body is scrolled to its end", () => {
	const body = document.createElement("div");
	const content = document.createElement("div");
	body.append(content);
	let at = 0;
	Object.defineProperties(body, {
		scrollHeight: { get: () => 600 },
		clientHeight: { get: () => 400 },
		scrollTop: { get: () => at },
	});
	const stop = moreBelow(content);
	expect(content.hasAttribute("data-more")).toBe(true);
	at = 200;
	body.dispatchEvent(new Event("scroll"));
	expect(content.hasAttribute("data-more")).toBe(false);
	stop();
});
