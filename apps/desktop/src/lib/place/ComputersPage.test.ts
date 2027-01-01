// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The servers of the "Computers and servers" page with several of them (#1319), on the real page and the real kit menu.
/** What a test makes a command of the shell answer. */
const answers: Record<string, () => unknown> = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => {
		if (answers[cmd]) return answers[cmd]();
		// The lists of the computers section of the page.
		return cmd === "computers_list" || cmd === "computer_access" || cmd === "ssh_config_hosts" ? [] : {};
	},
}));
/** What the shell tells the page, by event. */
const heard: Record<string, ((e: { payload: unknown }) => void)[]> = {};
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (event, on) => {
		(heard[event] ??= []).push(on);
		return () => {};
	},
}));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.useRealKit(
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuLabel",
	"Alert",
	"Button",
	"Button/IconButton",
	"Tooltip",
	"Dialog",
	"TextField",
);

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: ComputersPage } = await import("./ComputersPage.svelte");
const { page: shared } = await import("./MyComputers.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { computers } = await import("#lib/computers/computers.svelte.ts");
const { hostPrompt, hostState } = await import("#lib/stores/hostStatus.svelte.ts");
const { default: wire } = await import("#lib/__fixtures__/hostd-wire.json");
const realSettings = crewNav.openSettings.bind(crewNav);

const A = "ssh:atlas-crew@north";
const B = "ssh:atlas-crew@south";
const srv = (key, name, over = {}) => ({ key, name, ok: true, conn: "ok", crewmates: [], ...over });
const settle = async () => (flushSync(), await tick(), await new Promise((r) => setTimeout(r, 30)));
const items = () => [...document.querySelectorAll("[role=menuitem]")].map((e) => e.textContent.trim());
const item = (text) =>
	[...document.querySelectorAll("[role=menuitem]")].find((e) => e.textContent.includes(text));

let done;
let opened: string[];
beforeEach(() => {
	for (const k of Object.keys(answers)) delete answers[k];
	Object.assign(shared, { codeOpen: false, share: null, refused: "" });
	opened = [];
	crewNav.openSettings = (opts) => void opened.push(opts.hostKey);
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }, srv(A, "atlas-crew@north")];
});
afterEach(() => {
	done?.();
	done = undefined;
	crewNav.openSettings = realSettings;
	document.body.innerHTML = "";
});
async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(ComputersPage, { target }));
	done = () => (unmount(app), target.remove());
	await tick();
	return target;
}

const card = (t, key) => t.querySelector(`[data-server="${key}"]`);
/** What each button is called: its label, or its words. */
const named = (b) => b.getAttribute("aria-label") ?? b.textContent.trim();
const buttons = (el) => [...el.querySelectorAll("button")].map(named);
const openCard = (t, key) =>
	[...card(t, key).querySelectorAll("button")].find((b) => named(b) === "Open server").click();

test("a server's card names it, and the card and its button open its page", async () => {
	const t = await render();
	expect(card(t, A).textContent).toContain("north");
	openCard(t, A);
	card(t, A).querySelector(".name").click();
	expect(opened).toEqual([A, A]);
	// Nothing about this machine was saved: no menu, and the page has no "…" of its own.
	expect(card(t, A).querySelector(".machine-more")).toBeNull();
	expect(t.querySelector("header .more")).toBeNull();
});

// Owner: one machine showed twice, as a server card and as an SSH row.
test("a saved SSH host that is a server is that card, with the test in its menu; other hosts are listed apart", async () => {
	answers.settings_get = () => ({ sshHosts: [{ alias: "atlas-crew@north" }, { alias: "prod" }] });
	answers.ssh_test = () => ({ home: "/root", arch: "arm64", os: "linux", atlas: "1.5.0" });
	const t = await render();
	await settle();
	const rows = [...t.querySelectorAll("[data-setting=ssh-hosts] .label")].map((e) => e.textContent);
	expect(rows).toEqual(["prod"]);
	card(t, A).querySelector(".machine-more").click();
	await settle();
	expect(items()).toEqual(["Test connection", "Add as computer", "Remove saved SSH host"]);
	item("Test connection").click();
	await settle();
	expect(card(t, A).querySelector("[role=status]").textContent).toContain("linux arm64");
});

