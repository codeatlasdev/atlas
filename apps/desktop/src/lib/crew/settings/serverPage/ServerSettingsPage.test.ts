// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { dirname, join } from "node:path";
import { loadStyles, scrollsWithin } from "../../../../../test/motion.ts";
import { realKitPath } from "../../../../../test/uiKit.ts";
import { tauriMock } from "../../../../../test/tauri.ts";
import plan from "../../../../../../../testdata/crew/crew_plan_usage.json" with { type: "json" };
import { inLocale } from "../../../../../test/locale.ts";
import people from "../../../../../../../testdata/crew/member_list_people.json" with { type: "json" };
import byProject from "../../../../../../../testdata/crew/member_list_projects.json" with { type: "json" };

// A crew server's settings page (#1318) on the real page, the real sections and the real kit, with two servers. Only
// the IPC is a fake: it answers each `host_call` for the server it was addressed to, so a row that read or wrote
// another server's values would show them.
type Call = { cmd: string; host?: string; args: Record<string, unknown> };
const calls: Call[] = [];
/** How long a server takes to answer `info` (an ssh round trip), for the test of a row that loads after the page opened. */
let infoDelay = 0;
// What `member_list` answers: nothing readable (an older server) until a test says who is asking.
let memberList: unknown = {};
const A = "ssh:atlas-crew@north";
const B = "ssh:atlas-crew@south";
const POLICY = {
	[A]: { default_approval: "edits", allow_bypass: true, allow_full_bypass: true },
	[B]: { default_approval: "ask", allow_bypass: false },
};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd?: string; args?: Record<string, unknown> } = {}) => {
		if (cmd === "system_info") return { app: { version: "1.5.0-alpha.28" }, cli: {} };
		if (cmd !== "host_call") return {};
		const args = a.args ?? {};
		const host = args.host as string | undefined;
		calls.push({ cmd: a.cmd, host, args });
		if (a.cmd === "info") {
			if (infoDelay) await new Promise((r) => setTimeout(r, infoDelay));
		}
		if (a.cmd === "info") return { version: host === A ? "1.5.0-alpha.28" : "1.5.0-alpha.27", caps: [] };
		if (a.cmd === "member_list") return memberList;
		if (a.cmd === "member_prefs") return { owner: false, notify: {}, follows: [] };
		if (a.cmd === "crew_settings_get") return { ...POLICY[host], short_replies: false };
		// The reply of a save is the whole policy.
		if (a.cmd === "crew_settings_set") return { ...POLICY[host], ...args };
		// Whether Atlas's hooks are installed: not whether an engine is signed in.
		if (a.cmd === "agent_integrations")
			return { agents: [{ id: "claude", label: "Claude Code", state: "missing" }] };
		if (a.cmd === "crew_engine_status")
			return {
				engines: [
					{ engine: host === A ? "claude" : "codex", state: "signed_in" },
					{ engine: "omp", state: "needs_signin" },
					{ engine: "opencode", state: "not_installed" },
				],
				isolated: false,
			};
		if (a.cmd === "crew_plan_usage") return structuredClone(plan);
		if (a.cmd === "crewmate_tasks") {
			const where = host === A ? "north" : "south";
			return {
				tasks: [
					{
						id: "t-run",
						ts: Date.now() / 1000 - 330,
						source: "desktop",
						prompt: `Fix the ${where} cart`,
						state: "running",
					},
				],
			};
		}
		if (a.cmd === "crew_telegram_status") return { configured: host === A, chats: host === A ? 1 : 0 };
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
const uiKit = await import("../../../../../test/uiKit.ts");
await uiKit.useRealKit(
	"AppSettings",
	"Alert",
	"Button",
	"Dialog",
	"EmptyState",
	"Select",
	"Spinner",
	"Switch",
	"Checkbox",
	"TextField",
	"Collapsible",
	"Tooltip",
	"DropdownMenu",
);
const kit = await import("@codeatlasdev/ui");
const toasts: string[] = [];
kit.toast.error = (m: string) => toasts.push(m);

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: Page } = await import("./ServerSettingsPage.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { forgetRoles } = await import("#lib/crew/people/people.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { updates } = await import("#lib/stores/updates.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");

const server = (key: string, name: string, over = {}) => ({
	key,
	name,
	ok: true,
	conn: "ok",
	crewmates: [],
	policy: POLICY[key],
	...over,
});
let done: (() => void) | undefined;
beforeEach(() => {
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true, conn: "ok" },
		server(A, "atlas-crew@north", { admin: { target: "ubuntu@north" } }),
		server(B, "atlas-crew@south"),
	];
	crew.selected = null;
	updates.info = { app: { version: "1.5.0-alpha.28" }, cli: {} };
});
afterEach(() => {
	forgetRoles();
	// A read of a server that failed schedules its own retry on the store: it must not outlive the file.
	crew.dispose();
	memberList = {};
	done?.();
	done = undefined;
	crewNav.closePanel();
	calls.length = 0;
	infoDelay = 0;
	toasts.length = 0;
	ask.current = null;
	document.body.innerHTML = "";
});

