// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";
import { m } from "#lib/i18n/m.ts";

// Flow audit, row 1: "Delete selected" in Settings > Workspaces force-removed every ticked worktree at once,
// uncommitted work included, with no question.
const risk = { clean: null, dirty: "dirty", ahead: "unpushed", held: "locked" };
let removed = [];
let slow;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "worktree_risk") return { kept: risk[args.id], owner: "session:abc" };
		if (cmd === "worktree_remove") {
			removed.push([args.id, args.force]);
			await slow;
			return { preserved_branch: null };
		}
		return cmd === "settings_get" ? {} : [];
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit(
	"Button",
	"Checkbox",
	"Dialog",
	"Spinner",
	"Switch",
	"SettingItem",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"Button/IconButton",
);
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { sidebar } = await import("./state.svelte.ts");
const { default: WorkspaceSettings } = await import("../WorkspaceSettings.svelte");

let app;
afterEach(() => {
	if (app) unmount(app);
	app = undefined;
	removed = [];
	sidebar.deleteIds = [];
	store.projects = [];
	document.body.innerHTML = "";
});

const dialog = () => document.querySelector("dialog");
const button = (root, text) =>
	[...root.querySelectorAll("button")].find((b) => b.textContent.trim() === text);
const del = () => button(dialog(), m.common_action_delete());

/** Ticks every linked worktree and presses "Delete selected". */
async function deleteAll(ids) {
	store.projects = [
		{ id: "a", root: "/repo" },
		...ids.map((id) => ({ id, root: `/wt/${id}`, parent: "a", branch: `feat/${id}` })),
	];
	app = mount(WorkspaceSettings, { target: document.body });
	flushSync();
	for (const box of document.querySelectorAll(".wt input[type=checkbox], .wt [role=checkbox]")) box.click();
	flushSync();
	button(document, m.settings_general_workspace_delete_selected()).click();
	await until(
		() => removed.length || (dialog() && del() && !dialog().querySelector("[data-checking]")),
		"a question, or a removal",
	);
}

test("Delete selected asks first: it names each worktree and branch and leaves work and locks alone", async () => {
	await deleteAll(["clean", "dirty", "ahead", "held"]);
	expect(removed).toEqual([]);
	const text = dialog().textContent;
	for (const id of ["clean", "dirty", "ahead", "held"]) expect(text).toContain(`feat/${id}`);
	expect(text).toContain(m.settings_general_workspace_state_dirty());
	expect(text).toContain(m.sidebar_delete_dialog_unpushed());
	expect(text).toContain(m.sidebar_delete_dialog_locked({ owner: "session:abc" }));
	del().click();
	await until(() => removed.length === 1, "the clean one removed");
	expect(removed).toEqual([["clean", false]]);
});

test("Force is what takes the ones with work, and never the locked one", async () => {
	await deleteAll(["dirty", "ahead", "held"]);
	expect(del().disabled).toBe(true);
	dialog().querySelector("input[type=checkbox], [role=checkbox]").click();
	flushSync();
	del().click();
	await until(() => removed.length === 2, "both removed");
	expect(removed).toEqual([
		["dirty", true],
		["ahead", true],
	]);
});

// Flow audit, row 6: after Delete the row just sat there while the stack went down and the archive hook ran.
test("the row says it is being deleted until the removal ends, and cannot be asked twice", async () => {
	const gate = Promise.withResolvers();
	slow = gate.promise;
	const { default: WorktreeLine } = await import("../../place/WorktreeLine.svelte");
	await deleteAll(["clean"]);
	const row = mount(WorktreeLine, {
		target: document.body,
		props: { p: store.projects[1], open: [], kept: null, onhover: () => {} },
	});
	flushSync();
	const busy = () => document.querySelector(`[aria-label="${m.sidebar_worktree_row_deleting()}"]`);
	expect(busy()).toBeNull();
	del().click();
	flushSync();
	expect(busy()).not.toBeNull();
	sidebar.askDelete(["clean"]);
	expect(sidebar.deleteIds).toEqual([]);
	gate.resolve();
	await until(() => (flushSync(), !busy()), "the spinner gone");
	unmount(row);
});
