// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { Glob } from "bun";
import { tauriMock } from "../../../test/tauri.ts";

// Alpha.32 audit: a toast lying over a browser tab was drawn above the page but its clicks went to the web page,
// because the hit map knew dialogs and menus only. Everything that floats over the page and takes the pointer has to be
// in `overlayRects`; these mount the real components, and the last test holds the next floating element to it.
// Dynamic imports on purpose: the Svelte loader of test/setup.ts and the Tauri mocks must exist before these load.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { flushSync, mount, tick, unmount } = await import("svelte");
const { toast } = await import("@codeatlasdev/ui");
const { overlayRects, startHitMap } = await import("./hit.ts");
const { default: Harness } = await import("../../../test/CornerHarness.svelte");
const { default: ErrorToasts } = await import("#lib/errors/ErrorToasts.svelte");
const { errors } = await import("#lib/errors/errors.svelte.ts");
const { corner } = await import("#lib/shell/corner.svelte.ts");
const { keepClearOfCorner } = await import("#lib/shell/cornerClear.ts");
const { docks } = await import("#lib/stores/docks.svelte.ts");
const { default: WorkspaceRail } = await import("#lib/shell/WorkspaceRail.svelte");
const { default: CrewViewBar } = await import("#lib/crew/CrewViewBar.svelte");

const realMatchMedia = window.matchMedia;
const mounted = [];
function show(Component, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Component, { target, props }));
	mounted.push(() => (unmount(app), target.remove()));
	return app;
}
beforeEach(() => {
	// Reduce motion: cards appear at once.
	window.matchMedia = (q) => ({
		matches: q.includes("reduce"),
		media: q,
		addEventListener() {},
		removeEventListener() {},
	});
	localStorage.clear();
});
afterEach(() => {
	mounted.splice(0).forEach((done) => done());
	toast.items.slice().forEach((t) => toast.remove(t.id));
	errors.toasts = [];
	corner.reset();
	docks.sidebar = true;
	window.matchMedia = realMatchMedia;
	document.body.innerHTML = "";
});

/** Svelte's writes, then the hit map's measure frame and the ones it follows with. */
async function settle() {
	flushSync();
	await tick();
	for (let i = 0; i < 6; i++) {
		const { promise, resolve } = Promise.withResolvers();
		requestAnimationFrame(resolve);
		await promise;
	}
	flushSync();
}

/** Give `el` a box of its own and say whether the hit map sends it. */
let nth = 0;
function sent(el) {
	expect(el).toBeTruthy();
	const x = 600 + ++nth;
	el.getBoundingClientRect = () => new DOMRect(x, 500, 300, 80);
	return overlayRects().some((r) => r.x === x && r.w === 300);
}

test("every corner card is the page's to click: toast, error toast, alert and suggestion", async () => {
	const h = show(Harness);
	show(ErrorToasts);
	h.set([
		{ id: "crash", kind: "alert", title: "Atlas closed unexpectedly" },
		{ id: "tip", kind: "suggestion", title: "Atlas was updated" },
	]);
	toast.success("Copied");
	errors.toasts = [{ id: 1, report: { message: "boom", stack: "", where: "x" }, repeats: 0 }];
	await settle();
	const cards = [...document.querySelectorAll("#atlas-corner [data-corner-card] .card")];
	// The suggestion waits behind the alerts; the kit toast, the error toast and the alert are up.
	expect(cards.length).toBeGreaterThanOrEqual(3);
	expect(cards.map(sent)).toEqual(cards.map(() => true));
});

test("the workspace rail's edge strip and first-run hint are sent, the rail itself only while it is out", async () => {
	docks.sidebar = true;
	show(WorkspaceRail);
	await settle();
	expect(sent(document.querySelector(".hot-zone"))).toBe(true);
	expect(sent(document.querySelector(".edge-hint"))).toBe(true);
	expect(sent(document.querySelector(".rail"))).toBe(false);
	document.querySelector(".edge-hint").click();
	await settle();
	expect(sent(document.querySelector(".rail"))).toBe(true);
});

