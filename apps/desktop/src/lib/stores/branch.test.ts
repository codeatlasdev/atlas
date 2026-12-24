// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";

// Audit 2026-12-23, row 15: picking a branch closed the palette and nothing moved until git was done.
let switches = 0;
const held = Promise.withResolvers();
await mockModule("#lib/api.ts", () => ({
	api: {},
	errText: String,
	git: {
		switch: async (_id, branch) => (switches++, await held.promise, { status: "ok", branch, stashed: false }),
	},
}));
await mockModule("#lib/shell/navigate.ts", () => ({ goWorktree: () => {} }));
const { toast } = await import("@codeatlasdev/ui");
const { branchPicker, branchItems } = await import("./branch.svelte.ts");

test("switching says so at once, once, until git is done", async () => {
	const shown: [string, unknown][] = [];
	const removed: unknown[] = [];
	const real = { show: toast.show, remove: toast.remove, success: toast.success };
	toast.show = (message, opts) => (shown.push([message, opts]), "t1");
	toast.remove = (id) => void removed.push(id);
	toast.success = () => {};
	try {
		branchPicker.worktreeId = "wt";
		branchPicker.data = {
			current: "main",
			branches: [
				{ name: "feat/x", kind: "local", current: false, date: "2026-01-01T00:00:00Z", worktree: null },
			],
		};
		const item = branchItems("feat")[0];
		item.run();
		item.run();
		expect(shown).toHaveLength(1);
		expect(shown[0][0]).toContain("feat/x");
		expect(shown[0][1]).toMatchObject({ sticky: true });
		expect(removed).toEqual([]);
		held.resolve();
		for (let i = 0; i < 10; i++) await Promise.resolve();
		expect(switches).toBe(1);
		expect(removed).toEqual(["t1"]);
	} finally {
		Object.assign(toast, real);
	}
});
