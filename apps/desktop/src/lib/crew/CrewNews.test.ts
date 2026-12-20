// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { buildNews } from "../../../../../scripts/crew-news-data.ts";
import { inLocale } from "../../../test/locale.ts";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";

// The page of What's new in the Crew on the real kit Drawer, the real store and the producer's real data: one try-this per
// headline, in the display language, and **Show me** opens the right screen (#1224).
const CHANGELOG = [
	"## [1.5.0-alpha.32] - 2026-12-21",
	"### Added",
	"- **Crew: invite a person with a link.** b <!-- areas: crew, desktop -->",
	"  Try: Open the settings of a crew server, choose People and press `Invite someone`. <!-- show: server-people -->",
	"- **Crew: join with a code.** b <!-- areas: crew -->",
	"  Try: Press Add a crew server and choose Join with a code or link. <!-- show: join-server -->",
	"- **Crew: a thing with no screen.** b <!-- areas: crew -->",
	"  Try: Ask a crewmate twice.",
	"- **Crew: made for the phone only.** b <!-- areas: crew -->",
	"  Try: Open the phone app. <!-- show: server-settings -->",
	"## [1.5.0-alpha.31] - 2026-12-17",
	"### Added",
	"- **Crew: older.** b <!-- areas: crew -->",
	"  Try: Do the older thing.",
].join("\n");
const PT = {
	crew_news_invite_a_person_with_a_link_title: "Convide uma pessoa com um link",
	crew_news_invite_a_person_with_a_link_try:
		"Abra as configurações de um crew server, escolha Pessoas e use `Convidar alguém`.",
};
const DATA = buildNews(CHANGELOG, { en: {}, "pt-BR": PT });
await mockModule("#lib/crew/news.gen.json", () => ({ default: DATA }));
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../test/uiKit.ts")).useRealKit("Drawer", "Button");

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: CrewNews } = await import("./CrewNews.svelte");
const { whatsNew } = await import("#lib/crew/whatsNew.svelte.ts");
const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { updates } = await import("#lib/stores/updates.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");

let done;
beforeEach(() => {
	localStorage.clear();
	updates.info = { app: { version: "1.5.0-alpha.32" } };
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
	crewOnboarding.open = false;
	crewOnboarding.mode = "ssh";
	updates.crewServer = null;
});
afterEach(() => {
	done?.();
	done = undefined;
	whatsNew.close();
	whatsNew.view = null;
	updates.info = null;
});

async function show(seen) {
	localStorage.setItem("crew:whats-new:seen", seen);
	whatsNew.reload();
	await whatsNew.open();
	const app = flushSync(() => mount(CrewNews, { target: document.body }));
	done = () => unmount(app);
	await tick();
}
const text = () => document.body.textContent;
const buttons = () =>
	[...document.querySelectorAll("button")].filter((b) => b.textContent.trim() === "Show me");

test("each headline has exactly one try-this, newest version first, with its date", async () => {
	await show("1.5.0-alpha.30");
	const titles = [...document.querySelectorAll("h3")].map((h) => h.textContent.trim());
	expect(titles).toEqual([
		"Invite a person with a link",
		"Join with a code",
		"A thing with no screen",
		"Made for the phone only",
		"Older",
	]);
	expect(document.querySelectorAll(".try").length).toBe(titles.length);
	expect([...document.querySelectorAll("h2.num")].map((h) => h.textContent.trim())).toEqual([
		"1.5.0-alpha.32",
		"1.5.0-alpha.31",
	]);
	expect(text()).toContain("New since 1.5.0-alpha.30");
	// A code span in the line is code, not backticks.
	expect(document.querySelector(".try code").textContent).toBe("Invite someone");
});

test("the page reads in Portuguese with the translated lines, and English for a line not yet translated", async () => {
	await inLocale("pt-BR", async () => {
		await show("1.5.0-alpha.30");
		expect(document.querySelector("h3").textContent.trim()).toBe("Convide uma pessoa com um link");
		expect(document.querySelector(".try").textContent).toContain("Abra as configurações de um crew server");
		expect(text()).toContain("Experimente");
		expect(text()).toContain("Novo desde 1.5.0-alpha.30");
		expect(buttons().length).toBe(0);
		expect([...document.querySelectorAll("button")].some((b) => b.textContent.trim() === "Mostrar")).toBe(
			true,
		);
	});
});

test("Show me is drawn where a screen is named and known, and a headline with none has no button", async () => {
	await show("1.5.0-alpha.30");
	// invite, join and the phone-only one name a screen; "a thing with no screen" and "older" do not.
	expect(buttons().length).toBe(3);
	expect(document.querySelector("li:nth-child(3) button")).toBeNull();
});

test("Show me on the join headline opens Add a crew server on its join way in, and the page closes", async () => {
	await show("1.5.0-alpha.30");
	buttons()[1].click();
	flushSync();
	expect(crewOnboarding.open).toBe(true);
	expect(crewOnboarding.start).toBe("connect");
	expect(crewOnboarding.mode).toBe("join");
	expect(whatsNew.pageOpen).toBe(false);
});

test("Show me on a server screen opens that page of the crew server; with no server it opens Add a crew server", async () => {
	await show("1.5.0-alpha.30");
	buttons()[0].click();
	flushSync();
	expect(crewOnboarding.open).toBe(true);
	expect(updates.crewServer).toBeNull();

	crewOnboarding.open = false;
	done();
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		{ key: "ssh:atlas-crew@one", name: "one", ok: true, conn: "ok", crewmates: [] },
	];
	await show("1.5.0-alpha.30");
	buttons()[0].click();
	flushSync();
	expect(ws.appMode).toBe("crew");
	expect(updates.crewServer).toEqual({ section: "people" });
	expect(crewOnboarding.open).toBe(false);
});

test("up to date: it says so and shows the last release with something to try", async () => {
	await show("1.5.0-alpha.32");
	expect(text()).toContain("You're up to date");
	expect(text()).toContain("Nothing new in the Crew since 1.5.0-alpha.32");
	expect([...document.querySelectorAll("h2.num")].map((h) => h.textContent.trim())).toEqual([
		"1.5.0-alpha.32",
	]);
	expect(document.querySelectorAll(".try").length).toBe(4);
});

test("the full notes button leaves for the Crew's release notes", async () => {
	await show("1.5.0-alpha.30");
	[...document.querySelectorAll("button")]
		.find((b) => b.textContent.includes("Every change for the Crew"))
		.click();
	flushSync();
	expect(updates.whatsNewScope).toBe("crew");
	expect(updates.whatsNewSince).toBe("1.5.0-alpha.30");
	updates.whatsNewOpen = false;
});
