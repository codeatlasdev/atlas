// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// A refused request left the card with its reason and nothing to press.
let refuse = true;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async () => {
		if (refuse) throw new Error("the server said no");
		return {
			engines: [{ engine: "claude", accounts_supported: true, accounts: [{ id: "default" }] }],
		};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Button", "TextField", "Badge");

const { flushSync, mount, unmount } = await import("svelte");
const { default: AccountsCard } = await import("./AccountsCard.svelte");

test("a refused read says why and can be tried again", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(AccountsCard, { target, props: { hostKey: "ssh:u@box" } }));
	await until(() => target.querySelector("[role=alert]"), "the refusal");
	refuse = false;
	[...target.querySelectorAll("button")].find((b) => b.textContent.trim() === "Retry").click();
	await until(() => target.querySelector(".accounts"), "the accounts");
	expect(target.querySelector("[role=alert]")).toBeNull();
	unmount(app);
	target.remove();
});