const settle = async () => {
	for (let i = 0; i < 8; i++) await tick();
	flushSync();
	await new Promise((r) => setTimeout(r, 20));
	flushSync();
};
/** Mounts the page without waiting for it. */
function open(opts: { hostKey?: string; section?: string; item?: string } = {}) {
	crewNav.openSettings({ hostKey: opts.hostKey ?? A, section: opts.section, item: opts.item });
	const target = document.createElement("div");
	document.body.append(target);
	// The page reads the panel the workspace holds: switching server is `openSettings` again.
	const app = flushSync(() =>
		mount(Page, {
			target,
			props: {
				get panel() {
					return crewNav.panel;
				},
			},
		}),
	);
	done = () => unmount(app);
	return target;
}
async function render(opts: Parameters<typeof open>[0] = {}) {
	const target = open(opts);
	await settle();
	return target;
}
async function pick(root: ParentNode, trigger: Element, option: string) {
	trigger.click();
	await settle();
	const item = [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim() === option);
	expect(item, `no option ${option}`).toBeDefined();
	item.click();
	await settle();
}
const rows = (t: ParentNode) => [...t.querySelectorAll("[data-setting]")].map((r) => r.dataset.setting);
/** The header's Pause or Resume: what it says, whether it is off, and what its tooltip reads. */
const pauseButton = (t: ParentNode) =>
	t.querySelector('[data-setting="crew-paused"] button') as HTMLButtonElement;
const pauseTip = (t: ParentNode) =>
	t.querySelector(`#${CSS.escape(pauseButton(t).getAttribute("aria-describedby")!)}`)!.textContent;
const nav = (t: ParentNode) => [...t.querySelectorAll('[role="tab"]')].map((b) => b.textContent.trim());

test("the page is one server: its name is the one title, and the nav has the sections of the registry in order", async () => {
	const t = await render();
	expect(t.querySelectorAll("h1")).toHaveLength(1);
	expect(t.querySelector("h1").textContent.trim()).toBe("north");
	expect(nav(t)).toEqual([
		"Overview",
		"People",
		"Permissions",
		"Agents and models",
		"Integrations",
		"Notifications and digests",
		"Resources",
		"Voice",
		"Knowledge and audit",
		"Devices",
	]);
	// Overview's rows, each with its stable id.
	expect(rows(t)).toEqual(expect.arrayContaining(["crew-server-version", "crew-paused", "crew-remove"]));
	expect(t.querySelector("h2").textContent.trim()).toBe("Overview");
});

// Somebody who is here for one project of the server is refused everything about the whole of it, reading included: a section
// that could only say so is not one of theirs, wherever a link leads.
test("somebody of one project has their own sections, and their quiet hours are theirs to change", async () => {
	memberList = byProject.as_person;
	const t = await render({ section: "agents" });
	expect(nav(t)).toEqual(["Overview", "People", "Notifications and digests"]);
	expect(t.querySelector("h2").textContent.trim()).toBe("Overview");
	const mark = calls.length;
	crewNav.openSettings({ hostKey: A, section: "notifications" });
	await settle();
	expect(rows(t.querySelector(".pane"))).toEqual(["crew-quiet-hours"]);
	expect(t.querySelector("fieldset:disabled")).toBeNull();
	expect(t.querySelector(".pane").textContent).not.toContain("Only the owner");
	expect(calls.slice(mark).map((c) => c.cmd)).toEqual(["member_prefs"]);
});

