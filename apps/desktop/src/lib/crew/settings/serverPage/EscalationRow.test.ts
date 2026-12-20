// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../../test/tauri.ts";

// The escalation row of a crew server's Notifications (#1315) on the real row and the real kit; only hostd's answers are
// faked. What is written is what hostd would keep: `crew_policy_set` replaces the file the next `crew_policy_get` reads.
type Call = { cmd: string; args: Record<string, unknown> };
const calls: Call[] = [];
let policy: { rules: unknown[]; notify: Record<string, unknown> };
const PEOPLE = [
	{ id: "owner", name: "Matheus", role: "owner", channels: { telegram: 1, push: 0 } },
	{ id: "m-ana", name: "Ana", role: "operator", channels: { telegram: 1, push: 0 } },
	{ id: "m-vic", name: "Vic", role: "operator", channels: { telegram: 0, push: 0 } },
	{ id: "m-bo", name: "Bo", role: "operator", channels: { telegram: 0, push: 1 } },
	{ id: "m-cy", name: "Cy", role: "viewer", channels: { telegram: 1, push: 0 } },
];
let members = PEOPLE;
/** Who the caller is: the owner, or a member (`member_prefs.owner` false), who may or may not read `member_list`. */
let caller = { owner: true, canListPeople: true };
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd?: string; args?: Record<string, unknown> } = {}) => {
		if (cmd !== "host_call") return {};
		const args = a.args ?? {};
		calls.push({ cmd: a.cmd, args });
		if (a.cmd === "info") return { caps: ["crew_channels"] };
		if (a.cmd === "crew_policy_get") return structuredClone(policy);
		if (a.cmd === "crew_policy_set") {
			policy = { rules: args.rules, notify: args.notify };
			return {};
		}
		if (a.cmd === "member_prefs") return { owner: caller.owner, notify: {}, follows: [] };
		if (a.cmd === "member_list") {
			if (!caller.canListPeople)
				throw "only the owner can manage members and their devices: your role on this crew is operator";
			return { members };
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../../test/uiKit.ts");
await uiKit.useRealKit(
	"Button",
	"Button/IconButton",
	"Select",
	"Switch",
	"NumberField",
	"SortableList",
	"DropdownMenu/DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"Dialog",
	"TextField",
);

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: Row } = await import("./EscalationRow.svelte");

let done: (() => void) | undefined;
beforeEach(() => {
	policy = { rules: [{ id: "keep-me" }], notify: { window_min: 3 } };
	members = PEOPLE;
	caller = { owner: true, canListPeople: true };
});
afterEach(() => {
	done?.();
	done = undefined;
	calls.length = 0;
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
	const app = flushSync(() => mount(Row, { target, props: { hostKey: "ssh:srv" } }));
	done = () => unmount(app);
	await settle();
	return target;
}
const written = () => calls.filter((c) => c.cmd === "crew_policy_set").at(-1)?.args;
const order = (t: ParentNode) => [...t.querySelectorAll(".who")].map((e) => e.textContent.trim());
const byLabel = (t: ParentNode, sel: string, text: RegExp) =>
	[...t.querySelectorAll(sel)].find((e) => text.test(e.getAttribute("aria-label") ?? e.textContent));
async function menuMove(t: ParentNode, person: string, item: RegExp) {
	byLabel(t, "button", new RegExp(`Reorder ${person}|More actions for ${person}`, "i")).click();
	await settle();
	[...document.querySelectorAll('[role="menuitem"]')].find((e) => item.test(e.textContent)).click();
	await settle();
}

test("off: only the switch is there, and turning it on starts at the default wait with nobody in the order", async () => {
	const t = await render();
	const sw = t.querySelector('[data-setting="crew-escalation"] input');
	expect(sw.checked).toBe(false);
	expect(t.querySelector("ul")).toBeNull();
	expect(t.querySelector("input[inputmode]")).toBeNull();

	sw.click();
	await settle();

	expect(written()).toEqual({
		host: "ssh:srv",
		scope: "crew",
		rules: [{ id: "keep-me" }],
		notify: { window_min: 3, escalation: { after_min: 15, order: [] } },
	});
	expect(t.querySelector('[data-setting="crew-escalation"] input').checked).toBe(true);
	// Nobody is in the order yet: the ones who can answer are offered (not the owner, not a viewer), and the owner is last.
	expect(t.textContent).toContain("You are asked last.");
});

test("on: the order is edited from the menu, a person is added and removed, and each edit keeps the rest of the policy", async () => {
	policy.notify.escalation = { after_min: 20, order: ["m-ana", "m-vic"] };
	const t = await render();
	expect(order(t)).toEqual(["Ana", "Vic"]);

	await menuMove(t, "Ana", /Move down/);
	expect(order(t)).toEqual(["Vic", "Ana"]);
	expect(written().notify).toEqual({
		window_min: 3,
		escalation: { after_min: 20, order: ["m-vic", "m-ana"] },
	});
	expect(written().rules).toEqual([{ id: "keep-me" }]);

	// Add Bo (Cy is a viewer and the owner is always last: neither is offered).
	const select = t.querySelector(".add button");
	select.click();
	await settle();
	const offered = [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent.trim());
	expect(offered).toEqual(["Bo"]);
	document.querySelector('[role="option"]').click();
	await settle();
	expect(order(t)).toEqual(["Vic", "Ana", "Bo"]);
	expect(written().notify.escalation.order).toEqual(["m-vic", "m-ana", "m-bo"]);

	byLabel(t, "button", /Remove Vic from the order/).click();
	await settle();
	expect(order(t)).toEqual(["Ana", "Bo"]);
	expect(written().notify.escalation).toEqual({ after_min: 20, order: ["m-ana", "m-bo"] });
});

test("the wait is a number of minutes: one step more is written, the order stays", async () => {
	policy.notify.escalation = { after_min: 20, order: ["m-ana"] };
	const t = await render();
	byLabel(t, "button", /increase/i).click();
	await settle();
	expect(written().notify.escalation).toEqual({ after_min: 21, order: ["m-ana"] });
});

test("a member with no Telegram chat and no phone is shown as skipped; one with either is not", async () => {
	policy.notify.escalation = { after_min: 15, order: ["m-ana", "m-vic", "m-bo"] };
	const t = await render();
	const rows = [...t.querySelectorAll("li")].map(
		(li) => li.querySelector(".who").textContent.trim() + (li.querySelector(".skipped") ? " (skipped)" : ""),
	);
	expect(rows).toEqual(["Ana", "Vic (skipped)", "Bo"]);
	expect(t.querySelector(".skipped").textContent).toBe("Skipped: no channel linked");
});

test("turning it off takes escalation out of the policy and leaves the rest", async () => {
	policy.notify.escalation = { after_min: 15, order: ["m-ana"] };
	const t = await render();
	t.querySelector('[data-setting="crew-escalation"] input').click();
	await settle();
	expect(written()).toEqual({
		host: "ssh:srv",
		scope: "crew",
		rules: [{ id: "keep-me" }],
		notify: { window_min: 3 },
	});
	expect(t.querySelector("ul")).toBeNull();
});

test("a server with nobody who can answer says so instead of offering an empty list", async () => {
	members = [PEOPLE[0], PEOPLE[4]];
	policy.notify.escalation = { after_min: 15, order: [] };
	const t = await render();
	expect(t.textContent).toContain("No operator to add yet.");
	expect(t.querySelector(".add")).toBeNull();
});

test("a member sees the wait and cannot change it; a server that hides the people says the order is the owner's, with no error", async () => {
	caller = { owner: false, canListPeople: false };
	policy.notify.escalation = { after_min: 20, order: ["m-ana", "m-vic"] };
	const t = await render();
	expect(t.textContent).not.toContain("Couldn't read");
	expect(t.querySelector('[data-setting="crew-escalation"] input').checked).toBe(true);
	expect(t.querySelector('[data-setting="crew-escalation"] input').disabled).toBe(true);
	expect(t.querySelector(".ca-nf__input").value).toBe("20");
	expect(t.querySelector(".ca-nf__input").disabled).toBe(true);
	expect(t.querySelector(".add")).toBeNull();
	expect(t.querySelector("ul")).toBeNull();
	expect(t.textContent).toContain("The owner changes this. Who is asked first is theirs to see.");
	expect(calls.some((c) => c.cmd === "crew_policy_set")).toBe(false);
});

test("a member of a server that lets members read the people sees the order by name, with no way to edit it", async () => {
	caller = { owner: false, canListPeople: true };
	policy.notify.escalation = { after_min: 15, order: ["m-ana", "m-vic", "m-bo"] };
	const t = await render();
	expect(order(t)).toEqual(["Ana", "Vic", "Bo"]);
	expect(t.querySelector(".skipped").textContent).toBe("Skipped: no channel linked");
	expect(t.querySelector(".add")).toBeNull();
	expect(byLabel(t, "button", /Remove|Reorder|More actions/i)).toBeUndefined();
	expect(t.textContent).toContain("The owner changes this.");
	expect(t.textContent).not.toContain("Who is asked first is theirs to see.");
});

test("a member of a server with no escalation sees that cards go to everyone who can answer", async () => {
	caller = { owner: false, canListPeople: false };
	const t = await render();
	expect(t.querySelector('[data-setting="crew-escalation"] input').checked).toBe(false);
	expect(t.querySelector('[data-setting="crew-escalation"] input').disabled).toBe(true);
	expect(t.querySelector(".ca-nf__input")).toBeNull();
});
