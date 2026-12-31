// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../../test/setup.ts";
import { afterEach, afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../../test/tauri.ts";
import fixture from "../../../../../../../testdata/crew/member_list_people.json" with { type: "json" };
import byProject from "../../../../../../../testdata/crew/member_list_projects.json" with { type: "json" };

// The People section of a crew server's page (#1314) on the real section, rows and kit. Only the IPC is a fake: it answers
// `member_list` with the real replies of hostd (written by its serializer) for the owner and for a member, and records every
// call, so a button that said "Remove" but sent something else, or a member's screen that offered what hostd refuses, fails.
type Call = { cmd: string; args: Record<string, unknown> };
const calls: Call[] = [];
const A = "ssh:atlas-crew@north";
let list: Record<string, unknown> = fixture.as_owner;
let caps = ["crew_members", "crew_people", "crew_invites"];
let invites: unknown[] = [];
let down = false;
const refuse: Record<string, string> = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd?: string; args?: Record<string, unknown> } = {}) => {
		if (cmd === "system_info") return { app: { version: "1.5.0-alpha.32" }, cli: {} };
		if (cmd !== "host_call") return {};
		calls.push({ cmd: a.cmd, args: a.args ?? {} });
		if (down) throw "ssh: connection refused";
		if (refuse[a.cmd]) throw refuse[a.cmd];
		switch (a.cmd) {
			case "info":
				return { version: "1.5.0-alpha.32", caps };
			case "member_list":
				return list;
			case "invite_list":
				return { invites };
			case "crew_telegram_link":
				return { code: "123456", member: a.args.member };
			case "invite_renew":
				return { invite: invites[0], link: "atlas://crew/join#new-token", code: "ABC-123" };
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
const uiKit = await import("../../../../../test/uiKit.ts");
await uiKit.useRealKit(
	"Alert",
	"Avatar",
	"Badge",
	"Button",
	"Dialog",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"EmptyState",
	"Select",
	"Skeleton",
	"Spinner",
);
const kit = await import("@codeatlasdev/ui");
const toasts: string[] = [];
kit.toast.error = (m: string) => toasts.push(`error: ${m}`);
kit.toast.success = (m: string) => toasts.push(m);

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: People } = await import("./People.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");
const { inviteFor } = await import("#lib/crew/invite/inviteFor.svelte.ts");

let done: (() => void) | undefined;
// The stub below must not outlive this file.
const realClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
afterAll(() => {
	if (realClipboard) Object.defineProperty(navigator, "clipboard", realClipboard);
	else delete navigator.clipboard;
});

beforeEach(() => {
	crew.servers = [{ key: A, name: "atlas-crew@north", ok: true, conn: "ok", crewmates: [] }];
});
afterEach(() => {
	crew.dispose();
	done?.();
	done = undefined;
	calls.length = 0;
	toasts.length = 0;
	ask.current = null;
	inviteFor.at = null;
	list = fixture.as_owner;
	caps = ["crew_members", "crew_people", "crew_invites"];
	invites = [];
	down = false;
	for (const k of Object.keys(refuse)) delete refuse[k];
	document.body.innerHTML = "";
});

const settle = async () => {
	for (let i = 0; i < 8; i++) await tick();
	flushSync();
	await new Promise((r) => setTimeout(r, 20));
	flushSync();
};
async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(People, { target, props: { hostKey: A, name: "atlas-crew@north" } }));
	done = () => unmount(app);
	await settle();
	return target;
}
const button = (root: ParentNode, text: string) =>
	[...root.querySelectorAll("button")].find((b) => b.textContent.trim() === text);
const buttons = (root: ParentNode, text: string) =>
	[...root.querySelectorAll("button")].filter((b) => b.textContent.trim() === text);
const rowOf = (root: ParentNode, name: string) =>
	[...root.querySelectorAll(".row")].find((r) => r.querySelector(".label")?.textContent.trim() === name);
