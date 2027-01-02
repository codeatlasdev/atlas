// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// One way to add a project: where, then the folder. It replaces the "Remote project" form of "Computers and servers".
const calls = [];
let settings = {};
let host = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		calls.push([cmd, args]);
		if (cmd === "host_call") {
			const answer = host[args.cmd] ?? {};
			return structuredClone(typeof answer === "function" ? answer() : answer);
		}
		if (cmd === "settings_get") return settings;
		if (cmd === "plugin:dialog|open") return null;
		return cmd === "computers_list" || cmd === "projects_list" ? [] : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Button", "Dialog", "Spinner", "TextField", "Progress", "Select");

const { flushSync, mount, unmount } = await import("svelte");
const { computers } = await import("./computers.svelte.ts");
const { clone } = await import("./clone.svelte.ts");
const { addProject } = await import("#lib/components/sidebar/projects.ts");
const { default: AddProject } = await import("./AddProject.svelte");

let app;
// The computers another file of this process left are not this one's.
beforeEach(() => {
	computers.list = [];
	computers.ready = false;
	computers.addThere = null;
	localStorage.clear();
	Object.assign(clone.draft, { at: "0", source: "", parent: "", name: "" });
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

const answers = {
	info: { caps: ["clone"] },
	clone_plan: { url: "u", name: "web", parent: "/p", dest: "/p/web", taken: false, existing: [] },
	clone_repos: {
		state: "ok",
		repos: [{ name: "acme/web", private: true, description: null, url: "https://github.com/acme/web.git" }],
	},
};
const type = (label, value) => {
	const field = [...document.querySelectorAll("input")].find(
		(i) => i.labels[0]?.textContent.trim() === label,
	);
	field.value = value;
	field.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};

async function cloneStep(replies) {
	host = { ...answers, ...replies };
	await addProject({ clone: true });
	app = mount(AddProject, { target: document.body });
	await until(() => button("acme/web"), "the person's repositories");
}

test("with no other computer there is still a choice: clone, or open a folder", async () => {
	await addProject();
	app = mount(AddProject, { target: document.body });
	await until(() => button("Clone a repository"), "the choice");
	expect(button("This computer")).toBeDefined();
});

test("a repository is picked, its destination shown, and it is cloned over hostd", async () => {
	await cloneStep({
		clone_plan: { url: "u", name: "web", parent: "/p", dest: "/p/web", taken: false, existing: [] },
		clone_start: { job: "j1", dest: "/p/web" },
		clone_status: { state: "running", phase: "receive", percent: 40 },
	});
	button("acme/web").click();
	await until(() => document.body.textContent.includes("/p/web"), "where it would go");
	button("Clone").click();
	await until(() => document.body.textContent.includes("Receiving files… 40%"), "the progress");
	expect(calls.find(([, a]) => a?.cmd === "clone_start")[1].args).toEqual({
		source: "https://github.com/acme/web.git",
		parent: "/p",
		name: "web",
	});
	host.clone_status = { state: "cancelled", phase: "receive" };
	button("Stop cloning").click();
	await until(() => button("Clone"), "the form again");
	expect(calls.some(([, a]) => a?.cmd === "clone_cancel")).toBe(true);
});

test("a clone already there is offered instead of a second one", async () => {
	await cloneStep({
		clone_plan: { url: "u", name: "web", parent: "/p", dest: "/p/web", taken: true, existing: ["/p/web"] },
	});
	button("acme/web").click();
	await until(() => button("Add that folder"), "the offer");
	expect(button("Clone")).toBeUndefined();
	expect(button("Clone another")).toBeUndefined();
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

test("what was typed is still there when the dialog is opened again", async () => {
	await cloneStep({});
	type("Repository", "acme/we");
	document.querySelector('[aria-label="Close"]').click();
	await until(() => !computers.addThere, "the dialog to close");
	computers.addThere = { from: undefined, clone: true };
	await until(
		() => [...document.querySelectorAll("input")].some((i) => i.value === "acme/we"),
		"the typed text",
	);
});

test("with nothing remembered the folder is filled, and one press clones", async () => {
	await cloneStep({
		clone_plan: { url: "u", name: "web", parent: "/p", dest: "/p/web", taken: false, existing: [] },
		clone_start: { job: "j1", dest: "/p/web" },
		clone_status: { state: "cancelled", phase: "connect" },
	});
	await until(() => [...document.querySelectorAll("input")].some((i) => i.value === "/p"), "the folder");
	expect(button("Cancel")).toBeUndefined();
	button("acme/web").click();
	await until(() => button("Clone") && !button("Clone").disabled, "the button");
	button("Clone").click();
	await until(() => calls.some(([, a]) => a?.cmd === "clone_start"), "the clone");
});

/** A link to another computer drops for a moment: the clone goes on there, so it is still followed here. */
test("one failed status call does not abandon a running clone", async () => {
	let asked = 0;
	await cloneStep({
		clone_plan: { url: "u", name: "web", parent: "/p", dest: "/p/web", taken: false, existing: [] },
		clone_start: { job: "j1", dest: "/p/web" },
		clone_status: () => {
			if (++asked === 1) throw new Error("the link dropped");
			return { state: "running", phase: "receive", percent: 70 };
		},
	});
	button("acme/web").click();
	await until(() => document.body.textContent.includes("/p/web"), "where it would go");
	button("Clone").click();
	await until(() => document.body.textContent.includes("Receiving files… 70%"), "the progress again");
	host.clone_status = { state: "cancelled", phase: "receive" };
	button("Stop cloning").click();
	await until(() => !clone.job, "the end");
});
