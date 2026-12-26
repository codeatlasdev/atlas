// @ts-nocheck bun test runtime types are not part of the app tsconfig
// A link the system would not open says so, as every other refused action does: it is not a rejection nobody hears.
import "../../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) => {
		if (cmd === "open_url") throw "no browser to open it with";
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
// Imported after the mocks above are registered, which a static import would run before.
const uiKit = await import("../../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");
const kit = await import("@codeatlasdev/ui");
const said = Promise.withResolvers<string>();
kit.toast.error = (m: string) => said.resolve(m);

const { flushSync, mount, unmount } = await import("svelte");
const { default: Permissions } = await import("./Permissions.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	crew.dispose();
});

test("the policy guide that cannot be opened is said", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Permissions, { target, props: { hostKey: "ssh:box" } }));
	done = () => (unmount(app), target.remove());
	const open = [...target.querySelectorAll("button")].find((b) => b.textContent.includes("policy guide"));
	open.click();
	expect(await said.promise).toContain("no browser to open it with");
});