const labels = (t: ParentNode) => [...t.querySelectorAll(".row .label")].map((l) => l.textContent.trim());
/** Answer the confirmation the section opened (the app's own dialog, `ask`). */
async function confirm(yes: boolean) {
	expect(ask.current, "no confirmation was asked").not.toBeNull();
	const q = ask.current;
	ask.current.resolve(yes);
	await settle();
	return q;
}
const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd);

test("two members on a fixture server: both are listed with their devices, and the roles table says what hostd enforces", async () => {
	invites = [
		{
			id: "i-1",
			role: "operator",
			name: "Luan",
			created_at: 1,
			expires_at: Math.floor(Date.now() / 1000) + 7200,
			created_by: "owner",
			state: "pending",
		},
	];
	const t = await render();
	expect(labels(t).filter((l) => ["Owner", "Ana", "Vi"].includes(l))).toEqual(["Owner", "Ana", "Vi"]);
	const ana = rowOf(t, "Ana");
	// Name, GitHub login, joined, invited by, last active; and under it her device with when it was last seen.
	expect(ana.textContent).toContain("GitHub: octocat");
	// The owner reads "You" for what they did themselves.
	expect(ana.textContent).toContain("invited by You");
	expect(ana.textContent).toMatch(/joined /);
	expect(ana.textContent).toMatch(/Active /);
	expect(ana.textContent).toContain("Ana's phone");
	expect(ana.textContent).toMatch(/Phone · Last seen /);
	expect(button(ana, "Revoke device")).toBeDefined();
	// A member with no linked GitHub login says what that costs; one never seen says so, never a made-up time.
	const vi = rowOf(t, "Vi");
	expect(vi.textContent).toContain("No GitHub login: no trailer on pull requests");
	expect(vi.textContent).toContain("not active yet");
	expect(vi.textContent).toContain("Never connected");
	// The pending invite, with Copy link and Revoke.
	const pending = rowOf(t, "Invite for Luan");
	expect(pending.textContent).toContain("Operator");
	expect(pending.textContent).toMatch(/expires in 1[0-9]? ?h|expires in 2 hr|expires in 2h/i);
	expect(button(pending, "Copy link")).toBeDefined();
	expect(button(pending, "Revoke")).toBeDefined();
	// What each role can do: every role, from the table the server sent.
	const roleTable = t.querySelector("table");
	expect([...roleTable.querySelectorAll("tbody th")].map((x) => x.textContent.trim())).toEqual([
		"Owner",
		"Operator",
		"Viewer",
	]);
	expect(roleTable.textContent).toContain("see crewmates, tasks and the audit");
	expect(roleTable.textContent).toContain("manage secrets");
});

test("the owner changes a role after a confirmation that names what lowering it takes away", async () => {
	const t = await render();
	const select = rowOf(t, "Ana").querySelector("[role=combobox], button[aria-haspopup=listbox]");
	select.click();
	await settle();
	[...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim() === "Viewer").click();
	await settle();
	const q = await confirm(true);
	expect(q.description).toContain("taken off their screen");
	await settle();
	expect(sent("member_set")).toEqual([
		{ cmd: "member_set", args: { host: A, id: "m-aaaaaaaa", role: "viewer" } },
	]);
	expect(toasts).toContain("Ana is now viewer");
});

/** What a screen reader calls `el` when other elements name it: the kit's picker is its label and then its value. */
const calledBy = (el: Element) =>
	(el.getAttribute("aria-labelledby") ?? "")
		.split(" ")
		.map((id) => document.getElementById(id)?.textContent?.trim() ?? "")
		.join(" ");

/** Pick `option` in the picker named `label`. */
async function pick(root: ParentNode, label: string, option: string) {
	const at = [...root.querySelectorAll("[role=combobox], button[aria-haspopup=listbox]")].find((b) =>
		calledBy(b).startsWith(label),
	);
	expect(at, `no picker named ${label}`).toBeDefined();
	at.click();
	await settle();
	[...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim() === option).click();
	await settle();
}

