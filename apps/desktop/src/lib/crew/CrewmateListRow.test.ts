// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, describe, expect, mock, spyOn, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../test/tauri.ts";

// The row of a crewmate in the sidebar (#685) against the real component and the real kit menu: a paused or archived
// crewmate carries a chip in the shared presence vocabulary, an archived one is dimmed but stays, and the "…" is the
// crewmate's one menu: a real button on the tab order that Enter opens, Escape closes and gives focus back to.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../test/uiKit.ts")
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
// The row's enter and crossfade transitions run `Element.animate`; happy-dom rejects an animation cancelled by unmount
// as an unhandled error, which says nothing about the row. The animation itself is not what these tests are about.
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Row } = await import("./CrewmateListRow.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("./workspace/navigate.svelte.ts");
const { firstMate } = await import("./workspace/firstMate.svelte.ts");

const crewmate = {
	id: "c1",
	name: "Nami",
	role: "",
	agent: "omp",
	approval: "ask",
	mode: "ask",
	state: "idle",
	queued: 0,
};
/** Every row mounted: one left behind keeps the app's clock ticking slowly for the files after this one. */
const mounted: (() => void)[] = [];
const done = () => {
	while (mounted.length) mounted.pop()!();
};
afterEach(() => {
	done();
	crewNav.closePanel();
	mock.restore();
});

/** Mounts the row of `crewmate` on a crew server that has statuses (`statusCap`), so its menu offers the status actions. */
function setup(props = {}, statusCap = true) {
	const mate = props.crewmate ?? crewmate;
	// Another crewmate comes first: the first one is the first mate (the hero), whose menu says Remove instead.
	crew.servers = [
		{
			key: "h1",
			name: "box",
			ok: true,
			statusCap,
			crewmates: [{ ...crewmate, id: "c0", name: "Zed" }, mate],
		},
	];
	localStorage.clear();
	firstMate.reload();
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Row, { target, props: { hostKey: "h1", crewmate: mate, ...props } }));
	mounted.push(() => (unmount(app), target.remove()));
	return { target };
}
const settle = async () => (flushSync(), await tick(), await new Promise((r) => setTimeout(r, 30)));
const more = (t: Element) => t.querySelector(".crewmate-more") as HTMLElement;
const openMenu = async (t: Element) => {
	more(t).click();
	await settle();
};
const menu = () => document.querySelector("[role=menu]");
const items = () => [...document.querySelectorAll("[role=menuitem]")].map((e) => e.textContent.trim());
const item = (label: string) =>
	[...document.querySelectorAll("[role=menuitem]")].find(
		(e) => e.textContent.trim() === label,
	) as HTMLElement;
const chip = (t: Element) => t.querySelector(".presence-chip")?.textContent.trim();

describe("the presence chip and the dimming", () => {
	test("an active idle crewmate says nothing and is not dimmed", () => {
		const { target } = setup();
		expect(chip(target)).toBeUndefined();
		expect(target.querySelector(".row-wrap.archived")).toBeNull();
	});

	test("paused says Paused; archived says Archived and is dimmed but still in the list", () => {
		const paused = setup({ crewmate: { ...crewmate, status: "paused" } });
		expect(chip(paused.target)).toBe("Paused");
		expect(paused.target.querySelector(".row-wrap.archived")).toBeNull();
		done();
		const archived = setup({ crewmate: { ...crewmate, status: "archived" } });
		expect(chip(archived.target)).toBe("Archived");
		expect(archived.target.querySelector(".row-wrap.archived")).not.toBeNull();
		expect(archived.target.textContent).toContain("Nami");
	});

	test("a server without the status capability shows no tag for a status it cannot act on", () => {
		const { target } = setup({ crewmate: { ...crewmate, status: "paused" } }, false);
		expect(chip(target)).toBeUndefined();
	});

	test("working shows the live step on the second line, a failed last task says Failed", () => {
		const working = setup({
			crewmate: { ...crewmate, state: "working", running_task: { id: "t1" } },
		});
		expect(working.target.querySelector(".preview").textContent.trim()).toBe("working…");
		// The crewmate itself works in the row: its face stays (eyes scanning), never swapped for a typing blob.
		expect(working.target.querySelector(".avatar-wrap svg[viewBox]")).not.toBeNull();
		done();
		const failed = setup({ crewmate: { ...crewmate, last: { text: "x", state: "failed", ts: 1 } } });
		expect(chip(failed.target)).toBe("Failed");
	});

	test("needs you is a red dot with the count when several things wait, and unread is a separate dot", () => {
		const { target } = setup({ crewmate: { ...crewmate, state: "needs_you" }, unread: true });
		const dot = target.querySelector(".presence-dot");
		expect(dot.dataset.presence).toBe("needs_you");
		expect(target.querySelector(".unread-badge")).not.toBeNull();
	});
});

