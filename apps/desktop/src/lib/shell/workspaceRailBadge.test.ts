// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The Needs-you count on the Crew tile of the workspace rail. It sat inside the tile's button, so the kit's dev audit
// took it for the button's one label and reported `optical-center` (13.9 px below the middle): it is a corner badge, a
// sibling of the button, and the count is still told to a screen reader.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: WorkspaceRail } = await import("./WorkspaceRail.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});

async function render(needing: number) {
	crew.servers = [
		{
			key: "ssh:atlas-crew@north",
			name: "north",
			ok: true,
			conn: "ok",
			crewmates: Array.from({ length: needing }, (_, i) => ({
				id: `c${i}`,
				name: `C${i}`,
				state: "needs_you",
			})),
		},
	];
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(WorkspaceRail, { target }));
	done = () => (unmount(app), target.remove());
	await tick();
	return target;
}

test("the Needs-you count is not text inside a button, and says how many to a screen reader", async () => {
	const t = await render(3);
	const badge = t.querySelector(".needs-badge");
	expect(badge.textContent.trim()).toBe("3");
	expect(badge.closest("button")).toBeNull();
	expect(badge.getAttribute("aria-label")).toContain("3");
});

test("nobody needs you: no badge; ten or more read 9+", async () => {
	expect((await render(0)).querySelector(".needs-badge")).toBeNull();
	done?.();
	expect((await render(12)).querySelector(".needs-badge").textContent.trim()).toBe("9+");
});
