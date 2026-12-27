// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The deck on the real store: a face per crewmate, and a click goes to that crewmate's chat.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Tooltip");
const { flushSync, mount, unmount, tick } = await import("svelte");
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

	test("past seven crewmates it shows seven faces and +N for the rest", () => {
		serve(Array.from({ length: 11 }, (_, i) => mate(`m${i}`, `Mate${i}`)));
		const target = render(CrewDeck);
		expect(target.querySelectorAll("button.mate")).toHaveLength(7);
		expect(target.querySelector(".more").textContent.trim()).toBe("+4");
	});
});
