// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The profile page against the real component and the real crew store, with the Tauri boundary scripted as a crew
// server: it keeps the crewmate's record, applies `crewmate_update` to it and answers `crewmate_list` from it, so a save
// comes back through a store refresh exactly as it does against hostd.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let record: Record<string, unknown>;
let rejectUpdate: string | null = null;
let rejectMemory: string | null = null;
let infoCaps: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: Record<string, unknown> }) => {
		// The engine checks of the Engine row: claude and omp are ready on this server, codex is not installed.
		if (_c === "crew_agent_check") {
			const id = (a as unknown as { agentId: string }).agentId;
			return { installed: id !== "codex", signed_in: id === "claude" || id === "omp" };
		}
		calls.push({ cmd: a.cmd, args: a.args });
		switch (a.cmd) {
			case "crewmate_update": {
				if (rejectUpdate) throw new Error(rejectUpdate);
				const { host: _h, id: _i, ...patch } = a.args;
				record = { ...record, ...patch };
				return record;
			}
			case "crewmate_list":
				return { crewmates: [record], paused: false };
			case "crewmate_memory_set":
				if (rejectMemory) throw new Error(rejectMemory);
				return {};
			case "crewmate_memory":
				return { text: "# Notes\n- uses bun\n- prefers small PRs\n" };
			case "crewmate_usage":
				return { records: [] };
			case "crewmate_tasks":
				return { tasks: [] };
			case "info":
				return { caps: infoCaps };
			case "crew_telegram_status":
				return { configured: false, chats: 0 };
			case "mobile_devices":
				return { devices: [] };
			default:
				return {};
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Select", "Dialog");
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewmateProfile } = await import("./CrewmateProfile.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const HOST = "ssh:me@box";
let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	rejectUpdate = null;
	rejectMemory = null;
	infoCaps = [];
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

async function open(over = {}, props = {}) {
	record = {
		id: "c1",
		name: "Ana",
		role: "Reviews every pull request",
		agent: "claude",
		approval: "ask",
		mode: "ask",
		state: "idle",
		queued: 0,
		...over,
	};
	crew.servers = [{ key: HOST, name: "box", crewmates: [{ ...record }], ok: true }];
	crew.selected = { hostKey: HOST, crewmateId: "c1", hostName: "box" };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(CrewmateProfile, { target, props: { hostKey: HOST, crewmateId: "c1", onclose() {}, ...props } }),
	);
	done = () => (unmount(app), target.remove());
	await settle();
	return target;
}

const field = (t, label) => t.querySelector(`[aria-label="${label}"]`);
// The kit's select: its trigger is named by a hidden span holding the label; the options list opens in the document.
const trigger = (t, label) =>
	[...t.querySelectorAll(".ca-sel")]
		.find((w) => w.querySelector("span[hidden]")?.textContent === label)
		?.querySelector("button");
const optionsOf = async (t, label) => {
	trigger(t, label).click();
	await settle();
	return [...document.querySelectorAll('[role="option"]')];
};
const choose = async (t, label, text) => {
	(await optionsOf(t, label)).find((o) => o.textContent.trim() === text).click();
	await settle();
};
const type = async (el, text) => {
	el.focus();
	el.value = text;
	el.dispatchEvent(new Event("input", { bubbles: true }));
	await settle();
};
const key = async (el, k, init = {}) => {
	el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init }));
	await settle();
};
const updates = () => calls.filter((c) => c.cmd === "crewmate_update");
/** What hostd's own `crewmate_list` says now, the refresh a push or another window causes. */
const refresh = async () => {
	crew.servers = [{ ...crew.servers[0], crewmates: [{ ...record }] }];
	await settle();
};