test("the switcher moves to the other server and nothing of the first is left or asked again", async () => {
	const t = await render({ section: "permissions" });
	// Alpha's own values: its mode, its switches.
	expect(t.textContent).toContain("Edits without asking");
	const [bypass] = [...t.querySelectorAll('[data-setting="crew-allow-bypass"] input')];
	expect(bypass.checked).toBe(true);

	const mark = calls.length;
	await pick(t, t.querySelector(".switcher button"), "south");

	expect(t.querySelector("h1").textContent.trim()).toBe("south");
	expect(t.textContent).not.toContain("north");
	expect(t.textContent).not.toContain("Edits without asking");
	expect(t.querySelector('[data-setting="crew-allow-bypass"] input').checked).toBe(false);
	// The section stays; what is read after the switch is read from beta only.
	expect(t.querySelector("h2").textContent.trim()).toBe("Permissions");
	const after = calls.slice(mark);
	expect(after.length).toBeGreaterThan(0);
	expect(after.filter((c) => c.host !== B).map((c) => `${c.cmd}@${c.host}`)).toEqual([]);
});

test("the switcher is there only when there is more than one server", async () => {
	crew.servers = [crew.servers[0], server(A, "atlas-crew@north")];
	const t = await render();
	expect(t.querySelector(".switcher")).toBeNull();
});

// North is an old server (it answers `allow_full_bypass`): its own `bypass` still asks.
test("choosing Bypass as the default asks nothing, and an old server is told `full` and has its two switches as one", async () => {
	const t = await render({ section: "permissions" });
	t.querySelector('[data-setting="crew-default-mode"] .ca-sel button').click();
	await settle();
	[...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim() === "Bypass").click();
	await settle();
	expect(ask.current).toBeNull();
	t.querySelector('[data-setting="crew-allow-bypass"] input').click();
	await settle();

	const saved = calls.filter((c) => c.cmd === "crew_settings_set").map((c) => c.args);
	expect(saved[0]).toMatchObject({ default_approval: "full" });
	expect(saved[1]).toMatchObject({ allow_bypass: false, allow_full_bypass: false });
});

test("a server that does not answer says why, keeps the last values off, and still lets the person remove it", async () => {
	const t = await render({ section: "permissions" });
	expect(t.querySelector("fieldset.frozen").disabled).toBe(false);
	// It drops while the page is open: what was read stays, turned off.
	const i = crew.servers.findIndex((h) => h.key === A);
	crew.servers[i] = { ...crew.servers[i], ok: false, conn: "unreachable", error: "ssh: connect timed out" };
	await settle();
	expect(t.querySelector('[role="alert"]').textContent).toContain("north is not answering");
	expect(t.querySelector('[role="alert"]').textContent).toContain("ssh: connect timed out");
	expect(t.querySelector("fieldset.frozen").disabled).toBe(true);
	expect(t.querySelector('[data-setting="crew-allow-bypass"] input').checked).toBe(true);

	// A section never read has nothing to show, and says so instead of inventing values.
	crewNav.openSettings({ hostKey: A, section: "integrations" });
	await settle();
	expect(t.textContent).toContain("Not read yet");
	expect(t.querySelector("fieldset.frozen")).toBeNull();

	// Remove is not behind the frozen rows.
	crewNav.openSettings({ hostKey: A, section: "overview" });
	await settle();
	const remove = t.querySelector('[data-setting="crew-remove"] button');
	expect(remove.closest("fieldset")).toBeNull();
	expect(remove.disabled).toBe(false);
});

