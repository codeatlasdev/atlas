// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The servers of the "Computers and servers" page with several of them (#1319), on the real page and the real kit menu.
// What `member_list` answers, by server (hostd tells each person their own role): empty when a test does not set one.
const roleOf: Record<string, string> = {};
/** What a test makes a command of the shell answer. */
const answers: Record<string, () => unknown> = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => {
		if (cmd === "host_call" && a.cmd === "member_list" && roleOf[a.args.host]) {
			return {
				active: true,
				me: "m-me",
				members: [
					{ id: "owner", name: "Boss", role: "owner", devices: [] },
					{ id: "m-me", name: "Me", role: roleOf[a.args.host], devices: [] },
				],
			};
		}
		if (answers[cmd]) return answers[cmd]();
		// The lists of the computers section of the page.
		return cmd === "computers_list" || cmd === "computer_access" || cmd === "ssh_config_hosts" ? [] : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.useRealKit(
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuLabel",
	"Alert",
	"Button",
	"Dialog",
	"TextField",
);

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: ComputersPage } = await import("./ComputersPage.svelte");
const { page: shared } = await import("./MyComputers.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const realSettings = crewNav.openSettings.bind(crewNav);
const { forgetRoles } = await import("#lib/crew/people/people.svelte.ts");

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
	forgetRoles();
	for (const k of Object.keys(roleOf)) delete roleOf[k];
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
const openCard = (t, key) =>
	[...card(t, key).querySelectorAll("button")].find((b) => b.textContent.trim() === "Open").click();
const openMore = async (t) => {
	t.querySelector(".more").click();
	await settle();
};

test("one server: its row names it and opens its page; the page's menu has one New group and the plain Pause all", async () => {
	const t = await render();
	expect(card(t, A).textContent).toContain("north");
	openCard(t, A);
	expect(opened).toEqual([A]);
	await openMore(t);
	expect(items().filter((x) => x.startsWith("New group"))).toHaveLength(1);
	expect(items()).toContain("Pause all");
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
	await press("Show a code for this computer");
	const said = () => document.querySelector("[role=alert]")?.textContent ?? "";
	expect(said()).toContain("person");
	expect(document.body.textContent).not.toContain('"code"');
	expect(document.querySelector(".wait")).toBeNull();
	await press("Retry");
	expect(asked).toBe(2);
	expect(page.isConnected).toBe(true);
});

test("two servers: a row each with its own page, one New group, Pause all servers (2), then the rest", async () => {
	crew.servers = [...crew.servers, srv(B, "atlas-crew@south")];
	const t = await render();
	expect(card(t, B).querySelector(".state.online")).not.toBeNull();
	await openMore(t);
	const at = (prefix) => items().findIndex((x) => x.startsWith(prefix));
	expect(at("New group")).toBeLessThan(at("Pause all servers (2)"));
	expect(at("Pause all servers (2)")).toBeLessThan(at("Integrations"));
	expect(at("Integrations")).toBeLessThan(at("What's new"));
	expect(at("What's new")).toBeLessThan(at("Help"));
	expect(items().filter((x) => x.startsWith("New group"))).toHaveLength(1);
	openCard(t, B);
	expect(opened).toEqual([B]);
});

test("a server that does not answer says so, keeps Retry and still opens; a pause shows on its row", async () => {
	crew.servers = [
		...crew.servers,
		srv(B, "atlas-crew@south", { ok: false, conn: "unreachable", paused: true }),
	];
	const t = await render();
	expect(card(t, B).textContent).toContain("Can't reach");
	expect(card(t, B).textContent).toContain("Paused");
	expect([...card(t, B).querySelectorAll("button")].map((b) => b.textContent.trim())).toContain("Retry");
	expect([...card(t, A).querySelectorAll("button")].map((b) => b.textContent.trim())).not.toContain("Retry");
	openCard(t, B);
	expect(opened).toEqual([B]);
});

test("a server joined with a code has its row and opens its page like the ssh ones", async () => {
	const IROH = "iroh:1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
	crew.servers = [...crew.servers, srv(IROH, "Ship")];
	const t = await render();
	openCard(t, IROH);
	expect(opened).toEqual([IROH]);
	await openMore(t);
	expect(items().filter((x) => x.startsWith("Pause all servers (2)"))).toHaveLength(1);
});

// Reported on #1364: on a server this computer only joined, Pause all looked as available as on its own.
test("Pause all says it needs a server this person may pause, and is off when there is none", async () => {
	const IROH = "iroh:1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		srv(IROH, "Ship", { device: { scopes: ["read"] } }),
	];
	const t = await render();
	t.querySelector(".more").click();
	await settle();
	const pause = item("Pause all");
	expect(
		pause.getAttribute("aria-disabled") === "true" ||
			pause.disabled === true ||
			pause.hasAttribute("data-disabled"),
	).toBe(true);
	expect(pause.textContent).toContain("Only an owner can pause");
});

// Reported on #1364: an operator who holds `act` on a joined server saw Pause all on, until the page of that server was
// opened (the role was read only there); hostd then refused, after the other servers had paused.
test("Pause all is off for an operator on the only server from the first menu, without opening its page", async () => {
	const IROH = "iroh:1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
	roleOf[IROH] = "operator";
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		srv(IROH, "Ship", { device: { scopes: ["read", "act"] } }),
	];
	const t = await render();
	await settle();
	t.querySelector(".more").click();
	await settle();
	const pause = item("Pause all");
	expect(
		pause.getAttribute("aria-disabled") === "true" ||
			pause.disabled === true ||
			pause.hasAttribute("data-disabled"),
	).toBe(true);
	expect(pause.textContent).toContain("Only an owner can pause");
});

test("Pause all keeps the owner's server when another one only lets this person in as an operator", async () => {
	const OWN = "iroh:aa2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
	const JOINED = "iroh:bb2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
	roleOf[OWN] = "owner";
	roleOf[JOINED] = "operator";
	const act = { device: { scopes: ["read", "act"] } };
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		srv(OWN, "Mine", act),
		srv(JOINED, "Theirs", act),
	];
	const t = await render();
	await settle();
	t.querySelector(".more").click();
	await settle();
	expect(items().filter((x) => x.startsWith("Pause all servers (1)"))).toHaveLength(1);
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
