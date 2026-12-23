// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

const calls: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd: string }) => {
		if (cmd !== "host_call") return cmd === "crew_servers_list" ? [] : undefined;
		calls.push(a.cmd);
		return a.cmd === "crew_attention" ? { entries: [] } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");
const { flushSync, mount, unmount } = await import("svelte");
const { default: MergeReady } = await import("./MergeReady.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

test("a row GitHub could not be asked about offers Retry, which asks again and reads the list", async () => {
	crew.servers = [{ key: "", runCap: true, crewmates: [] }];
	const pr = {
		url: "https://github.com/o/r/pull/1",
		number: 1,
		title: "Fix",
		head: "a1",
		crewmateId: "c1",
		crewmateName: "Nami",
		taskId: "t1",
		gate: "none",
		canMerge: true,
		blocker: { code: "unreachable", detail: "timeout" },
	};
	const target = document.body.appendChild(document.createElement("div"));
	const view = mount(MergeReady, { target, props: { hostKey: "", entry: { prs: [pr] } } });
	flushSync();
	const buttons = () => [...target.querySelectorAll("button")];
	expect(buttons().map((b) => b.textContent.trim())).toEqual(["Retry", "Dismiss"]);
	buttons()[0].click();
	for (let i = 0; i < 20 && !calls.includes("crew_attention"); i++) await Promise.resolve();
	expect(calls).toEqual(["crew_prs_ready", "crew_attention"]);
	unmount(view);
	target.remove();
});
