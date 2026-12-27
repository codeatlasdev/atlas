// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import fixtureViews from "../../__fixtures__/channel-views.json";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// Incident (first-user pass, shot 25): Settings > Updates showed "Atlas is up to date" and "Checking…" at once.
// Real section, real store: what is asserted is the card a reader sees while the store is in each state.
const calls = [];
let reinstallFails = null;
let network = Promise.resolve();
tauriMock("@tauri-apps/api/core", () => ({
	// The real serialization of `update_channels` (written by the Rust tests), so the channel cards render for real.
	invoke: async (cmd) => {
		calls.push(cmd);
		if (cmd === "reinstall_app" && reinstallFails) throw reinstallFails;
		if (cmd === "update_channels") return (await network, fixtureViews.views);
		// What the app knows with no network: the same cards with nothing offered.
		if (cmd === "update_channels_offline")
			return fixtureViews.views.map((v) => ({ ...v, offered: null, action: "none" }));
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit(
	"Button",
	"Spinner",
	"Switch",
	"Alert",
	"Kbd",
	"ToggleGroup/SegmentedControl",
	"Tooltip",
	"Skeleton",
);
const { flushSync, mount, unmount } = await import("svelte");
const { updates: u } = await import("#lib/stores/updates.svelte.ts");
const { default: UpdatesSection } = await import("./UpdatesSection.svelte");

const release = (version = "1.5.0-alpha.25") => ({
	version,
	url: "https://x.y/r",
	published_at: "",
	notes: "",
	channel: "alpha",
	action: "update",
	downgrade: false,
	cli_behind: false,
	app_behind: false,
	cli_ahead: false,
	app_ahead: false,
});

let done;
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
	Object.assign(u, {
		info: null,
		release: null,
		error: null,
		checking: false,
		running: null,
		relaunchNeeded: false,
		checkedAt: null,
		channelState: null,
		outcome: "running",
		failure: null,
		log: [],
	});
	reinstallFails = null;
});

function card(state) {
	u.info = {
		app: { version: "1.5.0-alpha.25", dev: false, bundle: "/x", linked_to: null },
		cli: { path: "/y", version: "1.5.0-alpha.25", linked_to: null, error: null },
	};
	Object.assign(u, state);
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(UpdatesSection, { target, props: {} }));
	done = () => unmount(app);
	flushSync();
	return {
		headline: target.querySelector(".hero h2").textContent.trim(),
		hero: target.querySelector(".hero").textContent.replace(/\s+/g, " "),
		updateButton: [...target.querySelectorAll(".hact button")].some((b) =>
			/Update CLI and app/.test(b.textContent),
		),
	};
}

test("while checking, the card says it is checking and gives no verdict, even with an earlier answer", () => {
	const c = card({ release: release(), checkedAt: Date.now(), checking: true });
	expect(c.headline).toBe("Checking for updates…");
	expect(c.hero).not.toMatch(/up to date/i);
	expect(c.hero.match(/Checking/g)).toHaveLength(1);
});

test("a finished check with nothing newer says up to date and nothing about checking", () => {
	const c = card({ release: release(), checkedAt: Date.now() });
	expect(c.headline).toBe("Atlas is up to date");
	expect(c.hero).not.toMatch(/Checking|Looking for/);
});

test("a finished check with a newer release offers the update; a check in flight takes the offer away until it answers", () => {
	const newer = { ...release("1.5.0-alpha.26"), app_behind: true, cli_behind: true };
	const shown = card({ release: newer, checkedAt: Date.now() });
	expect(shown.headline).toBe("Atlas 1.5.0-alpha.26 is available");
	expect(shown.updateButton).toBe(true);
	done();
	document.body.innerHTML = "";
	const again = card({ release: newer, checking: true });
	expect(again.headline).toBe("Checking for updates…");
	expect(again.updateButton).toBe(false);
});

test("a failed check is not 'up to date' just because an earlier one was", () => {
	const c = card({ release: release(), checkedAt: Date.now(), error: "offline" });
	expect(c.headline).toBe("Atlas versions");
	expect(c.hero).not.toMatch(/up to date/i);
});

// #313: the app runs a withdrawn version. The release is the real Rust serialization (fixture), so the field the
// section reads is the one hostd's `latest_release` really sends.
test("a withdrawn running version says why and that updating leaves it", () => {
	card({ release: fixtureViews.release.yanked, checkedAt: Date.now() });
	const text = document.body.textContent.replace(/\s+/g, " ");
	expect(text).toContain("This version was withdrawn");
	expect(text).toContain("Corrupts the workspace file on first launch.");
	expect(text).toContain("Use 1.4.0-beta.2 instead.");
	expect(text).toContain("Update to a safe version.");
});

test("a version that was not withdrawn shows no withdrawal notice", () => {
	card({ release: fixtureViews.release.update, checkedAt: Date.now() });
	expect(document.body.textContent).not.toContain("withdrawn");
});

// The channel and the version in the "newer build than the channel offers" note come from two sources (the followed
// channel's display name and the real `latest_release` serialization), both interpolated into one message.
test("a build newer than the followed channel offers says which channel and which version", () => {
	card({
		release: fixtureViews.release.downgrade,
		checkedAt: Date.now(),
		channelState: { channel: "stable" },
	});
	const note = document.body.querySelector(".skipnote").textContent.replace(/\s+/g, " ");
	expect(note).toContain("newer build than the Stable channel offers (1.3.0)");
});

test("a finished check says when it finished", () => {
	const c = card({ release: release(), checkedAt: Date.now() });
	expect(c.hero).toContain("Checked at");
});

// The menu sweep in CI: on a slow answer from GitHub the picker was a grey block, although the three channels are known
// without it.
test("the channel can be picked while its offer is still being read", async () => {
	let answer;
	network = new Promise((r) => (answer = r));
	u.channels = [];
	card({});
	const settle = async () => {
		for (let i = 0; i < 10; i++) await Promise.resolve();
		flushSync();
	};
	await settle();
	const chan = document.querySelector(".chan");
	const names = () =>
		[...chan.querySelectorAll(".seg button, .seg [role=radio]")].map((b) => b.textContent.trim());
	expect(names()).toEqual(["Stable", "Beta", "Alpha"]);
	expect(chan.textContent).toContain("Checking");
	const offered = fixtureViews.views.find((v) => v.offered).offered;
	expect(chan.textContent).not.toContain(offered);
	answer();
	network = Promise.resolve();
	await settle();
	expect(u.channels).toHaveLength(3);
	expect(u.channels.some((v) => v.offered === offered)).toBe(true);
	expect(chan.textContent).not.toContain("Checking");
});

// A downloaded app puts the CLI in ~/.atlas/bin and edits no shell file: the person asks for that here.
test("a CLI a new terminal cannot find offers to add it to PATH", async () => {
	card({ release: release(), checkedAt: Date.now() });
	expect(document.body.textContent).not.toContain("Add atlas to your terminal");
	done();
	document.body.innerHTML = "";
	u.info = { ...u.info, cli: { ...u.info.cli, needs_path: true } };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(UpdatesSection, { target, props: {} }));
	done = () => unmount(app);
	const button = [...target.querySelectorAll("button")].find((b) =>
		b.textContent.includes("Add atlas to your terminal"),
	);
	calls.length = 0;
	button.click();
	await Promise.resolve();
	expect(calls[0]).toBe("cli_add_to_path");
});

// Regression: picture 139, the card said "Atlas is up to date" above a red Download step.
test("a failed reinstall says it failed and why, and Retry runs the same command again", async () => {
	reinstallFails = "download failed: connection reset";
	u.whatsNewOpen = true; // the sheet words the failure itself: no toast
	await u.reinstall();
	u.whatsNewOpen = false;
	const c = card({ release: release(), checkedAt: Date.now() });
	expect(c.headline).not.toMatch(/up to date/i);
	expect(c.headline).toBe("The update failed.");
	expect(c.hero).toContain("download failed: connection reset");
	calls.length = 0;
	[...document.querySelectorAll(".hact button")].find((b) => b.textContent.trim() === "Retry").click();
	await Promise.resolve();
	expect(calls[0]).toBe("reinstall_app");
});

// Regression: picture 138, a green check sat beside "Updating".
test("while installing, the badge is not the up-to-date check", () => {
	card({ release: release(), checkedAt: Date.now(), running: "update" });
	expect(document.querySelector(".badge .lucide-circle-check, .badge .lucide-check-circle-2")).toBeNull();
});
