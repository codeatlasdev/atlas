// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// Audit 2026-12-23, row 22: a failed reload wiped the audit entries already on screen.
let reply: () => unknown = () => ({ entries: [{ seq: 1, ts: 1_700_000_000, kind: "task_queued" }] });
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => reply() }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Button", "Select", "Spinner");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewAuditCard } = await import("./CrewAuditCard.svelte");

const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};

test("a reload that fails keeps the entries and says why above them", async () => {
	const t = document.createElement("div");
	document.body.append(t);
	const app = flushSync(() => mount(CrewAuditCard, { target: t, props: { hostKey: "" } }));
	try {
		await settle();
		expect(t.querySelectorAll(".entry")).toHaveLength(1);
		reply = () => {
			throw "connection reset by the crew server";
		};
		[...t.querySelectorAll("button")].find((b) => b.textContent.trim() === "Refresh").click();
		await settle();
		expect(t.textContent).toContain("connection reset by the crew server");
		expect(t.querySelectorAll(".entry")).toHaveLength(1);
	} finally {
		unmount(app);
		t.remove();
	}
});
