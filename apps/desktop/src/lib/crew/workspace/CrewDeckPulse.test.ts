// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The pulse and the deck on the real store: what the crew is doing is read from the crewmates themselves, and a click
// goes where it says (Needs you, or that crewmate's chat).
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Tooltip");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewPulse } = await import("./CrewPulse.svelte");
const { default: CrewDeck } = await import("./CrewDeck.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewView } = await import("#lib/crew/crewView.svelte.ts");
const { crewNav } = await import("./navigate.svelte.ts");

const mate = (id, name, state = "idle", extra = {}) => ({
	id,
	name,
	role: "",
	agent: "omp",
	approval: "ask",
	mode: "ask",
	state,
	queued: 0,
	...extra,
});
const serve = (crewmates) => (crew.servers = [{ key: "h1", name: "box", ok: true, crewmates }]);

let done;
beforeEach(() => {
	localStorage.clear();
	crewView.value = "chat";
	crewNav.closePanel();
});
afterEach(() => {
	mock.restore();
	done?.();
	done = undefined;
});
function render(Component) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Component, { target, props: {} }));
	done = () => (unmount(app), target.remove());
	return target;
}

describe("the crew pulse", () => {
	test("says how many work and how many wait, and the waiting part opens Needs you", async () => {
		serve([
			mate("a", "Ana", "working", { running_task: { id: "t1" } }),
			mate("b", "Bo", "working", { running_task: { id: "t2" } }),
			mate("c", "Cy", "needs_you"),
			mate("d", "Di"),
		]);
		const target = render(CrewPulse);
		expect(target.textContent).toContain("2 working");
		const needs = target.querySelector("button.needs");
		expect(needs.textContent.trim()).toBe("1 needs you");
		needs.click();
		await tick();
		expect(crewView.value).toBe("attention");
	});

	test("with everybody idle it says the crew is quiet and offers no button", () => {
		serve([mate("a", "Ana"), mate("b", "Bo")]);
		const target = render(CrewPulse);
		expect(target.textContent.trim()).toBe("All quiet");
		expect(target.querySelector("button")).toBeNull();
	});

	test("follows the crew live: a crewmate that starts to wait changes the line", async () => {
		serve([mate("a", "Ana"), mate("b", "Bo")]);
		const target = render(CrewPulse);
		serve([mate("a", "Ana", "needs_you"), mate("b", "Bo", "needs_you")]);
		await tick();
		expect(target.querySelector("button.needs").textContent.trim()).toBe("2 need you");
	});
});

describe("the deck", () => {
	test("every crewmate stands on it with a face, and a click opens that crewmate's chat", async () => {
		serve([mate("a", "Ana"), mate("b", "Bo"), mate("c", "Cy")]);
		const select = spyOn(crew, "select").mockResolvedValue(undefined);
		crewView.value = "board";
		const target = render(CrewDeck);
		const buttons = [...target.querySelectorAll("button.mate")];
		expect(buttons.map((b) => b.getAttribute("aria-label"))).toEqual([
			"Open the chat with Ana",
			"Open the chat with Bo",
			"Open the chat with Cy",
		]);
		for (const b of buttons) expect(b.querySelector('svg[viewBox="-90 -170 608 608"]')).not.toBeNull();
		buttons[1].click();
		await tick();
		expect(select.mock.calls).toEqual([["h1", "b"]]);
		expect(crewView.value).toBe("chat");
	});

	test("past eight crewmates it shows eight faces and +N for the rest", () => {
		serve(Array.from({ length: 11 }, (_, i) => mate(`m${i}`, `Mate${i}`)));
		const target = render(CrewDeck);
		expect(target.querySelectorAll("button.mate")).toHaveLength(8);
		expect(target.querySelector(".more").textContent.trim()).toBe("+3");
	});
});
