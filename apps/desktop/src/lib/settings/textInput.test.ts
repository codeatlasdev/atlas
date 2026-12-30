// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";
import { m } from "#lib/i18n/m.ts";

// Flow audit, row 19: fields saved only on `change`, so "Add project" stayed greyed while the folder was typed, and a
// value typed before Escape closed Settings was not saved.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => {
		if (cmd === "ssh_status") return {};
		if (cmd === "settings_get") return { sshHosts: [{ alias: "box" }] };
		return cmd === "ssh_config_hosts" ? ["box"] : null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Button", "Select", "Spinner", "StatusChip", "SettingItem", "TextField");
const { flushSync, mount, unmount } = await import("svelte");
const { default: TextInput } = await import("./TextInput.svelte");
const { default: SshHosts } = await import("#lib/components/SshHosts.svelte");

let app;
afterEach(() => {
	if (app) unmount(app);
	app = undefined;
	document.body.innerHTML = "";
});
function type(el, value) {
	el.value = value;
	el.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
}

test("what was typed is saved when the field goes away, once", () => {
	const saved = [];
	const show = () => {
		app = mount(TextInput, {
			target: document.body,
			props: { label: "args", value: "", onchange: (v) => saved.push(v) },
		});
		flushSync();
		return document.querySelector("input");
	};
	type(show(), "--model opus");
	unmount(app);
	expect(saved).toEqual(["--model opus"]);
	const box = show();
	type(box, "--fast");
	box.dispatchEvent(new Event("change", { bubbles: true }));
	unmount(app);
	app = undefined;
	expect(saved).toEqual(["--model opus", "--fast"]);
});

test("Add project is ready while the folder is being typed", async () => {
	app = mount(SshHosts, { target: document.body, props: { onadd: () => {} } });
	const input = () => (flushSync(), document.querySelector('input[placeholder="/home/you/project"]'));
	await until(input, "the folder field");
	type(input(), "/srv/shop");
	const add = [...document.querySelectorAll("button")].find(
		(b) => b.textContent.trim() === m.settings_agents_ssh_add_project(),
	);
	expect(add.disabled).toBe(false);
});
