// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// One way to add a project: where, then the folder. It replaces the "Remote project" form of "Computers and servers".
const calls = [];
let settings = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		calls.push([cmd, args]);
		if (cmd === "settings_get") return settings;
		if (cmd === "plugin:dialog|open") return null;
		return cmd === "computers_list" || cmd === "projects_list" ? [] : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Dialog", "Spinner", "TextField");

const { flushSync, mount, unmount } = await import("svelte");
const { computers } = await import("./computers.svelte.ts");
const { addProject } = await import("#lib/components/sidebar/projects.ts");
const { default: AddProject } = await import("./AddProject.svelte");

let app;
// The computers another file of this process left are not this one's.
beforeEach(() => {
	computers.list = [];
	computers.ready = false;
	computers.addThere = null;
});
afterEach(() => {
	if (app) unmount(app);
	app = undefined;
	computers.addThere = null;
	settings = {};
	calls.length = 0;
	document.body.innerHTML = "";
});
const button = (text) => {
	flushSync();
	return [...document.querySelectorAll("button")].find((b) => b.textContent.trim() === text);
};

test("with no other computer and no saved host, nothing is asked", async () => {
	await addProject();
	expect(computers.addThere).toBeNull();
});

test("a saved host is a place: its folder is typed and added on it", async () => {
	settings = { sshHosts: [{ alias: "box" }] };
	await addProject();
	expect(computers.addThere).not.toBeNull();
	app = mount(AddProject, { target: document.body });
	await until(() => button("box"), "the saved host");
	button("box").click();
	await until(() => document.querySelector("input"), "the folder field");
	const field = document.querySelector("input");
	field.value = " /srv/shop ";
	field.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
	field.closest("form").dispatchEvent(new Event("submit", { cancelable: true }));
	await until(() => !computers.addThere, "the dialog to close");
	expect(calls.find(([c]) => c === "projects_add_remote")[1]).toEqual({ alias: "box", root: "/srv/shop" });
});
