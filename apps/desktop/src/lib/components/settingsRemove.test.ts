// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";
import { m } from "#lib/i18n/m.ts";

// Flow audit, rows 14 and 15: "Remove" dropped an SSH host (and its tunnel) and the trash icons deleted a custom
// agent or a quick command at once, with no question and no way back.
let settings;
let removedHosts = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "ssh_config_hosts") return ["box"];
		if (cmd === "ssh_status") return {};
		if (cmd === "ssh_remove") removedHosts.push(args.alias);
		if (cmd === "settings_get") return JSON.parse(JSON.stringify(settings));
		if (cmd === "settings_patch") Object.assign(settings, JSON.parse(JSON.stringify(args.patch)));
		return cmd.startsWith("agent") ? [] : null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit(
	"Button",
	"Select",
	"Spinner",
	"StatusChip",
	"SettingItem",
	"TextField",
	"TextArea",
	"ToggleGroup/SegmentedControl",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuLabel",
);
const { toast } = await import("@codeatlasdev/ui");
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const agentList = agents.list;
const { quick } = await import("#lib/stores/quick.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");
const { default: SshHosts } = await import("#lib/place/SshHosts.svelte");
const { loadHosts } = await import("#lib/computers/sshHosts.svelte.ts");
const { default: AgentSettings } = await import("./AgentSettings.svelte");

let app;
afterEach(() => {
	if (app) unmount(app);
	app = undefined;
	ask.current = null;
	removedHosts = [];
	agents.list = agentList;
	store.projects = [];
	quick.list = [];
	document.body.innerHTML = "";
});
const show = (C, props = {}) => {
	app = mount(C, { target: document.body, props });
	flushSync();
};
const q = (sel) => (flushSync(), document.querySelector(sel));

test("removing an SSH host asks first and names the projects on it", async () => {
	settings = { sshHosts: [{ alias: "box" }] };
	store.projects = [{ id: "r", name: "shop", root: "/srv/shop", host: "ssh:box" }];
	await loadHosts();
	show(SshHosts, { onadd: () => {} });
	const remove = () =>
		[...document.querySelectorAll("[role=menuitem]")].find(
			(b) => b.textContent.trim() === m.computers_ssh_remove(),
		);
	await until(() => q(".machine-more"), "the host");
	q(".machine-more").click();
	await until(() => (flushSync(), remove()), "its menu");
	remove().click();
	await until(() => ask.current || removedHosts.length, "a question");
	expect(removedHosts).toEqual([]);
	expect(ask.current.title).toContain("box");
	expect(ask.current.description).toContain("shop");
	ask.current.resolve(true);
	await until(() => removedHosts.length === 1, "removed");
});

/** Clicks the trash button and returns the Undo of the toast it raised. */
async function removeWithUndo(label) {
	const info = spyOn(toast, "info");
	await until(() => q(`[aria-label="${label}"]`), label);
	q(`[aria-label="${label}"]`).click();
	await until(() => info.mock.calls.length, "a toast with Undo");
	const { action } = info.mock.calls[0][1];
	info.mockRestore();
	expect(action.label).toBe(m.common_action_undo());
	return action.onClick;
}

test("a removed custom agent comes back with Undo, with its command, arguments and env", async () => {
	const mine = { id: "x", label: "Mine", command: "mine", args: ["-a"], env: { K: "v" } };
	settings = { customAgents: [mine] };
	show(AgentSettings);
	const undo = await removeWithUndo(m.settings_agents_agent_remove_label({ label: "Mine" }));
	await until(() => !settings.customAgents, "removed");
	undo();
	await until(() => settings.customAgents, "back");
	expect(settings.customAgents).toEqual([mine]);
});

test("a removed quick command comes back with Undo, in its place", async () => {
	const cmd = (id) => ({ id, label: id, command: `run ${id}`, kind: "terminal", scope: "global" });
	settings = { quickCommands: [cmd("a"), cmd("b")] };
	quick.list = [cmd("a"), cmd("b")];
	show(AgentSettings);
	const undo = await removeWithUndo(m.settings_agents_agent_quick_remove());
	await until(() => settings.quickCommands.length === 1, "removed");
	undo();
	await until(() => settings.quickCommands.length === 2, "back");
	expect(settings.quickCommands).toEqual([cmd("a"), cmd("b")]);
});
