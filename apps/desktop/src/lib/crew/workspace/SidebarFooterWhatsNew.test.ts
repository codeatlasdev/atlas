// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, mock, test } from "bun:test";
import { buildNews } from "../../../../../../scripts/crew-news-data.ts";
import { mockModule } from "../../../../test/mockModule.ts";
import { tauriMock } from "../../../../test/tauri.ts";

// "What's new in the Crew" in the footer menu, on the real footer and the real kit menu: it opens the page of the Crew's
// headlines (never the browser), and a dot says there is news once a version since the last one seen has a headline to try
// (#1224). The news is the app's own bundle, so none of it reads the network; the data is the producer's real output
// (scripts/crew-news.ts, from a CHANGELOG), a version with nothing for the Crew leaves the dot dark.
const CHANGELOG = [
	"## [1.5.0-alpha.31] - 2026-12-17",
	"### Added",
	"- **Desktop: a terminal font.** b <!-- areas: desktop -->",
	"## [1.5.0-alpha.30] - 2026-12-16",
	"### Added",
	"- **Crew: a creator.** b <!-- areas: crew, desktop -->",
	"  Try: Open a crewmate and press Look.",
	"## [1.5.0-alpha.29] - 2026-12-15",
	"### Added",
	"- **Crew: older.** b <!-- areas: crew -->",
	"  Try: Do the older thing.",
	"## [1.5.0-alpha.28] - 2026-12-14",
	"### Added",
	"- **Terminal: faster scrollback.** b <!-- areas: terminal -->",
].join("\n");
const DATA = buildNews(CHANGELOG, { en: {}, "pt-BR": {} });
await mockModule("#lib/crew/news.gen.json", () => ({ default: DATA }));

let calls: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => {
		calls.push(cmd);
		return {};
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
	calls = [];
	updates.info = { app: { version: "1.5.0-alpha.30" } };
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
	whatsNew.close();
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

test("the menu has What's new in the Crew and it opens the page of the Crew's headlines, not the browser", async () => {
	const target = await render();
	target.querySelector(".footer-pill").click();
	await settle();
	expect(item()).toBeTruthy();
	item().click();
	await settle();
	expect(whatsNew.pageOpen).toBe(true);
	expect(updates.whatsNewOpen).toBe(false);
	expect(opened).toEqual([]);
});

test("a version since the last seen one with a headline to try lights the dot; opening the item clears it for good", async () => {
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
	// The page counts from the version last seen, and keeps its headlines after the dot is gone.
	expect(whatsNew.view.since).toBe("1.5.0-alpha.29");
	expect(whatsNew.view.releases.map((r) => r.version)).toEqual(["1.5.0-alpha.30"]);

	// A new window of the same version: nothing left to say.
	done();
	whatsNew.reload();
	const again = await render();
	await settle();
	expect(again.querySelector(".news-dot")).toBeNull();
});

test("the dot and the page need no network: the news is the app's own", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.29");
	whatsNew.reload();
	const target = await render();
	await settle();
	expect(target.querySelector(".footer-pill .news-dot")).not.toBeNull();
	target.querySelector(".footer-pill").click();
	await settle();
	item().click();
	await settle();
	expect(whatsNew.view.releases.length).toBe(1);
	expect(calls).not.toContain("releases_between");
});

test("a desktop update with nothing for the Crew leaves the dot dark", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.30");
	updates.info = { app: { version: "1.5.0-alpha.31" } };
	whatsNew.reload();
	const target = await render();
	await settle();
	expect(target.querySelector(".news-dot")).toBeNull();
});

test("a skipped version: both versions' headlines are on the page, newest first", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.28");
	updates.info = { app: { version: "1.5.0-alpha.31" } };
	whatsNew.reload();
	const target = await render();
	await settle();
	expect(target.querySelector(".footer-pill .news-dot")).not.toBeNull();
	await whatsNew.open();
	expect(whatsNew.view.releases.map((r) => r.version)).toEqual(["1.5.0-alpha.30", "1.5.0-alpha.29"]);
	expect(whatsNew.view.upToDate).toBe(false);
});

test("nothing new: the page says so and shows the last release with something to try", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.30");
	whatsNew.reload();
	await whatsNew.open();
	expect(whatsNew.view.upToDate).toBe(true);
	expect(whatsNew.view.releases).toEqual([]);
	expect(whatsNew.view.latest.version).toBe("1.5.0-alpha.30");
});

test("a first run takes the running version as seen: no dot, nothing new", async () => {
	const target = await render();
	await settle();
	expect(target.querySelector(".news-dot")).toBeNull();
	expect(localStorage.getItem("crew:whats-new:seen")).toBe("1.5.0-alpha.30");
	await whatsNew.open();
	expect(whatsNew.view.upToDate).toBe(true);
});

test("a crew server that now runs a newer Atlas lights the dot even with no headline; a server that went back does not", async () => {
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
	// The page counts the news from the version the server was on.
	target.querySelector(".footer-pill").click();
	await settle();
	item().click();
	await settle();
	expect(whatsNew.view.since).toBe("1.5.0-alpha.29");
	expect(target.querySelector(".news-dot")).toBeNull();
});

test("the full notes are one button away: the Crew's release notes sheet from the version the page counted from", async () => {
	localStorage.setItem("crew:whats-new:seen", "1.5.0-alpha.29");
	whatsNew.reload();
	await whatsNew.open();
	whatsNew.openFullNotes();
	expect(whatsNew.pageOpen).toBe(false);
	expect(updates.whatsNewOpen).toBe(true);
	expect(updates.whatsNewScope).toBe("crew");
	expect(updates.whatsNewSince).toBe("1.5.0-alpha.29");
});

test("without a known app version there is nothing to flag", async () => {
	updates.info = null;
	const target = await render();
	expect(target.querySelector(".news-dot")).toBeNull();
});
