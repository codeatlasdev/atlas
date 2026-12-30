// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The page's talk on the real mail store: what a crewmate asked one of my agents, and a message of mine to it.
const asked = {
	id: "m1",
	from: "rui@crew-01",
	to: "shop/codex",
	kind: "ask",
	text: "Editing cart.css?",
	at: 1,
	state: "delivered",
	to_tab: "p1",
};
const sent = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => {
		if (cmd === "agent_mail") return [asked];
		if (cmd === "agent_names")
			return [
				{ name: "rui@crew-01", kind: "crewmate", engine: "claude", state: "idle", computer: "crew-01" },
			];
		if (cmd !== "agent_mail_send") return false;
		sent.push(a);
		return { id: "m2", from: "person", to: a.to, kind: "say", text: a.text, at: 2, state: "waiting" };
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("TextField", "Button");

const { flushSync, mount, unmount } = await import("svelte");
const { default: ProjectTalk } = await import("./ProjectTalk.svelte");

const rui = { hostKey: "ssh:me@crew-01", hostName: "crew-01", name: "Rui" };

test("it says who asked which agent, and what I send shows its true state in the same place", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(ProjectTalk, {
			target,
			props: { mates: [rui], tabs: [{ id: "t1", pty: "p1" }], to: { mate: rui }, onclose: () => {} },
		}),
	);
	const settle = () => new Promise((r) => setTimeout(r, 30)).then(() => flushSync());
	await settle();
	expect(target.textContent).toContain("Rui asked your codex");
	const field = target.querySelector("input");
	field.value = "Run the cart tests";
	field.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
	field.closest("form").dispatchEvent(new Event("submit", { cancelable: true }));
	await settle();
	expect(sent).toEqual([{ to: "rui@crew-01", text: "Run the cart tests" }]);
	expect(target.textContent).toContain("Run the cart tests");
	expect(target.textContent).toContain("Waiting");
	unmount(app);
	target.remove();
});
