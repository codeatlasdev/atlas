// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The digest row of a crew server's page: the time of day belongs to Daily and Weekly, and Off has none (#1321): the
// field is not there, rather than shown disabled next to "Off".
const HOST = "ssh:atlas-crew@north";
let config = { digests: [], lookup: true };
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd === "info") return { caps: ["crew_value"] };
		if (a.cmd === "crew_digest_get") return config;
		if (a.cmd === "crew_digest_set") {
			config = {
				...config,
				...a.args,
				digests: (a.args as { digests?: unknown[] }).digests ?? config.digests,
			};
			return config;
		}
		if (a.cmd === "crew_digest_list") return { entries: [] };
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Select", "Switch", "Button", "Date/TimeField", "Time");

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: DigestRow } = await import("./DigestRow.svelte");

let done: (() => void) | undefined;
beforeEach(() => {
	config = { digests: [], lookup: true };
	calls.length = 0;
});
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});
const settle = async () => {
	for (let i = 0; i < 10; i++) await tick();
	await new Promise((r) => setTimeout(r, 20));
	flushSync();
};
async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(DigestRow, { target, props: { hostKey: HOST } }));
	done = () => unmount(app);
	await settle();
	return target;
}
const timeField = (t: Element) => t.querySelector(".ca-date-field, [role=group][aria-label*='ime' i], .at");

test("Off draws no time field; choosing Daily draws it, and the time is what is saved", async () => {
	const t = await render();
	expect(t.querySelector(".ca-sel")).not.toBeNull();
	expect(timeField(t)).toBeNull();

	t.querySelector(".ca-sel button").click();
	await settle();
	[...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim() === "Every day").click();
	await settle();

	expect(timeField(t)).not.toBeNull();
	const set = calls.find((c) => c.cmd === "crew_digest_set");
	expect(set.args.digests[0].cron).toBe("0 8 * * *");
});

test("a digest that is on shows its time, and turning it Off takes the field away", async () => {
	config = {
		digests: [{ id: "main", cron: "30 7 * * 1", scope: { kind: "crew" }, enabled: true }],
		lookup: true,
	};
	const t = await render();
	expect(timeField(t)).not.toBeNull();
	t.querySelector(".ca-sel button").click();
	await settle();
	[...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim() === "Off").click();
	await settle();
	expect(timeField(t)).toBeNull();
});