describe("the name", () => {
	// Regression: the name could only be set by the setup question; no screen sent `name` to crewmate_update.
	test("Enter renames the crewmate on its crew server and the page shows the saved name", async () => {
		const t = await open();
		const input = field(t, "Name");
		expect(input.value).toBe("Ana");
		await type(input, "  Bia ");
		await key(input, "Enter");
		expect(updates()).toEqual([{ cmd: "crewmate_update", args: { host: HOST, id: "c1", name: "Bia" } }]);
		expect(crew.servers[0].crewmates[0].name).toBe("Bia");
		expect(input.value).toBe("Bia");
	});

	test("leaving the field saves it too", async () => {
		const t = await open();
		const input = field(t, "Name");
		await type(input, "Bia");
		input.dispatchEvent(new FocusEvent("blur"));
		await settle();
		expect(updates().map((c) => c.args.name)).toEqual(["Bia"]);
	});

	test("Escape gives back the saved name and sends nothing", async () => {
		const t = await open();
		const input = field(t, "Name");
		await type(input, "Bia");
		await key(input, "Escape");
		expect(input.value).toBe("Ana");
		input.dispatchEvent(new FocusEvent("blur"));
		await settle();
		expect(updates()).toEqual([]);
	});

	test("a name over 40 characters is refused on the page and never sent", async () => {
		const t = await open();
		const input = field(t, "Name");
		await type(input, "x".repeat(41));
		expect(t.querySelector('[role="alert"]')?.textContent).toContain("40");
		await key(input, "Enter");
		expect(updates()).toEqual([]);
		// 40 characters (counted as characters, like hostd) go through.
		await type(input, "é".repeat(40));
		expect(t.querySelector('[role="alert"]')).toBeNull();
		await key(input, "Enter");
		expect(updates()).toHaveLength(1);
	});

	test("an empty name is refused and the saved one stays", async () => {
		const t = await open();
		const input = field(t, "Name");
		await type(input, "   ");
		await key(input, "Enter");
		expect(updates()).toEqual([]);
		expect(t.querySelector('[role="alert"]')).not.toBeNull();
	});

	test("a refusal by the crew server keeps what was typed so it can be fixed", async () => {
		const t = await open();
		const input = field(t, "Name");
		rejectUpdate = "name must be 1–40 characters";
		await type(input, "Bia");
		await key(input, "Enter");
		expect(input.value).toBe("Bia");
		expect(crew.servers[0].crewmates[0].name).toBe("Ana");
		expect(t.textContent).toContain("name must be 1–40 characters");
		// The next try, once it is accepted, goes through (the field was still dirty).
		rejectUpdate = null;
		await key(input, "Enter");
		expect(crew.servers[0].crewmates[0].name).toBe("Bia");
	});

	test("the id is shown, because delegation uses it for a day after a rename", async () => {
		const t = await open();
		expect(t.textContent).toContain("ID c1");
	});
});

describe("fields follow the store", () => {
	// Regression: the role was copied from the crewmate once, on open; a change by the agent or a phone never showed.
	test("a clean role and name take what the crew server now says", async () => {
		const t = await open();
		record = { ...record, role: "Triages issues", name: "Ana B" };
		await refresh();
		expect(field(t, "Job").value).toBe("Triages issues");
		expect(field(t, "Name").value).toBe("Ana B");
	});

	test("a field being edited keeps what was typed while the clean ones update", async () => {
		const t = await open();
		const role = field(t, "Job");
		await type(role, "Writes release notes");
		record = { ...record, role: "Triages issues", name: "Ana B" };
		await refresh();
		expect(role.value).toBe("Writes release notes");
		expect(field(t, "Name").value).toBe("Ana B");
		// It is still dirty against the NEW saved role: saving sends exactly what was typed.
		await key(role, "Enter", { metaKey: true });
		expect(updates().map((c) => c.args.role)).toEqual(["Writes release notes"]);
	});
});

describe("focus and the look", () => {
	test("focus=name puts the cursor in the name field", async () => {
		const t = await open({}, { focus: "name" });
		expect(document.activeElement).toBe(field(t, "Name"));
	});

	test("focus=role puts the cursor in the role field", async () => {
		const t = await open({}, { focus: "role" });
		expect(document.activeElement).toBe(field(t, "Job"));
	});
});

describe("the model", () => {
	test("an engine that takes a model saves it into the engine config, keeping the rest of it", async () => {
		const t = await open({ agent: "codex", engine: { kind: "codex", base_url: "https://gw.example/v1" } });
		const input = field(t, "Model");
		await type(input, " gpt-5 ");
		await key(input, "Enter");
		expect(updates()).toEqual([
			{
				cmd: "crewmate_update",
				args: {
					host: HOST,
					id: "c1",
					engine: { kind: "codex", base_url: "https://gw.example/v1", model: "gpt-5" },
				},
			},
		]);
	});

	test("an agent that is not built in offers no model field", async () => {
		const t = await open({ agent: "my-agent" });
		expect(field(t, "Model")).toBeNull();
	});
});

