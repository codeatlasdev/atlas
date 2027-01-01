// @ts-nocheck bun test runtime types are not part of the app tsconfig
// A chat becomes a crewmate on a computer where nobody had one yet.
import { afterEach, expect, test } from "bun:test";
import { mount, unmount } from "svelte";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

const calls = [];
let hosting = false;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name, raw = {}) => {
		if (name !== "host_call") return {};
		calls.push(raw.cmd);
		if (raw.cmd === "crew_host_start") hosting = true;
		if (raw.cmd === "chat_to_crewmate") {
			if (!hosting) throw { code: "chat.crew_off", message: "crew is off on this computer" };
			return { crewmate: { id: "c1" } };
		}
		return {};
	},
}));
const { crew } = await import("#lib/stores/crew.svelte.ts");
const Dialog = (await import("./ProfileDialog.svelte")).default;

let shown;
afterEach(() => {
	unmount(shown);
	crew.dispose();
});
const button = (text) => [...document.querySelectorAll("button")].find((b) => b.textContent.trim() === text);
const dialog = () => {
	let closed = false;
	const conversation = { id: "k", profile: { name: "Marina" }, setProfile: async () => {} };
	shown = mount(Dialog, {
		target: document.body,
		props: { conversation, onclose: () => (closed = true) },
	});
	return () => closed;
};

test("making a crewmate of a chat turns crewmates on here, the first time too", async () => {
	const closed = dialog();
	await until(() => button("Make it a crewmate"), "the button");
	button("Make it a crewmate").click();
	await until(closed, "the dialog to close");
	expect(calls.filter((c) => /host_start|to_crewmate/.test(c))).toEqual([
		"crew_host_start",
		"chat_to_crewmate",
	]);
});