test("a server that comes back after dropping reads its values again", async () => {
	const t = await render({ section: "permissions" });
	const i = crew.servers.findIndex((h) => h.key === A);
	crew.servers[i] = { ...crew.servers[i], ok: false, conn: "unreachable", error: "down" };
	await settle();
	const mark = calls.length;
	crew.servers[i] = { ...crew.servers[i], ok: true, conn: "ok", error: undefined };
	await settle();
	expect(t.querySelector("fieldset.frozen").disabled).toBe(false);
	expect(calls.slice(mark).some((c) => c.cmd === "crew_settings_get" && c.host === A)).toBe(true);
});

test("a server removed while its page is open leaves a way back, not a page of another server", async () => {
	const t = await render();
	crew.servers = crew.servers.filter((h) => h.key !== A);
	await settle();
	expect(t.querySelector("h1")).toBeNull();
	expect(t.textContent).toContain("This crew server is not in your list");
});

test("a deep link to a row opens its section and flashes the row once", async () => {
	const target = await render({ hostKey: B, section: "permissions", item: "crew-allow-bypass" });
	await new Promise((r) => setTimeout(r, 40));
	const row = target.querySelector('[data-setting="crew-allow-bypass"]');
	expect(row).not.toBeNull();
	expect(row.classList.contains("flash")).toBe(true);
	expect(crewNav.panel.item).toBeUndefined();
});

// Regression (1.5.0-alpha.31): a search hit on a row whose card reads the server first (digest, organization memory,
// budgets) flashed the "loading" row, which the loaded row then replaced: the person arrived and saw nothing marked.
test("a deep link to a row that is still loading flashes the row that replaces it", async () => {
	infoDelay = 400;
	const target = open({ section: "notifications", item: "crew-digest" });
	const first = () => target.querySelector('[data-setting="crew-digest"]');
	// The row is on screen from the first frame, as the "loading" one.
	for (let i = 0; i < 10 && !first(); i++) await tick();
	const loading = first();
	expect(loading).not.toBeNull();
	// The server answers later than the page opened: the loaded row is another element.
	await new Promise((r) => setTimeout(r, 700));
	await settle();
	const loaded = first();
	expect(loaded).not.toBe(loading);
	expect(loaded.classList.contains("flash")).toBe(true);
});

test("the header's pause acts on this server only and says what it does; a paused server offers Resume", async () => {
	const t = await render({ hostKey: B });
	expect(pauseButton(t).textContent.trim()).toBe("Pause this server");
	expect(pauseTip(t)).toContain("on this server");
	pauseButton(t).click();
	await settle();
	expect(calls.filter((c) => c.cmd === "crew_pause").map((c) => c.host)).toEqual([B]);

	const i = crew.servers.findIndex((h) => h.key === B);
	crew.servers[i] = { ...crew.servers[i], ok: true, conn: "ok", paused: true };
	await settle();
	expect(pauseButton(t).textContent.trim()).toBe("Resume this server");
	pauseButton(t).click();
	await settle();
	expect(calls.filter((c) => c.cmd === "crew_resume").map((c) => c.host)).toEqual([B]);
});

test("a search for pause lands on the header's button", async () => {
	const t = await render({ item: "crew-paused" });
	await new Promise((r) => setTimeout(r, 40));
	expect(t.querySelector('[data-setting="crew-paused"]').classList.contains("flash")).toBe(true);
	expect(crewNav.panel.item).toBeUndefined();
});

test("an Operator sees every owner-only control, off, each saying who can change it; the pages of the owner are not hidden", async () => {
	memberList = people.as_member;
	for (const section of ["permissions", "agents", "integrations", "notifications", "resources", "voice"]) {
		const t = await render({ section });
		const fieldset = t.querySelector("fieldset.frozen:disabled");
		expect(fieldset, section).not.toBeNull();
		// Their own quiet hours are the one thing of these sections that is theirs.
		expect(t.querySelector('[data-setting="crew-quiet-hours"]:is(fieldset:disabled *)')).toBeNull();
		// Not hidden: the rows are there, and every one says it (the reason sits under its own text).
		const settingRows = [...fieldset.querySelectorAll(".row")];
		expect(settingRows.length, section).toBeGreaterThan(0);
		for (const row of settingRows.filter((r) => r.querySelector(".label")?.textContent.trim())) {
			expect(row.textContent, `${section}: ${row.textContent}`).toContain(
				"Only the owner of north can change this.",
			);
		}
		done?.();
		done = undefined;
		document.body.innerHTML = "";
	}
});

