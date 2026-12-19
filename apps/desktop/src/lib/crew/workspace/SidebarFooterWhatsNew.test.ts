// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// "What's new in the Crew" in the footer menu, on the real footer and the real kit menu: it opens the What's new sheet
// scoped to the Crew, never the browser, and a dot says there is news once a release since the last version seen has a
// Crew entry (#1320); a release with nothing for the Crew leaves it dark.
const NOTES = {
	"1.5.0-alpha.29": "### Added\n- **Terminal: faster scrollback.** body <!-- areas: terminal -->",
	"1.5.0-alpha.30": "### Added\n- **Desktop: a crewmate creator.** body <!-- areas: crew, desktop -->",
};
let reads = 0;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => {
		if (cmd !== "releases_between") return {};
		reads++;
		return Object.entries(NOTES)
			.filter(([v]) => v >= a.from && v <= a.to)
			.reverse()
			.map(([version, notes]) => ({ version, url: "", published_at: "2026-12-01", notes }));
	},
}));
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
	reads = 0;
	updates.info = { app: { version: "1.5.0-alpha.30" } };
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
	updates.whatsNewScope = null;
	updates.whatsNewSince = null;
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

test("the menu has What's new in the Crew and it opens the What's new sheet scoped to the Crew, not the browser", async () => {
	const target = await render();
	target.querySelector(".footer-pill").click();
	await settle();
	expect(item()).toBeTruthy();
	item().click();
	await settle();
	expect(updates.whatsNewOpen).toBe(true);
	expect(updates.whatsNewScope).toBe("crew");
	expect(opened).toEqual([]);
});

test("a release since the last seen version with a Crew entry lights the dot; opening the item clears it for good", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.29");
	whatsNew.reload();
	const target = await render();
	await settle();
	expect(target.querySelector(".footer-pill .news-dot")).not.toBeNull();
	target.querySelector(".footer-pill").click();
	await settle();
	expect(item().querySelector(".news-dot")).not.toBeNull();
	item().click();
	await settle();
	expect(target.querySelector(".news-dot")).toBeNull();
	// The sheet opened on the versions after the one last seen.
	expect(updates.whatsNewSince).toBe("1.5.0-alpha.29");

	// A new window of the same version: nothing left to say, and nothing to read.
	done();
	whatsNew.reload();
	reads = 0;
	const again = await render();
	await settle();
	expect(again.querySelector(".news-dot")).toBeNull();
	expect(reads).toBe(0);
});

test("a desktop update with nothing for the Crew leaves the dot dark", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.28");
	updates.info = { app: { version: "1.5.0-alpha.29" } };
	whatsNew.reload();
	const target = await render();
	await settle();
	expect(reads).toBeGreaterThan(0);
	expect(target.querySelector(".news-dot")).toBeNull();
});

test("a skipped version: the Crew entry of the older of two updates still lights the dot", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.28");
	updates.info = { app: { version: "1.5.0-alpha.31" } };
	whatsNew.reload();
	const target = await render();
	await settle();
	expect(target.querySelector(".footer-pill .news-dot")).not.toBeNull();
});

test("a first run takes the running version as seen: no dot, no read", async () => {
	const target = await render();
	await settle();
	expect(target.querySelector(".news-dot")).toBeNull();
	expect(localStorage.getItem("crew:whats-new:seen")).toBe("1.5.0-alpha.30");
	expect(reads).toBe(0);
});

test("a crew server that now runs a newer Atlas lights the dot even with no Crew entry; this computer's own server does not", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.30");
	localStorage.setItem(
		"crew:whats-new:servers",
		JSON.stringify({ "ssh:atlas-crew@one": "1.5.0-alpha.29", "": "1.5.0-alpha.29" }),
	);
	whatsNew.reload();
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true, version: "1.5.0-alpha.30" },
		{
			key: "ssh:atlas-crew@one",
			name: "atlas-crew@one",
			ok: true,
			conn: "ok",
			crewmates: [],
			version: "1.5.0-alpha.28",
		},
	];
	const target = await render();
	await settle();
	// A server that went back (a rollback) is not news.
	expect(target.querySelector(".news-dot")).toBeNull();
	crew.servers[1] = { ...crew.servers[1], version: "1.5.0-alpha.30" };
	await settle();
	expect(target.querySelector(".footer-pill .news-dot")).not.toBeNull();
	// The sheet counts the news from the version the server was on.
	target.querySelector(".footer-pill").click();
	await settle();
	item().click();
	await settle();
	expect(updates.whatsNewSince).toBe("1.5.0-alpha.29");
	expect(target.querySelector(".news-dot")).toBeNull();
});

test("without a known app version there is nothing to flag", async () => {
	updates.info = null;
	const target = await render();
	expect(target.querySelector(".news-dot")).toBeNull();
});
