// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The row of a crewmate in the sidebar (#685) against the real component: a paused or archived crewmate carries a tag,
// an archived one is dimmed but stays, and the "…" menu offers the actions its status allows and reports the one chosen.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).installUiKit();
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
let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
});

function setup(props = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const chosen: string[] = [];
	const app = flushSync(() =>
		mount(Row, { target, props: { crewmate, onContextAction: (a) => chosen.push(a), ...props } }),
	);
	done = () => (unmount(app), target.remove());
	return { target, chosen };
}
const openMenu = async (t: Element) => {
	(t.querySelector(".menu-btn") as HTMLElement).click();
	flushSync();
	await tick();
};
const items = (t: Element) => [...t.querySelectorAll("[role=menuitem]")].map((e) => e.textContent.trim());

describe("the status tag and the dimming", () => {
	test("an active crewmate has no tag and is not dimmed", () => {
		const { target } = setup();
		expect(target.querySelector(".status-tag")).toBeNull();
		expect(target.querySelector(".row-wrap.archived")).toBeNull();
	});

	test("paused says Paused; archived says Archived and is dimmed but still in the list", () => {
		const paused = setup({ status: "paused" });
		expect(paused.target.querySelector(".status-tag").textContent.trim()).toBe("Paused");
		expect(paused.target.querySelector(".row-wrap.archived")).toBeNull();
		done();
		const archived = setup({ status: "archived" });
		expect(archived.target.querySelector(".status-tag").textContent.trim()).toBe("Archived");
		expect(archived.target.querySelector(".row-wrap.archived")).not.toBeNull();
		expect(archived.target.textContent).toContain("Nami");
	});

	test("a status this build does not know shows no tag", () => {
		expect(setup({ status: "unknown" }).target.querySelector(".status-tag")).toBeNull();
	});
});

describe("the menu", () => {
	test("offers Pause and Archive for an active crewmate and reports the one clicked", async () => {
		const { target, chosen } = setup({ statusActions: ["pause", "archive"] });
		await openMenu(target);
		expect(items(target)).toEqual(["Profile", "Pause", "Archive", "Delete"]);
		(target.querySelectorAll("[role=menuitem]")[1] as HTMLElement).click();
		expect(chosen).toEqual(["pause"]);
	});

	test("a paused one says Resume, an archived one says Restore, and each reports its own action", async () => {
		const paused = setup({ status: "paused", statusActions: ["resume", "archive"] });
		await openMenu(paused.target);
		expect(items(paused.target)).toEqual(["Profile", "Resume", "Archive", "Delete"]);
		done();
		const archived = setup({ status: "archived", statusActions: ["restore"] });
		await openMenu(archived.target);
		expect(items(archived.target)).toEqual(["Profile", "Restore", "Delete"]);
		(archived.target.querySelectorAll("[role=menuitem]")[1] as HTMLElement).click();
		expect(archived.chosen).toEqual(["restore"]);
	});

	test("without actions (an older server) the menu is what it was", async () => {
		const { target } = setup();
		await openMenu(target);
		expect(items(target)).toEqual(["Profile", "Delete"]);
	});
});

// #924: the sidebar showed a March date that jumped on its own. hostd sends `last.ts` in Unix SECONDS (`now_s()`);
// `parseCrewList` turns it into the store's milliseconds, and the row read it as seconds again. The payload is the one
// the Rust serializer writes (testdata/crew/crewmate_list.json); only the timestamp is moved to the day under test.
describe("the time of the last task in the row (#924)", () => {
	const { readFileSync } = require("node:fs");
	const { join } = require("node:path");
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