describe("the menu", () => {
	test("offers the whole menu for an active crewmate and Pause really pauses it", async () => {
		const sent = [];
		spyOn(crew, "setStatus").mockImplementation(async (h, id, a) => void sent.push([h, id, a]));
		const { target } = setup();
		await openMenu(target);
		expect(items()).toEqual([
			"Message",
			"View profile",
			"Rename",
			"Customize look",
			"Mode",
			"Make first mate",
			"Pause",
			"Archive",
			"Delete",
		]);
		item("Pause").click();
		await settle();
		expect(sent).toEqual([["h1", "c1", "pause"]]);
	});

	test("a paused one says Resume, an archived one Restore", async () => {
		const paused = setup({ crewmate: { ...crewmate, status: "paused" } });
		await openMenu(paused.target);
		expect(items()).toContain("Resume");
		expect(items()).not.toContain("Pause");
		done();
		await settle();
		const archived = setup({ crewmate: { ...crewmate, status: "archived" } });
		await openMenu(archived.target);
		expect(items()).toContain("Restore");
		expect(items()).not.toContain("Archive");
	});

	test("an older server (no status capability) still has the menu, without status actions", async () => {
		const { target } = setup({}, false);
		await openMenu(target);
		expect(items()).toEqual([
			"Message",
			"View profile",
			"Rename",
			"Customize look",
			"Mode",
			"Make first mate",
			"Delete",
		]);
	});

	test("View profile, Rename and Customize look open the profile, on the field they name", async () => {
		const { target } = setup();
		await openMenu(target);
		item("View profile").click();
		await settle();
		expect(crewNav.panel).toEqual({ kind: "profile", hostKey: "h1", crewmateId: "c1", focus: undefined });
		await openMenu(target);
		item("Rename").click();
		await settle();
		expect(crewNav.panel).toMatchObject({ kind: "profile", focus: "name" });
		await openMenu(target);
		item("Customize look").click();
		await settle();
		expect(crewNav.panel).toMatchObject({ kind: "profile", focus: "look" });
	});

	test("Message shows the chat of the crewmate", async () => {
		spyOn(crew, "select").mockImplementation(async () => {});
		const { target } = setup();
		await openMenu(target);
		item("Message").click();
		await settle();
		expect(crew.select).toHaveBeenCalledWith("h1", "c1");
	});
});

describe("the keyboard (#F5)", () => {
	test("the … is a real button on the tab order, shown on focus, not hidden from it", () => {
		const { target } = setup();
		const button = more(target);
		expect(button.tagName).toBe("BUTTON");
		expect(button.getAttribute("tabindex")).not.toBe("-1");
		expect(button.getAttribute("aria-haspopup")).toBe("menu");
		expect(button.getAttribute("aria-label")).toBe("More options for Nami");
		// The row's CSS hides it with opacity (still focusable), never display: none.
		expect(readFileSync(join(import.meta.dir, "CrewmateListRow.svelte"), "utf8")).not.toMatch(
			/\.menu-wrap\s*{[^}]*display:\s*none/,
		);
	});

	test("Enter on the … opens the menu with focus on its first item; Escape closes it and focus returns to the …", async () => {
		const { target } = setup();
		const button = more(target);
		button.focus();
		button.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
		await settle();
		expect(menu()).not.toBeNull();
		expect(button.getAttribute("aria-expanded")).toBe("true");
		expect(document.activeElement.textContent.trim()).toBe("Message");
		document.activeElement.dispatchEvent(
			new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
		);
		await settle();
		expect(menu()).toBeNull();
		expect(document.activeElement).toBe(button);
	});

	test("the arrows move through the items and Enter runs the one under focus", async () => {
		spyOn(crew, "select").mockImplementation(async () => {});
		const { target } = setup();
		const button = more(target);
		button.focus();
		button.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }));
		await settle();
		const key = (k: string) =>
			document.activeElement.dispatchEvent(
				new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }),
			);
		key("ArrowDown");
		await settle();
		expect(document.activeElement.textContent.trim()).toBe("View profile");
		key("Enter");
		await settle();
		expect(crewNav.panel).toMatchObject({ kind: "profile", crewmateId: "c1" });
	});

	test("Mod+. opens the menu of the selected row, and of no other", async () => {
		const other = setup();
		const mine = setup({ active: true });
		// happy-dom has no layout: say the buttons are on screen so the shortcut's visibility guard lets it through.
		for (const b of document.querySelectorAll(".crewmate-more")) b.getClientRects = () => [{}];
		window.dispatchEvent(
			new KeyboardEvent("keydown", { key: ".", metaKey: true, bubbles: true, cancelable: true }),
		);
		await settle();
		expect(menu()).not.toBeNull();
		expect(document.querySelectorAll("[role=menu]").length).toBe(1);
		expect(more(mine.target).getAttribute("aria-expanded")).toBe("true");
		expect(more(other.target).getAttribute("aria-expanded")).not.toBe("true");
	});

	test("the first mate's menu offers Remove first mate, and choosing it leaves nobody as first mate", async () => {
		const hero = setup({ crewmate: { ...crewmate, id: "c0", name: "Zed" } });
		await openMenu(hero.target);
		expect(items()).toContain("Remove first mate");
		item("Remove first mate").click();
		await settle();
		expect(firstMate.hero).toBeNull();
		await openMenu(hero.target);
		expect(items()).toContain("Make first mate");
	});

	test("a right-click on the row opens the same menu", async () => {
		const { target } = setup();
		target
			.querySelector(".row")
			.dispatchEvent(
				new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 10 }),
			);
		await settle();
		expect(items()).toContain("View profile");
		expect(items()).toContain("Delete");
	});
});