test("somebody of some projects shows each with its role, no Telegram, and is changed project by project", async () => {
	list = byProject.as_owner;
	const t = await render();
	const rica = rowOf(t, "Rica");
	expect(rica.textContent).toContain("AC: Operator");
	expect(rica.textContent).toContain("Cofre Azul: Viewer");
	expect(button(rica, "Link Telegram")).toBeUndefined();
	// Raising asks nothing; it is sent for that project and no other.
	await pick(rica, "Role of Rica in Cofre Azul", "Cofre Azul: Operator");
	expect(sent("member_project_set")).toEqual([
		{
			cmd: "member_project_set",
			args: { host: A, id: "m-aaaaaaaa", group: "group-blue", role: "operator" },
		},
	]);
	expect(toasts).toContain("Rica is now operator in Cofre Azul");
	// Taking one out asks first; the last one says that the person leaves the server.
	await pick(rowOf(t, "Rica"), "Role of Rica in AC", "Take out of AC");
	expect((await confirm(false)).description).toContain("stop seeing AC");
	await pick(rowOf(t, "Vera"), "Role of Vera in AC", "Take out of AC");
	expect((await confirm(true)).description).toContain("they leave");
	expect(sent("member_project_set")).toHaveLength(2);
	expect(sent("member_project_set")[1].args).toEqual({
		host: A,
		id: "m-bbbbbbbb",
		group: "group-ac",
		role: null,
	});
});

test("a person of one project reads their own project and the owner, with nothing to change", async () => {
	list = byProject.as_person;
	const t = await render();
	expect(labels(t).slice(0, 2)).toEqual(["Vera", "Owner"]);
	expect(rowOf(t, "Vera").textContent).toContain("AC: Viewer");
	expect(rowOf(t, "Vera").querySelector("[role=combobox]")).toBeNull();
	expect(document.body.textContent).not.toContain("Rica");
	expect(document.body.textContent).not.toContain("Cofre Azul");
});

test("asked from a project, the invite opens on it; from this page, on the whole server", async () => {
	caps = [...caps, "project_members"];
	crew.servers = [{ ...crew.servers[0], groups: [{ id: "g-ac", name: "AC", projects: [] }] }];
	inviteFor.at = { hostKey: A, id: "g-ac" };
	await render();
	const dialog = () => document.querySelector("[role=dialog]");
	expect(dialog().textContent).toContain("Only AC");
	expect(inviteFor.at).toBeNull();
	button(dialog(), "Create invite").click();
	await settle();
	expect(sent("invite_create")[0].args).toMatchObject({ projects: [{ group: "g-ac", role: "operator" }] });
	expect(sent("invite_create")[0].args).not.toHaveProperty("role");
});

test("declining the confirmation sends nothing", async () => {
	const t = await render();
	button(rowOf(t, "Vi"), "Remove from server").click();
	await settle();
	await confirm(false);
	expect(sent("member_remove")).toEqual([]);
});

test("removing a member says what happens to their devices and to what they did, then removes them", async () => {
	const t = await render();
	button(rowOf(t, "Ana"), "Remove from server").click();
	await settle();
	const q = await confirm(true);
	expect(q.title).toBe("Remove Ana from north?");
	expect(q.description).toContain("Their device stops working at once");
	expect(q.description).toContain("keep their name");
	expect(sent("member_remove")).toEqual([{ cmd: "member_remove", args: { host: A, id: "m-aaaaaaaa" } }]);
	// The list is read again after: the screen shows what hostd holds.
	expect(sent("member_list").length).toBeGreaterThanOrEqual(2);
});

test("revoking one device asks first and sends that device, not the person", async () => {
	const t = await render();
	button(rowOf(t, "Ana"), "Revoke device").click();
	await settle();
	const q = await confirm(true);
	expect(q.title).toBe("Revoke Ana's phone?");
	expect(sent("member_device_revoke")).toEqual([
		{ cmd: "member_device_revoke", args: { host: A, node_id: "node-a" } },
	]);
	expect(sent("member_remove")).toEqual([]);
});