test("the crew view switcher and its hint are sent while they can be clicked", async () => {
	show(CrewViewBar);
	await settle();
	expect(sent(document.querySelector(".bar"))).toBe(false);
	const hint = document.querySelector(".edge-hint");
	expect(sent(hint)).toBe(true);
	hint.click();
	await settle();
	expect(sent(document.querySelector(".bar"))).toBe(true);
});

test("a card the column moves is sent again at its new place", async () => {
	const h = show(Harness);
	h.set([{ id: "t", kind: "toast", title: "Saved" }]);
	await settle();
	let y = 700;
	document.querySelector(".card").getBoundingClientRect = () => new DOMRect(900, y, 300, 60);
	const payloads = [];
	const stop = startHitMap(async (_cmd, args) => payloads.push(args.hit.rects));
	await settle();
	// The terminal's "Jump to bottom" lifts the column: no node is added or removed.
	y = 640;
	const pane = document.createElement("div");
	const jump = document.createElement("button");
	pane.append(jump);
	jump.getBoundingClientRect = () => new DOMRect(900, 700, 100, 24);
	document.body.append(pane);
	await settle();
	payloads.length = 0;
	// The kit's own `layerchange` carries a detail its listeners read: the corner must not send it bare.
	let bare = 0;
	const onLayer = (e) => void (e.detail || bare++);
	document.addEventListener("layerchange", onLayer);
	y = 600;
	const lift = keepClearOfCorner(jump, true);
	await settle();
	stop();
	lift.destroy();
	document.removeEventListener("layerchange", onLayer);
	expect(bare).toBe(0);
	expect(payloads.at(-1)).toContainEqual({ x: 900, y: 600, w: 300, h: 60 });
});

/** Tags of `markup` whose static `class` list has `name`. */
function tagsWith(markup, name) {
	const tags = [];
	for (const m of markup.matchAll(/\bclass="([^"]*)"/g)) {
		if (!m[1].split(/\s+/).includes(name)) continue;
		const start = markup.lastIndexOf("<", m.index);
		let depth = 0;
		let end = start;
		for (; end < markup.length; end++) {
			if (markup[end] === "{") depth++;
			else if (markup[end] === "}") depth--;
			else if (markup[end] === ">" && !depth) break;
		}
		tags.push(markup.slice(start, end + 1));
	}
	return tags;
}

test("a `position: fixed` element either takes no pointer or is in the hit map", async () => {
	const src = Bun.fileURLToPath(new URL("../../", import.meta.url));
	const files = {};
	for await (const f of new Glob("**/*.{svelte,css}").scan({ cwd: src })) {
		const path = f.replaceAll("\\", "/");
		// Separate windows: no native view under them.
		if (/^routes\/(dock|shots|tray)\//.test(path)) continue;
		files[path] = (await Bun.file(src + f).text()).replace(/\/\*[\s\S]*?\*\/|<!--[\s\S]*?-->/g, "");
	}
	const markup = Object.entries(files).filter(([f]) => f.endsWith(".svelte"));
	const missing = [];
	let checked = 0;
	for (const [file, text] of Object.entries(files)) {
		const css = file.endsWith(".css")
			? text
			: [...text.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map((m) => m[1]).join("\n");
		const rules = [...css.matchAll(/([^{};]+)\{([^{}]*)\}/g)].map((m) => [m[1].trim(), m[2]]);
		for (const [selector, body] of rules) {
			if (!/position:\s*fixed/.test(body)) continue;
			const passThrough = rules.some(([s, b]) => s === selector && /pointer-events:\s*none/.test(b));
			if (passThrough) continue;
			const names = [
				...selector
					.split(/\s+/)
					.at(-1)
					.matchAll(/\.([\w-]+)/g),
			].map((m) => m[1]);
			const name = names.at(-1) ?? selector;
			const scope = file.endsWith(".css") ? markup : [[file, text]];
			for (const [f, body] of scope) {
				for (const tag of tagsWith(body.replace(/<style[\s\S]*?<\/style>/g, ""), names[0] ?? name)) {
					checked++;
					if (!tag.includes("data-native-cover")) missing.push(`${f}: ${selector}`);
				}
			}
		}
	}
	expect(checked).toBeGreaterThan(8);
	expect([...new Set(missing)]).toEqual([]);
});