describe("the thinking level (#1064)", () => {
	const omp = {
		agent: "omp",
		engine: {
			kind: "omp",
			model: "m",
			thinking: "low",
			compaction_threshold_tokens: 70000,
			thinking_levels: ["off", "low", "high"],
			effective: { thinking: "low" },
			observed: { thinking: "low" },
		},
	};

	test("it shows the level the crewmate runs at and saves a new one with the rest of the engine, not what the list computes", async () => {
		const t = await open(omp);
		expect(trigger(t, "Thinking level").textContent).toContain("low");
		const options = await optionsOf(t, "Thinking level");
		expect(options.map((o) => o.textContent.trim())).toEqual(["Engine default", "off", "low", "high"]);
		expect(t.textContent).toContain("Running at low.");
		options.find((o) => o.textContent.trim() === "high").click();
		await settle();
		expect(updates()).toEqual([
			{
				cmd: "crewmate_update",
				args: {
					host: HOST,
					id: "c1",
					engine: { kind: "omp", model: "m", thinking: "high", compaction_threshold_tokens: 70000 },
				},
			},
		]);
	});

	test("the engine's default clears the level, and a clamped level is told", async () => {
		const t = await open({
			...omp,
			engine: { ...omp.engine, thinking: "high", observed: { thinking: "low" } },
		});
		expect(t.textContent).toContain("The engine runs it at low: its model does not take high.");
		await choose(t, "Thinking level", "Engine default");
		expect(updates()[0].args.engine).not.toHaveProperty("thinking");
	});

	test("an engine with no level to set shows no row", async () => {
		const t = await open({ agent: "opencode", engine: { kind: "opencode" } });
		expect(trigger(t, "Thinking level")).toBeUndefined();
	});
});

describe("what it has learned", () => {
	test("editing a memory line rewrites only that line of the memory file", async () => {
		const t = await open();
		const line = field(t, "Memory note");
		expect(line.value).toBe("uses bun");
		await type(line, "uses pnpm");
		await key(line, "Enter");
		const set = calls.find((c) => c.cmd === "crewmate_memory_set");
		expect(set.args.text).toBe("# Notes\n- uses pnpm\n- prefers small PRs\n");
	});

	test("clearing a line forgets it", async () => {
		const t = await open();
		const line = field(t, "Memory note");
		await type(line, "");
		await key(line, "Enter");
		expect(calls.find((c) => c.cmd === "crewmate_memory_set").args.text).toBe(
			"# Notes\n- prefers small PRs\n",
		);
	});
});

describe("two crewmates with one name", () => {
	test("a name another crewmate of the server has is refused on the page, whatever its case, and never sent", async () => {
		const t = await open();
		crew.servers = [
			{ ...crew.servers[0], crewmates: [{ ...record }, { id: "c2", name: "Zoro", agent: "claude" }] },
		];
		await settle();
		const input = field(t, "Name");
		await type(input, "zoro");
		expect(t.querySelector('[role="alert"]')?.textContent).toContain("already on your crew");
		await key(input, "Enter");
		expect(updates()).toEqual([]);
		await type(input, "Bia");
		await key(input, "Enter");
		expect(updates().map((c) => c.args.name)).toEqual(["Bia"]);
	});
});

describe("the engine", () => {
	test("is chosen among the engines ready on its server and saved with its own (blank) model", async () => {
		const t = await open({ agent: "claude", engine: { kind: "claude" } });
		const options = await optionsOf(t, "Engine");
		expect(options).toHaveLength(2);
		options[1].click();
		await settle();
		expect(updates()).toEqual([
			{ cmd: "crewmate_update", args: { host: HOST, id: "c1", agent: "omp", engine: { kind: "omp" } } },
		]);
	});
});

describe("the project", () => {
	// Regression: Unlink sent `project: null`, which hostd read as "leave it alone", so the link stayed.
	test("Unlink sends null and the page shows it unlinked", async () => {
		const t = await open({ project: { kind: "git", url: "https://github.com/acme/api" } });
		expect(t.textContent).toContain("acme/api");
		const unlink = [...t.querySelectorAll("button")].find((b) => b.textContent.trim() === "Unlink");
		unlink.click();
		await settle();
		expect(updates()).toEqual([{ cmd: "crewmate_update", args: { host: HOST, id: "c1", project: null } }]);
		expect(t.textContent).toContain("Not linked");
	});
});