test("a member who is not the owner: their own entry first, read-only, their devices, Leave, and Invite someone off with the reason", async () => {
	list = fixture.as_member;
	const t = await render();
	expect(labels(t).filter((l) => ["Owner", "Ana", "Vi"].includes(l))).toEqual(["Ana", "Owner", "Vi"]);
	const ana = rowOf(t, "Ana");
	expect(ana.textContent).toContain("You");
	expect(button(ana, "Revoke device")).toBeDefined();
	expect(button(ana, "Leave this server")).toBeDefined();
	// Nobody else's row offers anything: no role picker, no Remove, no devices to revoke.
	for (const name of ["Owner", "Vi"]) {
		const row = rowOf(t, name);
		expect(row.querySelectorAll("button"), name).toHaveLength(0);
	}
	expect(buttons(t, "Remove from server")).toHaveLength(0);
	expect(ana.querySelector("[role=combobox], button[aria-haspopup=listbox]")).toBeNull();
	// Visible and off, with who can use it.
	const invite = button(t, "Invite someone");
	expect(invite.disabled).toBe(true);
	expect(t.textContent).toContain("Only the owner of north can change this.");
	// The owner's pending invites are not asked for and not shown.
	expect(sent("invite_list")).toEqual([]);
	expect(t.textContent).not.toContain("Pending invites");
});

test("leaving asks first, then sends member_leave and takes the server off this computer's list", async () => {
	list = fixture.as_member;
	const t = await render();
	button(rowOf(t, "Ana"), "Leave this server").click();
	await settle();
	const q = await confirm(true);
	expect(q.title).toBe("Leave north?");
	expect(sent("member_leave")).toHaveLength(1);
	expect(toasts).toContain("You left north");
	// Every device of theirs was cut off, this computer's too: the list is not read again (it would be refused).
	expect(sent("member_list")).toHaveLength(1);
});

test("a server that refuses an action says why and the list is read again", async () => {
	refuse.member_remove = "crew.member.owner_fixed";
	const t = await render();
	button(rowOf(t, "Vi"), "Remove from server").click();
	await settle();
	await confirm(true);
	expect(toasts.some((x) => x.startsWith("error:"))).toBe(true);
	expect(sent("member_list").length).toBeGreaterThanOrEqual(2);
});

test("only the owner on the server: one line on why add someone, and the button", async () => {
	list = { ...fixture.as_owner, active: false, members: [fixture.as_owner.members[0]] };
	const t = await render();
	expect(labels(t)).toContain("Owner");
	expect(t.textContent).toContain("Only you are on north");
	expect(button(t, "Invite someone").disabled).toBe(false);
	expect(t.textContent).not.toContain("Pending invites");
});

test("Copy link makes a new link for the invite, copies it and says the old one stopped working", async () => {
	invites = [
		{
			id: "i-1",
			role: "viewer",
			created_at: 1,
			expires_at: Math.floor(Date.now() / 1000) + 90_000,
			created_by: "owner",
			state: "pending",
		},
	];
	let copied = "";
	Object.defineProperty(navigator, "clipboard", {
		value: { writeText: async (s: string) => (copied = s) },
		configurable: true,
	});
	const t = await render();
	button(rowOf(t, "Invite as Viewer"), "Copy link").click();
	await settle();
	expect(sent("invite_renew")).toEqual([{ cmd: "invite_renew", args: { host: A, id: "i-1" } }]);
	expect(copied).toBe("atlas://crew/join#new-token");
	expect(toasts).toContain("Link copied. The link this invite had before no longer works.");
});

test("a server too old to list people says so and where to update it", async () => {
	caps = ["crew_members"];
	const t = await render();
	expect(t.textContent).toContain("This server cannot list people yet");
	expect(sent("member_list")).toEqual([]);
});

