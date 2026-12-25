// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { emptyRuns, pushLine } from "./actionRuns.ts";

// The action view said lines were missing only when the runner had skipped them; lines its own buffer dropped (5,000
// lines or 8 MB a run) were gone without a word, and the file that has them was never named.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
// Dynamic imports on purpose: the Svelte loader of test/setup.ts and the Tauri mocks must exist before these load.
await (await import("../../../test/uiKit.ts")).installUiKit();
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: ActionOutputLog } = await import("./ActionOutputLog.svelte");

const done = [];
afterEach(() => done.splice(0).forEach((d) => d()));

async function view(label, lines, text) {
	const runs = emptyRuns();
	for (let i = 0; i < lines; i++) pushLine(runs, label, text, i);
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(ActionOutputLog, {
			target,
			props: { run: runs.list[0], rev: runs.rev, active: false, wtId: undefined, root: "/p" },
		}),
	);
	done.push(() => (unmount(app), target.remove()));
	await tick();
	flushSync();
	return target.textContent.replace(/\s+/g, " ");
}

test("output the buffer dropped is counted, and the action's log file is named", async () => {
	const text = await view("Run checks: API & Web!", 1000, "x".repeat(16 * 1024));
	const dropped = /([\d,]+) earlier lines are not shown/.exec(text);
	expect(Number(dropped?.[1].replaceAll(",", ""))).toBeGreaterThan(500);
	expect(text).toContain(".logs/action-run-checks-api-web.log");
});

test("a run that lost nothing says nothing", async () => {
	expect(await view("Migrate", 3, "ok")).not.toContain("earlier");
});