test("the same Permissions page for the owner has its controls on and no reason", async () => {
	memberList = people.as_owner;
	const t = await render({ section: "permissions" });
	expect(t.querySelector("fieldset.frozen").disabled).toBe(false);
	expect(t.textContent).not.toContain("Only the owner of north");
});

test("an Operator's Overview keeps Remove from this computer, and Devices points at People for their own devices", async () => {
	memberList = people.as_member;
	let t = await render();
	expect(pauseButton(t).disabled).toBe(true);
	expect(pauseTip(t)).toBe("Only the owner of north can change this.");
	expect(t.querySelector('[data-setting="crew-remove"] button').disabled).toBe(false);
	done?.();
	document.body.innerHTML = "";
	t = await render({ section: "devices" });
	expect(calls.some((c) => c.cmd === "mobile_devices")).toBe(false);
	expect(t.textContent).toContain("Only the owner of north can change this.");
	[...t.querySelectorAll("button")].find((b) => b.textContent.trim() === "Open People").click();
	await settle();
	expect(crewNav.panel.section).toBe("people");
});

test("an Operator reads the audit and previews a change: only what the organization remembers is off", async () => {
	memberList = people.as_member;
	const t = await render({ section: "knowledge" });
	const sets = [...t.querySelectorAll("fieldset.frozen")];
	// What the organization remembers is the one fieldset turned off (for the owner's reason); the audit and the preview are outside it.
	expect(sets.filter((f) => f.disabled)).toHaveLength(1);
	expect(sets.filter((f) => !f.disabled).length).toBeGreaterThanOrEqual(1);
	const audit = t.querySelector('[data-setting="crew-audit"]');
	expect(audit.closest("fieldset.frozen").disabled).toBe(false);
});

// A server this computer joined with a code (transport iroh): no ssh, a device with scopes the owner chose.
const NODE = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
const IROH = `iroh:${NODE}`;

test("a joined server is in the switcher; its ssh-only rows say they are the owner's, and Pause says what the device lacks", async () => {
	crew.servers = [
		...crew.servers,
		server(IROH, "Ship", { device: { scopes: ["read"], name: "Atlas Desktop", kind: "desktop" } }),
	];
	const t = await render({ hostKey: IROH });
	expect(t.querySelector("h1").textContent.trim()).toBe("Ship");
	// The switcher lists it next to the ssh servers.
	t.querySelector(".switcher button").click();
	await settle();
	expect([...document.querySelectorAll('[role="option"]')].map((o) => o.textContent.trim())).toEqual([
		"north",
		"south",
		"Ship",
	]);
	document.body.click();

	// Overview: the version row is the owner's (no Update button), Pause is off with the missing permission as the reason.
	const version = t.querySelector('[data-setting="crew-server-version"]');
	expect(version.textContent).toContain("owner");
	expect(version.textContent).toContain("Ship");
	expect(version.querySelector("button")).toBeNull();
	expect(pauseButton(t).disabled).toBe(true);
	expect(pauseTip(t)).toContain("making changes");

	// Resources and Devices: browsers, toolchains and pairing are over ssh or the owner's.
	crewNav.openSettings({ hostKey: IROH, section: "resources" });
	await settle();
	expect(t.querySelector('[data-setting="crew-browsers"]').textContent).toContain("owner");
	expect(t.querySelector('[data-setting="crew-toolchain"]')).toBeNull();
	crewNav.openSettings({ hostKey: IROH, section: "devices" });
	await settle();
	expect(t.querySelector('[data-setting="crew-devices"]').textContent).toContain("owner");
	expect(t.querySelector('[data-setting="crew-devices-actions"]')).toBeNull();
	// Nothing was asked of the server over ssh-only commands.
	expect(calls.some((c) => c.cmd === "mobile_devices" || c.cmd === "crew_server_update")).toBe(false);
});

