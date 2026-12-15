// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The ⌘K palette of the Crew: its crewmates come in the order the sidebar's ⌘1…⌘9 use, each wearing the presence every
// other surface shows, and every command it lists does what its name says (the "Keyboard shortcuts" entry used to open the
// first-run tour).
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Dialog", "Kbd");
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Palette } = await import("./CrewPalette.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const mate = (id, name, extra = {}) => ({
	id,
	name,
	role: "",
	agent: "omp",
	approval: "ask",
	state: "idle",
	queued: 0,
	...extra,
});
let done;
afterEach(() => {
	done?.();
	done = undefined;
});
async function render(props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(Palette, {
			target,
			props: { open: true, onclose() {}, onSelectCrewmate() {}, commands: [], ...props },
		}),
	);
	done = () => (unmount(app), target.remove());
	await tick();
	await new Promise((r) => setTimeout(r, 30));
	return document.body;
}
const rows = () => [...document.querySelectorAll(".pal-row")];
const title = (r) => r.querySelector(".pal-title").childNodes[0].textContent.trim();

test("crewmates show in the order they are given (the sidebar's), a command row runs its own action, and an unreachable server's crew wears Offline", async () => {
	crew.servers = [
		{
			key: "h1",
			name: "box",
			ok: false,
			conn: "unreachable",
			crewmates: [mate("a", "Ana"), mate("b", "Bo")],
		},
	];
	const ran = [];
	const body = await render({
		crewmates: [
			{ hostKey: "h1", crewmate: mate("b", "Bo") },
			{ hostKey: "h1", crewmate: mate("a", "Ana") },
		],
		commands: [
			{ id: "shortcuts", name: "Keyboard shortcuts", icon: () => {}, run: () => ran.push("keyboard") },
		],
	});
	expect(rows().map(title)).toEqual(["Bo", "Ana", "Keyboard shortcuts"]);
	expect(rows()[0].textContent).toContain("Offline");
	rows()[2].click();
	expect(ran).toEqual(["keyboard"]);
	expect(body).toBeDefined();
});