test("a card says who works there now, and nothing about that when the server does not answer", async () => {
	const mate = (id, name, state) => ({ id, name, state });
	const crewmates = [mate("z", "Zoro", "working"), mate("n", "Nami", "needs_you")];
	crew.servers = [
		...crew.servers.slice(0, 1),
		srv(A, "atlas-crew@north", { crewmates }),
		srv(B, "atlas-crew@south", { crewmates, ok: false, conn: "unreachable", paused: true }),
	];
	const t = await render();
	expect(card(t, A).textContent).toContain("Waiting for you: Nami");
	expect(card(t, A).textContent).toContain("Working now: Zoro");
	expect(card(t, B).textContent).not.toContain("Working now");
	expect(card(t, B).textContent).toContain("Can't reach");
	expect(card(t, B).textContent).toContain("Paused");
	expect(buttons(card(t, B))).toContain("Retry");
	expect(buttons(card(t, A))).not.toContain("Retry");
	openCard(t, B);
	expect(opened).toEqual([B]);
});

// Real app, 2026-12-30: the refusal was raw JSON in a notice, over a dialog that waited for ever.
test("a code this computer refuses to make says why in the dialog, with Retry", async () => {
	let asked = 0;
	answers.computers_list = () => [{ id: "me", name: "Mac", here: true, os: "macos", engines: [], agents: 0 }];
	answers.computer_share = () => {
		asked++;
		throw { code: "computer.needs_person", args: {}, message: "only a person at this computer may do this" };
	};
	const page = await render();
	await settle();
	const press = async (text) => {
		[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === text).click();
		await settle();
	};
	await press("Connect from another computer");
	const said = () => document.querySelector("[role=alert]")?.textContent ?? "";
	expect(said()).toContain("person");
	expect(document.body.textContent).not.toContain('"code"');
	expect(document.querySelector(".wait")).toBeNull();
	await press("Retry");
	expect(asked).toBe(2);
	expect(page.isConnected).toBe(true);
});

// Windows, app alpha.34 on a running alpha.33 host: the list was a red box with serde's refusal of `computer_list`.
test("a terminal host older than the app gets a calm notice that restarts it, and the computers come back", async () => {
	const refusal = wire.rejections.find((r) => r.code === "hostd.unknown_command");
	let current = false;
	let restarts = 0;
	const me = { id: "me", name: "Mac", here: true, os: "macos", engines: [], agents: 0 };
	const box = { ...me, id: "box", name: "build-box", here: false, os: "linux", link: "connected" };
	const listed = () => {
		if (!current) throw refusal;
		return [me, box];
	};
	answers.computers_list = listed;
	answers.computer_access = () => (current ? [] : listed());
	answers.host_restart = () => void restarts++;
	const t = await render();
	await settle();
	expect(t.textContent).toContain("still the old version");
	expect(t.textContent).not.toContain("computer_list");
	expect(t.querySelector(".ca-alert--error")).toBeNull();
	const restart = () => [...t.querySelectorAll(".old-host button")];
	expect(restart().map((b) => b.textContent.trim())).toEqual(["Restart"]);

	// With terminals running the restart is asked first, in the existing prompt.
	hostState.ptys = [{ id: "p1", title: "zsh", cwd: "/", argv: [] }];
	flushSync();
	restart()[0].click();
	expect([hostPrompt.open, restarts]).toEqual([true, 0]);
	hostPrompt.open = false;

	hostState.ptys = [];
	flushSync();
	restart()[0].click();
	await settle();
	expect(restarts).toBe(1);

	current = true;
	for (const on of heard["host://reconnected"]) on({ payload: { host: "local" } });
	await settle();
	expect(t.textContent).toContain("build-box");
	expect(t.textContent).not.toContain("still the old version");
	computers.list = [];
	computers.ready = false;
});

test("a server that already runs Atlas is added by its address, under its host name", async () => {
	const add = spyOn(crew, "addServer").mockResolvedValue(undefined);
	const { default: ServerConnect } = await import("./ServerConnect.svelte");
	const target = document.createElement("div");
	document.body.append(target);
	let closed = 0;
	const app = flushSync(() => mount(ServerConnect, { target, props: { onclose: () => closed++ } }));
	done = () => (unmount(app), target.remove());
	const field = document.querySelector("form input");
	field.value = "atlas-crew@east";
	field.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
	field.closest("form").dispatchEvent(new Event("submit", { cancelable: true }));
	await settle();
	expect(add).toHaveBeenCalledWith("atlas-crew@east", "east");
	expect(closed).toBe(1);
	add.mockRestore();
});