test("a joined server whose device may act can pause", async () => {
	crew.servers = [...crew.servers, server(IROH, "Ship", { device: { scopes: ["read", "act"] } })];
	const t = await render({ hostKey: IROH });
	expect(pauseButton(t).disabled).toBe(false);
});

// #1267: the group was written, imported and never drawn: the page is where it has to be.
test("Agents and models has the server's plan usage and the hold rule", async () => {
	const t = await render({ section: "agents" });
	await settle();
	expect(t.querySelector('[data-setting="crew-plan-hold"]')).not.toBeNull();
	expect(calls.some((c) => c.cmd === "crew_plan_usage" && c.host === A)).toBe(true);
});

// The list read the hooks' setup state, so every engine said "not signed in" beside accounts that were signed in.
test("the Engines list says what each installed engine's own sign-in check says", async () => {
	const t = await render({ section: "agents" });
	await settle();
	const row = t.querySelector('[data-setting="crew-engines"]').textContent;
	expect(row).toContain("Claude Code: signed in");
	expect(row).toContain("omp: not signed in");
	expect(row).not.toContain("OpenCode");
});

// #1267: everyone on the server reads the plan (`crew_plan_usage` needs See); only the hold rule is the owner's.
test("an Operator reads the plan and can read it again; only Hold automations is off and says why", async () => {
	memberList = people.as_member;
	const t = await render({ section: "agents" });
	await settle();
	const rows = [...t.querySelectorAll('[data-setting^="crew-plan-"]')];
	const reasons = rows
		.filter((r) => r.textContent.includes("Only the owner of north"))
		.map((r) => r.dataset.setting);
	expect(reasons).toEqual(["crew-plan-hold"]);
	const off = (b) => b.disabled || b.closest("fieldset")?.disabled || b.closest("[data-disabled]") !== null;
	expect([...t.querySelectorAll('[data-setting="crew-plan-hold"] button')].every(off)).toBe(true);
	const readNow = t.querySelector('[data-setting="crew-plan-refresh"] button');
	expect(off(readNow)).toBe(false);
	calls.length = 0;
	readNow.click();
	await settle();
	expect(calls.filter((c) => c.cmd === "crew_plan_usage").map((c) => c.args.refresh)).toContain(true);
});

// The registry copied each page's name when it was built, so the left nav kept the language the app started in.
test("the left nav follows the language while the page is open", async () => {
	const t = await render({ section: "agents" });
	const nav = () => [...t.querySelectorAll('[role="tab"]')].map((b) => b.textContent.trim());
	expect(nav()).toContain("Overview");
	await inLocale("pt-BR", async () => {
		await settle();
		expect(nav()).toContain("Visão geral");
		expect(nav()).toContain("Agentes e modelos");
		expect(t.querySelector("h2, h1")?.textContent).not.toContain("Agents and models");
	});
});

// The same registry names the pages of the main Settings dialog.
test("every Settings page is named in the language shown", async () => {
	const { REGISTRY } = await import("#lib/settings/registry.ts");
	const { PAGE_TEXT } = await import("#lib/settings/registryText.ts");
	await inLocale("pt-BR", () => {
		for (const c of REGISTRY)
			for (const p of c.pages)
				if (p.id) {
					expect(p.label).toBe(PAGE_TEXT[`${c.id}/${p.id}`].label());
					expect(p.description).toBe(PAGE_TEXT[`${c.id}/${p.id}`].description());
				}
	});
});

// Regression #1525: no section scrolled. The kit's embedded settings leave scrolling to the page, and this page is a
// fixed-height column: what was below the window could not be reached.
test("the content of a section scrolls by itself, with the nav outside of what scrolls", async () => {
	const src = (p: string) => new URL(p, import.meta.url).pathname;
	const unload = await loadStyles([src("./ServerPageBody.svelte")]);
	const kitCss = join(dirname(realKitPath("AppSettings")), "app-settings.css");
	try {
		const t = await render({ section: "permissions" });
		const page = t.querySelector(".server-page")!;
		expect(await scrollsWithin(t.querySelector(".pane [data-setting]")!, page, kitCss)).toBe(true);
		expect(await scrollsWithin(t.querySelector('[role="tab"]')!, page, kitCss)).toBe(false);
	} finally {
		unload();
	}
});

