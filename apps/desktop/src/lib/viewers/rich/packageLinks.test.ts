// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => {
		if (cmd === "open_url") throw "no browser to open with";
		return null;
	},
}));

const { flushSync, mount, unmount } = await import("svelte");
const { toast } = await import("@codeatlasdev/ui");
const { default: PackageView } = await import("./PackageView.svelte");

test("a link the system will not open says why instead of failing unhandled", async () => {
	const said = spyOn(toast, "error");
	const target = document.createElement("div");
	document.body.append(target);
	const text = "module example.com/shop\n\nrequire golang.org/x/sync v0.10.0\n";
	const ctx = { path: "go.mod", text, size: text.length, worktreeId: "w", root: "/w", toSource: () => {} };
	const app = flushSync(() => mount(PackageView, { target, props: { ctx } }));
	try {
		const link = [...target.querySelectorAll("button")].find(
			(b) =>
				b.title.includes("golang.org/x/sync") || b.getAttribute("aria-label")?.includes("golang.org/x/sync"),
		);
		link.click();
		for (let i = 0; i < 5; i++) await Promise.resolve();
		expect(said.mock.calls).toEqual([["no browser to open with"]]);
	} finally {
		said.mockRestore();
		unmount(app);
		target.remove();
	}
});