// #924: the sidebar showed a March date that jumped on its own. hostd sends `last.ts` in Unix SECONDS (`now_s()`);
// `parseCrewList` turns it into the store's milliseconds, and the row read it as seconds again. The payload is the one
// the Rust serializer writes (testdata/crew/crewmate_list.json); only the timestamp is moved to the day under test.
describe("the time of the last task in the row (#924)", () => {
	const { parseCrewList } = require("./pause.ts");
	const { inLocale } = require("../../../test/locale.ts");
	const wire = JSON.parse(
		readFileSync(join(import.meta.dir, "../../../../../testdata/crew/crewmate_list.json"), "utf8"),
	);
	const DAY_S = 24 * 60 * 60;

	/** The crewmate with a `last` task, as the store holds it after `parseCrewList`, its `last.ts` sent at `tsS`. */
	function stored(tsS: number) {
		const sent = wire.crewmates.find((c) => c.last);
		const { crewmates } = parseCrewList({
			...wire,
			crewmates: [{ ...sent, last: { ...sent.last, ts: tsS } }],
		});
		return crewmates[0];
	}
	const timeOf = (target: Element) => target.querySelector(".time").textContent.trim();

	test("hostd sends the timestamp in seconds, the store holds milliseconds", () => {
		const sent = wire.crewmates.find((c) => c.last).last.ts;
		expect(sent).toBeLessThan(1e11);
		expect(stored(sent).last.ts).toBe(sent * 1000);
	});

	for (const tag of ["en", "pt-BR"] as const) {
		test(`${tag}: a task from today shows its clock time`, async () => {
			await inLocale(tag, () => {
				const { target } = setup({ crewmate: stored(Math.floor(Date.now() / 1000)) });
				expect(timeOf(target)).toMatch(/^\d{1,2}:\d{2}(\s?[AP]M)?$/);
			});
		});

		test(`${tag}: a task from another day shows the short date`, async () => {
			await inLocale(tag, () => {
				const tsS = Math.floor(Date.now() / 1000) - 3 * DAY_S;
				const { target } = setup({ crewmate: stored(tsS) });
				const day = new Intl.DateTimeFormat(tag, { month: "short", day: "numeric" }).format(tsS * 1000);
				expect(timeOf(target)).toBe(day);
			});
		});
	}
});
// T3: an offline crewmate's row is faded and shows the last-seen time.
describe("offline row: opacity and last-seen", () => {
	const previewOf = (t: Element) => t.querySelector(".preview")?.textContent?.trim() ?? "";

	test("an offline crewmate's row-wrap carries the .offline class (60% opacity)", () => {
		// serverOk: false → presenceOf returns { kind: "offline" }
		crew.servers = [
			{
				key: "h1",
				name: "box",
				ok: false,
				statusCap: true,
				crewmates: [{ ...crewmate, id: "c0", name: "Zed" }, crewmate],
			},
		];
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() => mount(Row, { target, props: { hostKey: "h1", crewmate } }));
		mounted.push(() => (unmount(app), target.remove()));
		expect(target.querySelector(".row-wrap.offline")).not.toBeNull();
	});

	// Regression: the preview read "Offline · last seen 2 hr ago ago" (relativeTime already says "ago") beside an Offline chip.
	test("an offline crewmate says Offline once (the chip) and its preview says when its last task was, with no doubled 'ago'", () => {
		const twoHoursAgoMs = Date.now() - 2 * 60 * 60 * 1000;
		const mate = { ...crewmate, last: { text: "done", state: "done", ts: twoHoursAgoMs } };
		crew.servers = [
			{
				key: "h1",
				name: "box",
				ok: false,
				statusCap: true,
				crewmates: [{ ...crewmate, id: "c0", name: "Zed" }, mate],
			},
		];
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() => mount(Row, { target, props: { hostKey: "h1", crewmate: mate } }));
		mounted.push(() => (unmount(app), target.remove()));
		expect(previewOf(target)).toBe("Last task 2 hr ago");
		expect(target.textContent.match(/offline/gi)).toHaveLength(1);
	});

	test("an online crewmate has no .offline class", () => {
		const { target } = setup();
		expect(target.querySelector(".row-wrap.offline")).toBeNull();
	});
});