test("a server that does not answer shows the error with a way to retry, never an empty list", async () => {
	down = true;
	const t = await render();
	expect(t.textContent).toContain("Could not read the people of north");
	expect(t.textContent).toContain("ssh: connection refused");
	expect(button(t, "Retry")).toBeDefined();
	expect(labels(t)).not.toContain("Owner");
});

test("Link Telegram asks hostd for that member's code and shows what to send, and says who has no channel", async () => {
	list = {
		...fixture.as_owner,
		members: fixture.as_owner.members.map((x) =>
			x.id === "m-aaaaaaaa" ? { ...x, channels: { telegram: 0, push: 0 } } : x,
		),
	};
	const t = await render();
	expect(rowOf(t, "Ana").textContent).toContain("no Telegram or push channel linked");
	expect(buttons(rowOf(t, "Owner"), "Link Telegram")).toHaveLength(0);
	button(rowOf(t, "Ana"), "Link Telegram").click();
	await settle();
	expect(sent("crew_telegram_link")).toEqual([
		{ cmd: "crew_telegram_link", args: { host: A, member: "m-aaaaaaaa" } },
	]);
	expect(document.body.textContent).toContain(
		"Send /start 123456 to your Telegram bot from the chat of Ana, within 10 minutes.",
	);
});

test("Link Telegram on a server whose Atlas does not know the command says so in words and what to do, not serde's list of commands", async () => {
	refuse.crew_telegram_link =
		"bad request: unknown variant `crew_telegram_link`, expected one of `pty_create`, `pty_attach`, `pty_write`";
	const t = await render();
	button(rowOf(t, "Ana"), "Link Telegram").click();
	await settle();
	expect(toasts).toEqual([
		"error: This server's Atlas is too old to link Telegram. Update it from Overview, then try again.",
	]);
	expect(document.body.textContent).not.toContain("pty_create");
});

test("closing the Telegram code gives the keyboard back to the button that asked for it, though the button was off while the code was fetched", async () => {
	const t = await render();
	const ask = button(rowOf(t, "Ana"), "Link Telegram");
	ask.focus();
	ask.click();
	// A browser takes the focus off a button the moment it is disabled, and the button is off while the code is fetched.
	ask.blur();
	await settle();
	const dialog = document.querySelector("dialog");
	expect(dialog?.textContent).toContain("123456");
	button(dialog, "Close").click();
	await settle();
	await new Promise((r) => setTimeout(r, 50));
	expect(document.activeElement).toBe(ask);
});

test("every Remove, Revoke and Copy link is named for who or what it acts on, and still contains its visible words", async () => {
	invites = [
		{
			id: "i-1",
			name: "Studio guest",
			role: "viewer",
			created_by: "owner",
			expires_at: Math.floor(Date.now() / 1000) + 3600 * 5,
			state: "open",
		},
		{
			id: "i-2",
			role: "operator",
			created_by: "owner",
			expires_at: Math.floor(Date.now() / 1000) + 3600 * 5,
			state: "open",
		},
	];
	const t = await render();
	const names = (word: string) =>
		[...t.querySelectorAll("button")]
			.filter((b) => b.textContent.trim() === word)
			.map((b) => b.getAttribute("aria-label"));
	const removes = names("Remove from server");
	expect(removes.length).toBeGreaterThan(1);
	expect(new Set(removes).size).toBe(removes.length);
	for (const n of removes) expect(n).toStartWith("Remove from server: ");
	const copies = names("Copy link");
	expect(copies).toEqual(["Copy link for Invite for Studio guest", "Copy link for Invite as Operator"]);
	expect(names("Revoke")).toEqual(["Revoke Invite for Studio guest", "Revoke Invite as Operator"]);
	const role = [...t.querySelectorAll("button")].find(
		(b) => b.textContent.includes("Operator") && b.closest(".select"),
	);
	expect(role).toBeDefined();
	expect(role?.getAttribute("aria-labelledby")).toContain("-value");
});
