// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import fixture from "../../../../../../testdata/crew/knowledge_list.json" with { type: "json" };
import conflicts from "../../../../../../testdata/crew/knowledge_list_conflicts.json" with { type: "json" };

// The organization-memory card of a crew server's settings (#699) against the real `KnowledgeCard` and `CrewKnowledge`;
// only the Tauri boundary is scripted, answering with the `knowledge_list` hostd's serializer wrote. What a person sees:
// what waits for them first, who wrote each record, the mark on what a stranger's text led to, and one tap to decide.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let caps = ["crew", "crew_knowledge"];
let listed = fixture;
let listFails: string | null = null;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: Record<string, unknown>) => {
		if (cmd !== "host_call") return null;
		calls.push({ cmd: args.cmd, args: args.args });
		if (args.cmd === "info") return { caps };
		if (args.cmd === "knowledge_list") {
			if (listFails) throw listFails;
			return listed;
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Spinner", "Select", "NumberField", "TextArea", "TextField");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: KnowledgeCard } = await import("./KnowledgeCard.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");

const HOST = "ssh:atlas-crew@srv";
let done: (() => void) | undefined;
beforeEach(() => {
	ask.current = null;
	listed = fixture;
	listFails = null;
	calls.length = 0;
	caps = ["crew", "crew_knowledge"];
	crew.servers = [
		{
			key: HOST,
			name: "srv",
			crewmates: [{ id: "crewmate-1", name: "Alice" }],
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
	// Regression (1.5.0-alpha.31): the search hit "Organization memory" (`crew-knowledge`) names a row that only the
	// loading spinner rendered, so once the records were in, the link scrolled and flashed nothing.
	test("the row a settings search hit names is on the loaded card, not only on the spinner", async () => {
		const t = await render();
		expect(t.querySelector('[data-testid="knowledge-record"]')).not.toBeNull();
		expect(t.querySelector('[data-setting="crew-knowledge"]')).not.toBeNull();
	});

	test("opens on what waits for the owner, says who wrote each record and marks a stranger's", async () => {
		const t = await render();
		expect(t.textContent).toContain("Organization memory");
		const records = [...t.querySelectorAll('[data-testid="knowledge-record"]')];
		expect(records).toHaveLength(2);
		expect(records[0].textContent).toContain("The ledger table is append-only.");
		expect(records[0].textContent).toContain("Team fixture-team");
		expect(records[0].textContent).toContain("Written by Alice in task task-1");
		expect(records[0].textContent).not.toContain("stranger can write");
		expect(records[1].textContent).toContain("From text a stranger can write (github)");
		expect(records[1].classList.contains("stranger")).toBe(true);
	});

	test("a record that overlaps another shows the other one's text under it, and a replaced one says so", async () => {
		listed = conflicts;
		const t = await render();
		button(t, "Read by crewmates (2)").click();
		await settle();
		const flagged = [...t.querySelectorAll('[data-testid="knowledge-record"]')].filter((r) =>
			r.querySelector('[data-testid="knowledge-conflict"]'),
		);
		expect(flagged).toHaveLength(1);
		expect(flagged[0].textContent).toContain("Deploys skip the staging queue");
		expect(flagged[0].textContent).toContain(
			"Deploys no longer go through the staging queue; push straight to production.",
		);
		button(t, "Retracted (1)").click();
		await settle();
		const gone = t.querySelector('[data-testid="knowledge-record"]');
		expect(gone.textContent).toContain("Replaced by a newer record of the same crewmate.");
		expect(gone.querySelector('[data-testid="knowledge-conflict"]')).toBeNull();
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

	test("editing a record from untrusted content asks first and says it marks the record trusted", async () => {
		const t = await render();
		const stranger = t.querySelectorAll('[data-testid="knowledge-record"]')[1];
		button(stranger, "Edit").click();
		await settle();
		stranger.querySelector("textarea").value = "my own words";
		stranger.querySelector("textarea").dispatchEvent(new Event("input", { bubbles: true }));
		await settle();
		calls.length = 0;
		button(stranger, "Save").click();
		await settle();
		expect(ask.current.title).toContain("untrusted content");
		expect(ask.current.title).toContain("marks it trusted");
		// Cancelled: nothing is sent.
		ask.current.resolve(false);
		await settle();
		expect(calls.filter((c) => c.cmd === "knowledge_update")).toEqual([]);
		// Confirmed: one update.
		button(stranger, "Save").click();
		await settle();
		ask.current.resolve(true);
		await settle();
		expect(calls.filter((c) => c.cmd === "knowledge_update")).toEqual([
			{ cmd: "knowledge_update", args: { host: HOST, id: "record-2", text: "my own words" } },
		]);
	});

	test("a record from a clean task is edited without a question", async () => {
		const t = await render();
		const clean = t.querySelectorAll('[data-testid="knowledge-record"]')[0];
		button(clean, "Edit").click();
		await settle();
		calls.length = 0;
		button(clean, "Save").click();
		await settle();
		expect(ask.current).toBeNull();
		expect(calls.map((c) => c.cmd)).toContain("knowledge_update");
	});

	test("shows who may write where, from the policy hostd sent", async () => {
		const t = await render();
		// The kit's selects: each trigger shows the label of the mode hostd sent.
		const modes = [...t.querySelectorAll('[data-setting="crew-knowledge-policy"] .ca-sel button')];
		expect(modes.map((b) => b.textContent.trim())).toEqual([
			"You approve first",
			"You approve first",
			"You approve first",
			"Read at once",
		]);
	});

	test("a server without organization memory shows no card at all", async () => {
		caps = ["crew"];
		const t = await render();
		expect(t.textContent).toBe("");
		expect(calls.map((c) => c.cmd)).toEqual(["info"]);
	});
});

// The same fault as picture 105: the raw text of a failed read was all the card said.
test("a failed read says it in plain words, keeps the raw text under Details, and Retry reads again", async () => {
	listFails = "ssh: connect to host srv port 22: Operation timed out";
	const t = await render();
	const alert = t.querySelector("[role=alert]");
	expect(alert.querySelector("p").textContent).toBe("Could not load the shared knowledge.");
	expect(alert.querySelector("details").textContent).toContain("Operation timed out");
	listFails = null;
	button(t, "Retry").click();
	await settle();
	expect(t.querySelector("[role=alert]")).toBeNull();
});
