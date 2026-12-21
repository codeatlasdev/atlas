// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, setSystemTime, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";

// Several engine accounts on one crew server (#1266), read from what a real hostd answered
// (`testdata/crew/crew_engine_accounts.json`, written by `engine_account_fixtures_are_real_payloads`): a subscription account
// and an API key, both at their plan limit, a crewmate whose task waits for one to come back, and the key hostd refused.
// Only the Tauri boundary is stubbed.
const fx = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/crew_engine_accounts.json"), "utf8"),
);
const NOW = 1_760_000_000;

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let status = fx.status;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd?: string; args?: Record<string, unknown> } = {}) => {
		if (cmd !== "host_call") return {};
		calls.push({ cmd: a.cmd, args: a.args ?? {} });
		if (a.cmd === "crew_engine_status") return structuredClone(status);
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Button/IconButton", "Select", "SortableList");

const { flushSync, mount, tick, unmount } = await import("svelte");
const accounts = await import("./accounts.ts");
const { default: ProfileAccounts } = await import("../profile/ProfileAccounts.svelte");
const { default: TaskActionCard } = await import("../chat/TaskActionCard.svelte");
const { CrewmateSettings } = await import("../settings/settings.svelte.ts");
const { ChatState } = await import("../chat/chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { render: hostText } = await import("#lib/hostMessages.ts");

const claude = () => accounts.parseAccounts(fx.status).find((e) => e.engine === "claude").accounts;

describe("what the server says of its accounts", () => {
	test("the default sign-in comes first, then the added ones with their kind and state", () => {
		const list = claude();
		expect(list.map((a) => a.id)).toEqual(["default", "acc-work", "acc-key"]);
		expect(list.map((a) => a.kind)).toEqual(["subscription", "subscription", "api_key"]);
		expect(accounts.accountName(list[0])).toBe("Default sign-in");
		expect(accounts.accountName(list[1])).toBe("Work Claude");
	});

	test("an account held at its limit says until when, and an account whose hold is over is ready again", () => {
		const held = claude().find((a) => a.id === "acc-work");
		expect(held.hold.until).toBeGreaterThan(NOW);
		expect(accounts.viewOf(held, NOW)).toBe("at_limit");
		expect(accounts.stateText(held, NOW)).toMatch(/^At its limit, back around \d{1,2}:\d{2}/);
		expect(accounts.viewOf(held, held.hold.until + 1)).not.toBe("at_limit");
	});

	test("an engine that takes one sign-in only has no accounts here", () => {
		expect(accounts.parseAccounts(fx.status).every((e) => e.engine === "claude")).toBe(true);
	});

	test("a field a newer hostd words differently takes its quiet value instead of throwing", () => {
		const [a] = accounts.parseAccounts({
			engines: [
				{
					engine: "claude",
					accounts_supported: true,
					accounts: [{ id: "x", label: 3, kind: "other", state: "brand-new" }],
				},
			],
		})[0].accounts;
		expect(a).toMatchObject({ id: "x", label: "", kind: "subscription", state: "unknown" });
	});
});

describe("the list a crewmate runs on", () => {
	const all = () => claude();
	test("without a list of its own it uses every account in the server's order", () => {
		expect(accounts.poolOf({ engine: { kind: "claude" } }, all())).toEqual([
			"default",
			"acc-work",
			"acc-key",
		]);
	});
	test("its own list is kept in its own order, without an account that no longer exists", () => {
		expect(
			accounts.poolOf({ engine: { kind: "claude", accounts: ["acc-key", "gone", "default"] } }, all()),
		).toEqual(["acc-key", "default"]);
	});
	test("saving every account in the server's order saves no list at all", () => {
		expect(accounts.listToSave(["default", "acc-work", "acc-key"], all())).toEqual([]);
		expect(accounts.listToSave(["acc-work", "default", "acc-key"], all())).toEqual([
			"acc-work",
			"default",
			"acc-key",
		]);
	});
	test("the last account of a crewmate cannot be taken out", () => {
		expect(accounts.toggled(["acc-work"], "acc-work", false)).toEqual(["acc-work"]);
		expect(accounts.toggled(["acc-work", "acc-key"], "acc-work", false)).toEqual(["acc-key"]);
		expect(accounts.toggled(["acc-work"], "acc-key", true)).toEqual(["acc-work", "acc-key"]);
	});
});

describe("what a task and its error say", () => {
	test("a task names the account that carried it, and the default sign-in has a name too", () => {
		expect(accounts.taskAccountName(fx.ran_on)).toBe("Work Claude");
		expect(accounts.taskAccountName({ id: "default" })).toBe("Default sign-in");
		expect(accounts.taskAccountName(undefined)).toBeUndefined();
	});

	test("a key hostd refused is worded from its code and arguments, never from the English message", () => {
		const k = fx.key_refused;
		expect(k.code).toBe("crew.engine_account.key_refused");
		const said = hostText(k.code, k.args);
		expect(said).toContain("401");
		expect(said).not.toBe(k.message);
	});

	test("a task that ended while every account was at its limit has a sentence of its own", async () => {
		const { taskError } = await import("../budget.ts");
		expect(taskError({ error: "x", error_code: fx.card.code })).toMatch(/plan limit/i);
	});
});

describe("the crewmate's Accounts row", () => {
	let done: (() => void) | undefined;
	const settle = async () => {
		for (let i = 0; i < 20; i++) {
			for (let j = 0; j < 10; j++) await Promise.resolve();
			flushSync();
			await tick();
		}
	};
	beforeEach(() => {
		calls.length = 0;
		status = fx.status;
		// The fixture's holds end shortly after its own clock: the page judges them against its own.
		setSystemTime(new Date(NOW * 1000));
	});
	afterEach(() => {
		setSystemTime();
		done?.();
		done = undefined;
		crew.selected = null;
		crew.servers = [];
		crew.dispose();
		document.body.innerHTML = "";
	});
	async function row(engine = { kind: "claude" }) {
		const crewmate = {
			id: "c1",
			name: "Ana",
			agent: "claude",
			approval: "ask",
			mode: "ask",
			state: "idle",
			queued: 0,
			engine,
		};
		crew.servers = [{ key: "ssh:me@box", name: "box", crewmates: [crewmate], ok: true, policy: {} }];
		crew.selected = { hostKey: "ssh:me@box", crewmateId: "c1", hostName: "box" };
		const settings = new CrewmateSettings();
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() =>
			mount(ProfileAccounts, { target, props: { crewmate, settings, hostKey: "ssh:me@box" } }),
		);
		done = () => unmount(app);
		await settle();
		return target;
	}
	const names = (t) => [...t.querySelectorAll(".account .name")].map((e) => e.textContent.trim());

	test("it lists the accounts the crewmate uses with their state, the held one with the time it is back", async () => {
		const t = await row();
		expect(names(t)).toEqual(["Default sign-in", "Work Claude", "API key 1"]);
		expect(t.textContent).toContain("At its limit");
		expect(calls.find((c) => c.cmd === "crew_engine_status").args).toMatchObject({ crewmate: "c1" });
	});

	test("taking an account out saves the shorter list through the crewmate's engine, keeping the rest of it", async () => {
		const t = await row({ kind: "claude", model: "opus" });
		t.querySelector('button[aria-label="Stop using Work Claude"]').click();
		await settle();
		const update = calls.find((c) => c.cmd === "crewmate_update");
		expect(update.args.id).toBe("c1");
		expect(update.args.engine).toEqual({ kind: "claude", model: "opus", accounts: ["default", "acc-key"] });
	});

	test("an engine with one account shows no list, only how to add another", async () => {
		status = {
			engines: [
				{
					engine: "claude",
					state: "signed_in",
					accounts_supported: true,
					accounts: [fx.status.engines[0].accounts[0]],
				},
			],
		};
		const t = await row();
		expect(names(t)).toEqual([]);
		expect(t.textContent).toContain("Only the default sign-in");
	});
});

describe("the card of a task that waits for a plan to come back", () => {
	let done: (() => void) | undefined;
	afterEach(() => (done?.(), (done = undefined), (document.body.innerHTML = "")));
	test("it says when the first account is back, per account, and offers Try now and Stop", async () => {
		const chat = new ChatState();
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() =>
			mount(TaskActionCard, {
				target,
				props: {
					action: fx.card,
					taskId: "t1",
					crewmateId: "c1",
					crewmateName: "Ana",
					hostKey: "",
					attachments: [],
					chat,
				},
			}),
		);
		done = () => unmount(app);
		await tick();
		flushSync();
		const text = target.textContent;
		expect(text).toContain("Ana is waiting for a plan to come back");
		expect(text).toContain("Work Claude: back");
		expect(text).toContain("API key 1: back");
		const buttons = [...target.querySelectorAll("button")].map((b) => b.textContent.trim());
		expect(buttons).toEqual(["Try the accounts now", "Stop the task"]);
		const answered = [];
		chat.answerAction = (...a) => answered.push(a);
		[...target.querySelectorAll("button")][0].click();
		expect(answered[0][2]).toBe("retry");
	});
});
