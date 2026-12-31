// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// What a person reads when an invite link opens: the real sheet with the kit's real Dialog, the real store, only the
// Tauri boundary faked with the shapes the shell serializes (`DialError {kind, detail, args}`, `invites::preview`).
const NODE = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
const LINK = `atlas://crew/join?node=${NODE}&invite=ABCDEFGHJKMNPQRS&v=1`;
const preview = (owner, invited_by) => ({
	id: "i-1",
	role: "operator",
	name: "Luan",
	note: null,
	expires_at: 1_900_000_000,
	server: { name: "Ship", node_id: NODE },
	owner,
	invited_by,
	can: ["see", "task", "answer", "mode"],
	cannot: [
		"rails",
		"policy",
		"budgets",
		"secrets",
		"bypass",
		"settings",
		"crew",
		"members",
		"merge",
		"computer",
	],
	crewmates: [],
});
let outcome: () => unknown;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) => {
		if (cmd === "crew_invite_preview") return outcome();
		if (cmd === "crew_servers_list") return [];
		return undefined;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Dialog", "Button", "TextField", "Skeleton", "Alert");

const { flushSync, mount, unmount } = await import("svelte");
const { default: JoinSheet } = await import("./JoinSheet.svelte");
const { joinSheet } = await import("./joinSheetState.svelte.ts");
const { until } = await import("../../../../test/until.ts");
const { inLocale } = await import("../../../../test/locale.ts");

let done: (() => void) | undefined;
beforeEach(() => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(JoinSheet, { target, props: {} }));
	done = () => (unmount(app), target.remove());
});
afterEach(() => {
	joinSheet.close();
	flushSync();
	done?.();
});

const sheet = () => document.querySelector("dialog");
const refuse = (kind, args = { server: "Ship", owner: "Matheus" }) => {
	outcome = () => {
		throw { kind, detail: "x", args };
	};
};
async function open(step: string) {
	joinSheet.show(LINK);
	await until(() => joinSheet.step === step);
	flushSync();
	return sheet();
}
const count = (text: string, word: string) => text.toLowerCase().split(word.toLowerCase()).length - 1;

// Incident: the title said "This invite was revoked" and the body said "This invite was revoked. Ask the owner for a new
// one." under it, with the clock of an expired invite and ~120 px of empty body.
test.each([
	["invite_revoked", "revoked", "Ask Matheus for a new invite."],
	["invite_expired", "expired", "Ask Matheus for a new invite."],
	["invite_used", "used", "Ask Matheus for a new invite."],
	["invite_locked", "locked", "Ask Matheus for a new invite."],
])("an ended invite (%s) says what happened once and then what to do", async (kind, word, ask) => {
	refuse(kind);
	const d = await open("ended");
	const title = d.querySelector("h2, [role=heading], header")?.textContent ?? "";
	const body = d.querySelector('[data-testid="join-sheet"]').textContent.trim();
	expect(title).toContain(word);
	expect(body).toBe(ask);
	expect(count(body, word)).toBe(0);
	expect(count(d.textContent, "this invite")).toBeLessThanOrEqual(1 + 0);
});

test("each way an invite ends has its own icon", async () => {
	const icons = new Set<string>();
	for (const kind of ["invite_revoked", "invite_expired", "invite_used", "invite_locked"]) {
		refuse(kind);
		const d = await open("ended");
		icons.add(
			d
				.querySelector('[data-testid="join-sheet"] svg')
				.getAttribute("class")
				.replace(/\blucide\b|\blucide-icon\b/g, "")
				.trim(),
		);
		joinSheet.close();
		flushSync();
	}
	expect(icons.size).toBe(4);
});

test("an owner who gave no name is asked as the owner of the server, never by a placeholder name", async () => {
	refuse("invite_revoked", { server: "Ship" });
	expect((await open("ended")).querySelector('[data-testid="join-sheet"]').textContent).toContain(
		"Ask the owner of Ship for a new invite.",
	);
	joinSheet.close();
	flushSync();
	refuse("invite_used", {});
	expect((await open("ended")).querySelector('[data-testid="join-sheet"]').textContent).toContain(
		"Ask the owner for a new invite.",
	);
});

test("an invite from an owner with no display name says the owner of the server, not a person called Owner", async () => {
	outcome = () => preview({ name: "Owner", named: false }, { id: "owner", name: "Owner" });
	const d = await open("ready");
	expect(d.textContent).toContain("The owner of Ship invited you as operator");
	expect(d.textContent).not.toMatch(/Owner invited/);
});

test("an invite to a project names it before joining, and says that nothing else of the server shows", async () => {
	outcome = () => ({
		...preview({ name: "Owner", named: false }, { id: "owner", name: "Owner" }),
		projects: [{ group: "g1", name: "AC", role: "operator" }],
	});
	const d = await open("ready");
	expect(d.textContent).toContain("Join AC on Ship");
	expect(d.textContent).toContain("You see only AC here");
	expect(d.textContent).not.toContain("audit");
});

test("a named owner, or another member who made the invite, is named", async () => {
	outcome = () => preview({ name: "Matheus", named: true }, { id: "owner", name: "Owner" });
	expect((await open("ready")).textContent).toContain("Matheus invited you as operator");
	joinSheet.close();
	flushSync();
	outcome = () => preview({ name: "Owner", named: false }, { id: "m-2", name: "Ana" });
	expect((await open("ready")).textContent).toContain("Ana invited you as operator");
});

test("what the role cannot do is a few short plain lines, in English and in Portuguese", async () => {
	outcome = () => preview({ name: "Matheus", named: true }, { id: "owner", name: "Owner" });
	const d = await open("ready");
	const lines = [...d.querySelectorAll('[data-testid="join-role-lines"] p')].map((p) => p.textContent);
	expect(lines).toHaveLength(2);
	expect(lines[1]).toBe(
		"You cannot change what crewmates may do on their own, manage secrets and budgets, or manage the server, its crewmates and its members.",
	);
	expect(d.textContent).not.toMatch(/\brail\b|Bypass|Co-authored/);
	await inLocale("pt-BR", async () => {
		flushSync();
		expect(d.textContent).not.toMatch(/\brail\b|Bypass|Co-authored/);
		expect(d.querySelector('[data-testid="join-role-lines"]').textContent).toContain(
			"Você não pode mudar o que",
		);
	});
});
