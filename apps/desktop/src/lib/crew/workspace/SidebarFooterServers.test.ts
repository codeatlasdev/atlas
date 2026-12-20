// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The footer pill and menu with several crew servers (#1319), on the real footer and the real kit menu.
// What `member_list` answers, by server (hostd tells each person their own role): empty when a test does not set one.
const roleOf: Record<string, string> = {};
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
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.useRealKit(
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"DropdownMenu/DropdownMenuLabel",
);

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: SidebarFooter } = await import("./SidebarFooter.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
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
	opened = [];
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }, srv(A, "atlas-crew@north")];
});
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});
async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(SidebarFooter, {
			target,
			props: { onintegrations() {}, onsettings: (key) => opened.push(key), onhelp() {} },
		}),
	);
	done = () => (unmount(app), target.remove());
	await tick();
	return target;
}

test("one server: the pill names it, the menu has its settings item, one New group and the plain Pause all", async () => {
	const t = await render();
	expect(t.querySelector(".footer-pill").textContent).toContain("north");
	t.querySelector(".footer-pill").click();
	await settle();
	expect(items().some((x) => x.startsWith("Crew server settings"))).toBe(true);
	expect(items().filter((x) => x.startsWith("New group"))).toHaveLength(1);
	expect(items()).toContain("Pause all");
	item("north").click();
	await settle();
	expect(opened).toEqual([A]);
});

test("two servers: the pill counts them, each row opens its own page, one New group, Pause all servers (2)", async () => {
	crew.servers = [...crew.servers, srv(B, "atlas-crew@south")];
	const t = await render();
	expect(t.querySelector(".footer-pill").textContent).toContain("2 servers");
	expect(t.querySelector(".footer-pill .server-dot").classList.contains("online")).toBe(true);
	t.querySelector(".footer-pill").click();
	await settle();

	// Servers and Add first, then the actions, then Integrations, What's new, Help.
	const order = items().map((x) => x.replace(/(Online|Connecting|Can't reach).*$/, "").trim());
	const at = (prefix) => order.findIndex((x) => x.startsWith(prefix));
	expect(at("north")).toBeLessThan(at("south"));
	expect(at("south")).toBeLessThan(at("Add a crew server"));
	expect(at("Add a crew server")).toBeLessThan(at("New group"));
	expect(at("New group")).toBeLessThan(at("Pause all servers (2)"));
	expect(at("Pause all servers (2)")).toBeLessThan(at("Integrations"));
	expect(at("Integrations")).toBeLessThan(at("What's new"));
	expect(at("What's new")).toBeLessThan(at("Help"));
	expect(order.filter((x) => x.startsWith("New group"))).toHaveLength(1);
	// No generic "settings" item that would not say which server.
	expect(order.some((x) => x.startsWith("Crew server settings"))).toBe(false);

	item("south").click();
	await settle();
	expect(opened).toEqual([B]);
});

test("the pill's dot is green only when every server answers, and a pause shows on the pill", async () => {
	crew.servers = [
		...crew.servers,
		srv(B, "atlas-crew@south", { ok: false, conn: "unreachable", paused: true }),
	];
	const t = await render();
	expect(t.querySelector(".footer-pill .server-dot").classList.contains("online")).toBe(false);
	expect(t.querySelector(".footer-pill .paused-tag")).not.toBeNull();
	t.querySelector(".footer-pill").click();
	await settle();
	// An unreachable server opens its page too, and keeps Retry.
	expect(items().filter((x) => x === "Retry")).toHaveLength(1);
	item("south").click();
	await settle();
	expect(opened).toEqual([B]);
});

test("a server joined with a code counts and opens its page like the ssh ones", async () => {
	const IROH = "iroh:1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
	crew.servers = [...crew.servers, srv(IROH, "Ship")];
	const t = await render();
	expect(t.querySelector(".footer-pill").textContent).toContain("2 servers");
	t.querySelector(".footer-pill").click();
	await settle();
	expect(items().filter((x) => x.startsWith("Pause all servers (2)"))).toHaveLength(1);
	item("Ship").click();
	await settle();
	expect(opened).toEqual([IROH]);
});

// Reported on #1364: on a server this computer only joined, Pause all looked as available as on its own.
test("Pause all says it needs a server this person may pause, and is off when there is none", async () => {
	const IROH = "iroh:1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true },
		srv(IROH, "Ship", { device: { scopes: ["read"] } }),
	];
	const t = await render();
	t.querySelector(".footer-pill").click();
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
	t.querySelector(".footer-pill").click();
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
	t.querySelector(".footer-pill").click();
	await settle();
	expect(items().filter((x) => x.startsWith("Pause all servers (1)"))).toHaveLength(1);
});
