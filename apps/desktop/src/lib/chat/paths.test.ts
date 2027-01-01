// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { renderReply } from "#lib/viewers/markdown.ts";
import { drawImages, linkOutside } from "./paths.ts";

afterEach(() => (document.body.innerHTML = ""));
function reply(text) {
	const node = document.body.appendChild(document.createElement("div"));
	node.innerHTML = renderReply(text);
	return node;
}
const opened = [];
const files = {
	list: () => [],
	root: () => "/w/shop",
	open: () => {},
	openAny: (path) => opened.push(path),
	reads: () => true,
};
const asked = [];
const draw = (node, of = files) =>
	drawImages(node, of, async (path) => (asked.push(path), path.includes("gone") ? undefined : "blob:x"));

// Reported 2026-12-31: a picture an agent showed was only its name.
test("a picture on disk is drawn, from the folder or from anywhere, and opens", async () => {
	const node = reply("![Cart](./shots/my%20cart.png) and ![Home](/tmp/home.png) and ![C](file:///tmp/c.png)");
	expect(node.querySelector("img")).toBeNull();
	await draw(node);
	expect([...node.querySelectorAll("img")].map((i) => i.alt)).toEqual(["Cart", "Home", "C"]);
	expect(asked.splice(0)).toEqual(["/w/shop/shots/my cart.png", "/tmp/home.png", "/tmp/c.png"]);
	node.querySelector("button.reply-image").click();
	expect(opened.splice(0)).toEqual(["/w/shop/shots/my cart.png"]);
});

test("one that is gone keeps its words, one of the web is a link nobody fetched, a share is never reached for", async () => {
	const node = reply(
		"![Old](/tmp/gone.png) ![Web](https://evil.dev/p.png) ![N](//nas/a.png) ![D](data:image/png;base64,AA) ![](javascript:alert(1))",
	);
	await draw(node);
	expect(asked.splice(0)).toEqual(["/tmp/gone.png"]);
	expect(node.querySelector("img")).toBeNull();
	expect(node.textContent).toContain("Old");
	expect([...node.querySelectorAll("a")].map((a) => a.getAttribute("href"))).toEqual([
		"https://evil.dev/p.png",
	]);
	await draw(reply("![x](/tmp/a.png)"), { ...files, reads: () => false });
	expect(asked).toEqual([]);
});

test("a picture inside a link leaves one link", () => {
	const node = reply("[![Build](https://b.dev/i.svg)](https://b.dev)");
	expect([...node.querySelectorAll("a")].map((a) => [a.getAttribute("href"), a.textContent])).toEqual([
		["https://b.dev", "Build"],
	]);
});

test("a whole path in code opens once it is known to be there", async () => {
	const node = reply("See `/tmp/report.pdf`, `/tmp/gone.pdf` and `npm test`.");
	await linkOutside(node, files, async (path) => path === "/tmp/report.pdf");
	const links = [...node.querySelectorAll("a[data-path]")];
	expect(links.map((a) => a.textContent)).toEqual(["/tmp/report.pdf"]);
	links[0].click();
	expect(opened.splice(0)).toEqual(["/tmp/report.pdf"]);
});