const mate = (id: string, name: string, over = {}) => ({
	id,
	name,
	role: "Review",
	agent: "omp",
	approval: "ask",
	state: "idle",
	status: "active",
	queued: 0,
	...over,
});
const working = { state: "working", running_task: { id: "t-run" } };
const question = (who: string, name: string) => ({
	readAt: Date.now(),
	entries: [
		{
			id: `q-${who}`,
			kind: "question",
			crewmateId: who,
			crewmateName: name,
			taskId: "t-ask",
			since: Date.now(),
			ageS: 30,
			answer: { via: "crewmate_answer", input: "text" },
		},
	],
});

test("Overview says what waits, who works on what, who lives there and what is connected; a press opens it", async () => {
	crew.servers[1] = { ...crew.servers[1], crewmates: [mate("c1", "Nami", working), mate("c2", "Zoro")] };
	crew.attention = { [A]: question("c2", "Zoro") };
	const t = await render();
	expect(t.querySelector('li[data-kind="question"]').textContent).toContain("Zoro");
	const work = [...t.querySelectorAll(".work")];
	expect(work).toHaveLength(1);
	expect(work[0].textContent).toContain("Fix the north cart");
	expect(work[0].textContent).toContain("for 5m");
	expect([...t.querySelectorAll(".mate .name")].map((n) => n.textContent)).toEqual(["Nami", "Zoro"]);
	expect(t.querySelector('[data-link="crew-telegram"]').textContent).toContain("Connected");
	expect(t.querySelector('[data-link="crew-agui"]').textContent).toContain("Not connected");
	t.querySelector('[data-link="crew-telegram"]').click();
	expect(crewNav.panel.section).toBe("integrations");
});

test("switching server changes who waits, who works, the task and the integrations", async () => {
	crew.servers[1] = { ...crew.servers[1], crewmates: [mate("c1", "Nami", working)] };
	crew.servers[2] = { ...crew.servers[2], crewmates: [mate("c1", "Robin", working)] };
	crew.attention = { [A]: question("c1", "Nami") };
	const t = await render();
	expect(t.textContent).toContain("Fix the north cart");
	crewNav.openSettings({ hostKey: B });
	await settle();
	await settle();
	expect(t.querySelector('li[data-kind="question"]')).toBeNull();
	expect(t.querySelector(".work").textContent).toContain("Fix the south cart");
	expect(t.textContent).not.toContain("north cart");
	expect([...t.querySelectorAll(".mate .name")].map((n) => n.textContent)).toEqual(["Robin"]);
	expect(t.querySelector('[data-link="crew-telegram"]').textContent).toContain("Not connected");
});

test("a server that does not answer says so once, at the top, and keeps the crewmates it read", async () => {
	crew.servers[1] = { ...crew.servers[1], ok: false, conn: "unreachable", crewmates: [mate("c1", "Nami")] };
	const t = await render();
	expect(t.querySelectorAll('[data-testid="crew-server"]')).toHaveLength(1);
	expect(t.querySelector('[data-testid="crew-server"]').dataset.state).toBe("offline");
	expect(t.querySelector(".mate .name").textContent).toBe("Nami");
	expect(t.querySelector(".mate .meta").textContent).not.toContain("Offline");
	expect(pauseButton(t).disabled).toBe(true);
	expect(pauseTip(t)).toBe("north is not answering");
});

test("a server being updated says so on top, with what was last read under it", async () => {
	crew.servers[1] = {
		...crew.servers[1],
		ok: false,
		conn: "updating",
		crewmates: [mate("c1", "Nami", working)],
	};
	const t = await render();
	const top = t.querySelector('[data-testid="crew-server"]');
	expect(top.dataset.state).toBe("updating");
	expect(t.querySelector(".head").textContent).toContain("Updating");
	expect(
		top.compareDocumentPosition(t.querySelector(".work")) & Node.DOCUMENT_POSITION_FOLLOWING,
	).toBeTruthy();
	expect(t.querySelector(".mate .name").textContent).toBe("Nami");
	expect(pauseTip(t)).toBe("Updating north");
});
