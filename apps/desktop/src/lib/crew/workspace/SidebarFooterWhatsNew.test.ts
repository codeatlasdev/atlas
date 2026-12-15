// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// "What's new in the Crew" in the footer menu, on the real footer and the real kit menu: it opens the app's own release
// notes (the What's new sheet), never the browser, and a dot says there is news once after the app version changes.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.useRealKit(
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuLabel",
);

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: SidebarFooter } = await import("./SidebarFooter.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { updates } = await import("#lib/stores/updates.svelte.ts");
const { api } = await import("#lib/api.ts");
const { whatsNew } = await import("#lib/crew/whatsNew.svelte.ts");

const settle = async () => (flushSync(), await tick(), await new Promise((r) => setTimeout(r, 30)));
const item = () =>
	[...document.querySelectorAll("[role=menuitem]")].find((e) =>
		e.textContent.includes("What's new in the Crew"),
	);

const opened: string[] = [];
const realOpen = api.openUrl;
let done;
beforeEach(() => {
	localStorage.clear();
	whatsNew.reload();
	opened.length = 0;
	api.openUrl = async (url) => void opened.push(url);
	updates.info = { app: { version: "1.5.0-alpha.29" } };
	// The sheet's notes are the What's new sheet's own business (and a shared store): opening it here reads none.
	spyOn(updates, "loadNotes").mockImplementation(async () => {});
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{ key: "ssh:atlas-crew@one", name: "atlas-crew@one", ok: true, conn: "ok", crewmates: [] },
	];
});
afterEach(() => {
	done?.();
	done = undefined;
	api.openUrl = realOpen;
	updates.info = null;
	updates.whatsNewOpen = false;
	mock.restore();
});

async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(SidebarFooter, { target, props: { onintegrations() {}, onsettings() {}, onhelp() {} } }),
	);
	done = () => (unmount(app), target.remove());
	await tick();
	return target;
}

test("the menu has What's new in the Crew and it opens the app's What's new sheet, not the browser", async () => {
	const target = await render();
	target.querySelector(".footer-pill").click();
	await settle();
	expect(item()).toBeTruthy();
	item().click();
	await settle();
	expect(updates.whatsNewOpen).toBe(true);
	expect(opened).toEqual([]);
});

test("after the app version changes a dot shows on the pill and the item, and opening the item clears it for good", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.28");
	whatsNew.reload();
	const target = await render();
	expect(target.querySelector(".footer-pill .news-dot")).not.toBeNull();
	target.querySelector(".footer-pill").click();
	await settle();
	expect(item().querySelector(".news-dot")).not.toBeNull();
	item().click();
	await settle();
	expect(target.querySelector(".news-dot")).toBeNull();

	// A new window of the same version: nothing left to say.
	done();
	whatsNew.reload();
	const again = await render();
	expect(again.querySelector(".news-dot")).toBeNull();
	// Until the next update.
	updates.info = { app: { version: "1.5.0-alpha.30" } };
	await settle();
	expect(again.querySelector(".footer-pill .news-dot")).not.toBeNull();
});

test("without a known app version there is nothing to flag", async () => {
	updates.info = null;
	const target = await render();
	expect(target.querySelector(".news-dot")).toBeNull();
});