describe("forgetting what it learned", () => {
	const forget = (t, i = 0) => t.querySelectorAll('button[aria-label="Forget this"]')[i];

	test("a line leaves the list and the memory; a save the server refused puts it back", async () => {
		const t = await open();
		forget(t).click();
		await settle();
		expect(calls.find((c) => c.cmd === "crewmate_memory_set").args.text).toBe(
			"# Notes\n- prefers small PRs\n",
		);
		expect(t.querySelectorAll('[aria-label="Memory note"]')).toHaveLength(1);
	});

	test("when the save fails the line is still listed", async () => {
		const t = await open();
		rejectMemory = "disk full";
		forget(t).click();
		await settle();
		expect(t.querySelectorAll('[aria-label="Memory note"]')).toHaveLength(2);
		expect(t.textContent).toContain("disk full");
	});
});

describe("the conversation of its tasks (#1063, #1323)", () => {
	const withCap = async (over = {}, caps = {}) => {
		// What the server's `info` says is what a refresh after a save keeps.
		infoCaps = ["crew_session", ...(caps.sessionSubjectCap ? ["crew_session_subject"] : [])];
		const t = await open(over);
		crew.servers = [{ ...crew.servers[0], sessionCap: true, ...caps }];
		await settle();
		return t;
	};
	// The kit Select: a trigger button showing the current choice (named "Conversation" by its aria-label), and the options in a listbox on the page.
	const trigger = (t) => t.querySelector(".session-select button");
	const choices = async (t) => {
		trigger(t).click();
		await settle();
		return [...document.querySelectorAll('[role="option"]')];
	};
	const pick = async (t, label) => {
		const item = (await choices(t)).find((o) => o.textContent.trim() === label);
		expect(item, `no choice ${label}`).toBeDefined();
		item.click();
		await settle();
	};

	test("a server that has the setting shows it and saves it with crewmate_update", async () => {
		const t = await withCap({ agent: "claude", engine: { kind: "claude" }, session: "fresh" });
		expect(trigger(t).textContent).toContain("A new conversation for each task");
		expect((await choices(t)).map((o) => o.textContent.trim())).toEqual([
			"A new conversation for each task",
			"Carry on the last conversation",
		]);
		document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
		await pick(t, "Carry on the last conversation");
		expect(updates()).toEqual([
			{ cmd: "crewmate_update", args: { host: HOST, id: "c1", session: "continue" } },
		]);
	});

	test("a server with one conversation per subject offers it and says what it does", async () => {
		const t = await withCap(
			{ agent: "claude", engine: { kind: "claude" }, session: "fresh" },
			{ sessionSubjectCap: true },
		);
		expect((await choices(t)).map((o) => o.textContent.trim())).toContain(
			"One conversation per issue or chat",
		);
		document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
		await pick(t, "One conversation per issue or chat");
		expect(updates()).toEqual([
			{ cmd: "crewmate_update", args: { host: HOST, id: "c1", session: "per_subject" } },
		]);
		expect(t.textContent).toContain("never lands in the conversation of issue 58");
	});

	test("a refusal puts the saved choice back", async () => {
		const t = await withCap(
			{ agent: "claude", engine: { kind: "claude" }, session: "fresh" },
			{ sessionSubjectCap: true },
		);
		rejectUpdate = "claude keeps no conversation";
		await pick(t, "One conversation per issue or chat");
		expect(trigger(t).textContent).toContain("A new conversation for each task");
	});

	test("an older server, or an engine with no conversation to continue, shows nothing", async () => {
		const old = await open({ agent: "claude", engine: { kind: "claude" } });
		expect(trigger(old)).toBeNull();
		const remote = await withCap({ agent: "x", engine: { kind: "agui" } });
		expect(trigger(remote)).toBeNull();
	});
});

// A task's card opens the profile on the setting it needs (#1229, #1233): the settings dialog, on that section.
describe("a profile opened on a settings section", () => {
	// The dialog's code loads the first time it opens: have it in the module cache, so `open` settles with it mounted.
	beforeAll(() => import("../settings/CrewmateSettingsDialogBody.svelte"));
	const pane = () => document.querySelector(".settings-content")?.getAttribute("aria-label") ?? null;

	for (const [section, label] of [
		["secrets", "Secrets"],
		["usage", "Usage"],
	]) {
		test(`opens the settings dialog on ${section}`, async () => {
			await open({}, { focus: section });
			// The dialog's module arrives through `Lazy`: a turn of the event loop, not only of the microtasks.
			for (let i = 0; i < 200 && !pane(); i++) {
				await new Promise((r) => setTimeout(r, 5));
				await settle();
			}
			expect(pane()).toBe(label);
		});
	}

	test("a plain profile opens no dialog", async () => {
		await open();
		expect(pane()).toBeNull();
	});
});
