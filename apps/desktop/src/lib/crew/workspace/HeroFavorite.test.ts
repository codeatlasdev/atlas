// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The first mate card at the top of the sidebar, against the real component and the real store: it always shows the
// crewmate's face (a working crewmate used to be a blob of three dots instead), and says what it does now.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit(
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuSub",
	"DropdownMenu/DropdownMenuSubTrigger",
	"DropdownMenu/DropdownMenuRadioGroup",
	"DropdownMenu/DropdownMenuRadioItem",
	"ContextMenu",
);
const { flushSync, mount, unmount } = await import("svelte");
const { default: HeroFavorite } = await import("./HeroFavorite.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const mate = {
	id: "c1",
	name: "Nami",
	role: "Backend",
	agent: "omp",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
};
// The globe of a crewmate: `CrewmateFace` draws every face of the crew in this one viewBox.
const FACE = 'svg[viewBox="-90 -170 608 608"]';

let done;
afterEach(() => {
	done?.();
	done = undefined;
});

function render(crewmate, props = {}) {
	crew.servers = [{ key: "h1", name: "box", ok: true, crewmates: [crewmate] }];
	const target = document.createElement("div");
	document.body.append(target);
	const hero = { hostKey: "h1", crewmate };
	const app = flushSync(() =>
		mount(HeroFavorite, { target, props: { hero, active: false, onselect() {}, ...props } }),
	);
	done = () => (unmount(app), target.remove());
	return target;
}

describe("the first mate card", () => {
	// Regression: a working first mate showed three bouncing dots on a coloured disc and no face at all.
	test("a working first mate still shows its face, and no dots", () => {
		const target = render({ ...mate, state: "working", running_task: { id: "t1" } });
		expect(target.querySelector(`.hero-btn ${FACE}`)).not.toBeNull();
		expect(target.querySelector(".dot")).toBeNull();
	});

	test("an idle first mate shows its face and the last thing it said, as plain text", () => {
		const target = render({
			...mate,
			last: { text: "Done: **fixed** the `router`", state: "done", ts: Date.now() },
		});
		expect(target.querySelector(`.hero-btn ${FACE}`)).not.toBeNull();
		expect(target.querySelector(".hero-line").textContent.trim()).toBe("Done: fixed the router");
	});

	test("a working first mate says it is working instead of its last line", () => {
		const target = render({
			...mate,
			state: "working",
			running_task: { id: "t1" },
			last: { text: "an old line", state: "done", ts: Date.now() - 1000 },
		});
		const line = target.querySelector(".hero-line");
		expect(line.textContent).not.toContain("an old line");
		expect(line.textContent.trim().length).toBeGreaterThan(0);
	});

	test("the card is one button for the chat and keeps the crewmate's menu", () => {
		let opened = 0;
		const target = render(mate, { onselect: () => opened++ });
		target.querySelector(".hero-btn").click();
		expect(opened).toBe(1);
		expect(target.querySelector(".hero-more .crewmate-more")).not.toBeNull();
	});
});
