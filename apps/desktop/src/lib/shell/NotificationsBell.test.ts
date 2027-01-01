// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// The mocks have to be in place before the modules load, hence the `await import`s.
// An answer to the person used to arrive in silence. It is told once, in the bell, and opens the messages.
const sent = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => void sent.push([cmd, a]),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Popover", "Badge");
const { flushSync, mount, unmount } = await import("svelte");
const { default: NotificationsBell } = await import("./NotificationsBell.svelte");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { mail } = await import("#lib/mail/mail.svelte.ts");
const { mailNotice } = await import("#lib/mail/notice.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");

const answer = {
	id: "a1",
	from: "shop/codex",
	to: "person",
	kind: "say",
	text: "Port 4410",
	at: 1,
	state: "delivered",
};

test("an answer is told once and its entry opens the messages of the agents", async () => {
	localStorage.clear();
	agents.inbox = [];
	mail.page = "activity";
	ws.view = "worktree";
	mailNotice(answer);
	mailNotice(answer);
	expect(agents.inbox.length).toBe(1);

	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(NotificationsBell, { target }));
	target.querySelector("button.bell").click();
	await until(() => (flushSync(), document.querySelector("button.item")), "the entry shows");
	const item = document.querySelector("button.item");
	expect(item.textContent).toContain("shop/codex answered you");
	expect(item.textContent).toContain("Port 4410");
	item.click();
	await until(() => ws.view === "agents", "the agents");
	expect([ws.view, mail.page]).toEqual(["agents", "messages"]);
	unmount(app);
	target.remove();
});
