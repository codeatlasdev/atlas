// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import fixture from "../../../__fixtures__/knowledge_list.json" with { type: "json" };

// The organization-memory card of a crew server's settings (#699) against the real `KnowledgeCard` and `CrewKnowledge`;
// only the Tauri boundary is scripted, answering with the `knowledge_list` hostd's serializer wrote. What a person sees:
// what waits for them first, who wrote each record, the mark on what a stranger's text led to, and one tap to decide.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let caps = ["crew", "crew_knowledge"];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: Record<string, unknown>) => {
		if (cmd !== "host_call") return null;
		calls.push({ cmd: args.cmd, args: args.args });
		if (args.cmd === "info") return { caps };
		if (args.cmd === "knowledge_list") return fixture;
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Spinner");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: KnowledgeCard } = await import("./KnowledgeCard.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const HOST = "ssh:atlas-crew@srv";
let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	caps = ["crew", "crew_knowledge"];
	crew.servers = [
		{
			key: HOST,
			name: "srv",
			crewmates: [{ hostKey: HOST, crewmate: { id: "crewmate-1", name: "Alice" } }],
			ok: true,
		},
	];
});
afterEach(() => {
	done?.();
	done = undefined;
});

const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};
async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(KnowledgeCard, { target, props: { hostKey: HOST } }));
	done = () => (unmount(app), target.remove());
	await settle();
	return target;
}
const button = (t, label) => [...t.querySelectorAll("button")].find((b) => b.textContent.trim() === label);

describe("the organization memory card", () => {
	test("opens on what waits for the owner, says who wrote each record and marks a stranger's", async () => {
		const t = await render();
		expect(t.textContent).toContain("Organization memory");
		const records = [...t.querySelectorAll('[data-testid="knowledge-record"]')];
		expect(records).toHaveLength(2);
		expect(records[0].textContent).toContain("The ledger table is append-only.");
		expect(records[0].textContent).toContain("Group fixture-group");
		expect(records[0].textContent).toContain("Written by Alice in task task-1");
		expect(records[0].textContent).not.toContain("stranger can write");
		expect(records[1].textContent).toContain("From text a stranger can write (github)");
		expect(records[1].classList.contains("stranger")).toBe(true);
	});

	test("the active tab lists what crewmates read, and its record can be retracted, not approved", async () => {
		const t = await render();
		button(t, "Read by crewmates (1)").click();
		await settle();
		const record = t.querySelector('[data-testid="knowledge-record"]');
		expect(record.textContent).toContain("Deploys go through the staging branch first.");
		expect(record.textContent).toContain("Written by you");
		expect(button(record, "Approve")).toBeUndefined();
		calls.length = 0;
		button(record, "Retract").click();
		await settle();
		expect(calls[0]).toEqual({
			cmd: "knowledge_decide",
			args: { host: HOST, id: "record-3", action: "retract" },
		});
	});

	test("approving a pending record is one command", async () => {
		const t = await render();
		calls.length = 0;
		button(t.querySelectorAll('[data-testid="knowledge-record"]')[0], "Approve").click();
		await settle();
		expect(calls[0].cmd).toBe("knowledge_decide");
		expect(calls[0].args).toEqual({ host: HOST, id: "record-1", action: "approve" });
	});

	test("shows who may write where, from the policy hostd sent", async () => {
		const t = await render();
		const selects = [...t.querySelectorAll(".policy select")];
		expect(selects.map((s) => s.value)).toEqual(["review", "review", "review", "allow"]);
	});

	test("a server without organization memory shows no card at all", async () => {
		caps = ["crew"];
		const t = await render();
		expect(t.textContent).toBe("");
		expect(calls.map((c) => c.cmd)).toEqual(["info"]);
	});
});
