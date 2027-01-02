// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// The owner (alpha.35): "Add a crew server" opened from the app showed the first-run wizard over the whole window, and
// leaving it lost what had been typed and chosen. Real hosts, real dialog, real form; only the backend is fake.
const KEY = { identity: "/home/me/.ssh/id_ed25519" };
let install;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => {
		if (cmd === "ssh_key_resolve") return { ssh_found: true, key: KEY };
		if (cmd === "ssh_hosts_list") return [];
		if (cmd === "crew_server_install") return new Promise((ok) => (install = ok));
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit(
	"Kbd",
	"Dialog",
	"Button",
	"TextField",
	"Checkbox",
	"ToggleGroup/SegmentedControl",
	"CopyButton",
	"Spinner",
);
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: Overlays } = await import("#lib/place/CrewOverlays.svelte");
const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

let h;
beforeEach(() => {
	localStorage.clear();
	const app = document.createElement("div");
	app.id = "app";
	document.body.append(app);
	h = mount(Overlays, { target: app });
});
afterEach(() => {
	unmount(h);
	document.body.innerHTML = "";
	crewOnboarding.discard();
	crew.dispose();
});

const dialog = () => document.querySelector('[data-testid="add-server"]');
const field = (name) => dialog().querySelector(`input[name="${name}"]`);
const button = (text) => [...dialog().querySelectorAll("button")].find((b) => b.textContent.trim() === text);
const type = (input, value) => {
	input.value = value;
	input.dispatchEvent(new Event("input", { bubbles: true }));
};
const open = async (what = () => field("ssh-target")) => {
	crewOnboarding.openAt("connect");
	flushSync();
	await until(
		() => document.querySelector('[data-testid="add-server"], [data-testid="crew-onboarding"]'),
		"a setup",
	);
	expect(document.querySelector('[data-testid="crew-onboarding"]')).toBeNull();
	await until(what, "the setup's content");
};
const closed = async () => {
	await until(() => !dialog(), "the dialog is gone");
	await tick();
};

test("adding a server from the app is a dialog over it, never the first-run setup", async () => {
	await open();
	expect(document.querySelector('[data-testid="crew-onboarding"]')).toBeNull();
	expect(dialog().textContent).not.toContain("Skip");
	button("Cancel").click();
	await closed();
	expect(document.querySelector("#app").hasAttribute("inert")).toBe(false);
});

test("what was typed and chosen is still there after Cancel", async () => {
	await open();
	type(field("ssh-target"), "me@box");
	type(field("ssh-port"), "2222");
	dialog().querySelector('input[type="checkbox"]').click();
	button("Password").click();
	flushSync();
	type(field("ssh-password"), "secret");
	button("Cancel").click();
	await closed();
	await open();
	expect([field("ssh-target").value, field("ssh-port").value]).toEqual(["me@box", "2222"]);
	expect(dialog().querySelector('input[type="checkbox"]').checked).toBe(true);
	expect(field("ssh-password").value).toBe("");
});

test("closing while it installs leaves it running, and opening again shows it", async () => {
	await open();
	type(field("ssh-target"), "me@box");
	await until(() => button("Add crew server") && !button("Add crew server").disabled, "ready to add");
	button("Add crew server").click();
	await until(() => install, "the install started");
	button("Continue in background").click();
	await closed();
	await open(() => dialog()?.querySelector('[data-testid="install-rail"]'));
	expect(dialog().textContent).toContain("me@box");
	expect(field("ssh-target")).toBeNull();
	expect(dialog().querySelector('[data-testid="install-rail"]')).not.toBeNull();
	install();
});
