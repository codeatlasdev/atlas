// @ts-nocheck bun test runtime types are not part of the app tsconfig
// "Removed Revisor" came with a generic "i" (#1542): a card shows the thing it is about, and its kind is told apart by
// the shape of its mark, not by colour alone.
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const { toast } = await import("@codeatlasdev/ui");
const { flushSync, mount, unmount } = await import("svelte");
const { default: CornerStack } = await import("./CornerStack.svelte");
const { marked } = await import("./notice.svelte.ts");

const realMatchMedia = window.matchMedia;
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	addEventListener() {},
	removeEventListener() {},
	media: q,
});
afterAll(() => (window.matchMedia = realMatchMedia));

let app;
beforeEach(() => {
	app = flushSync(() => mount(CornerStack, { target: document.body }));
});
afterEach(() => {
	for (const t of [...toast.items]) toast.remove(t.id);
	flushSync();
	unmount(app);
	document.body.innerHTML = "";
});

const mark = () => document.querySelector("[data-corner-card] .mark");

test.each([
	["a project", { project: "shop" }, ".tile"],
	["an agent", { agent: "omp" }, "svg, img"],
	["a crewmate", { crewmate: { id: "revisor", name: "Revisor" } }, "svg, canvas, img"],
	["what happened", "removed", 'svg[data-verb="removed"]'],
])("a notice about %s shows it, not the tone's icon", async (_, of, drawn) => {
	marked(of).info("Removed Revisor");
	flushSync();
	await until(() => mark()?.querySelector(drawn), "the mark");
	expect(mark().querySelector(".lucide-info")).toBeNull();
});

test("success, neutral, warning and error each have a mark of their own shape", () => {
	const shapes = new Set();
	for (const tone of ["success", "info", "warning", "error"]) {
		toast[tone](tone);
		flushSync();
		shapes.add(
			mark()
				.querySelector("svg")
				.innerHTML.replace(/<!--.*?-->/g, ""),
		);
		for (const t of [...toast.items]) toast.remove(t.id);
		flushSync();
	}
	expect(shapes.size).toBe(4);
});
