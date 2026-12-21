// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import fixture from "../../../../../../testdata/crew/crewmate_task_read_only.json" with { type: "json" };

// Read-only tasks (#1243), against the real `ChatState`, `crew` store and the real chip, switch and card. Only the Tauri
// boundary is stubbed and recorded: what the composer sends is the wire shape hostd parses, and the task the components
// render is `crewmate_task_read_only.json`, the real serialization of a finished read-only task that was refused two calls.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd === "crewmate_task") return { task: { ...fixture.plain, id: "t-new" } };
		return { tasks: [] };
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Chip");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { splitReadOnly } = await import("./taskView.ts");
const { default: ReadOnlyChip } = await import("./ReadOnlyChip.svelte");
const { default: ReadOnlyToggle } = await import("./ReadOnlyToggle.svelte");
const { default: ReadOnlyRefused } = await import("./ReadOnlyRefused.svelte");
const { default: BoardCard } = await import("../board/BoardCard.svelte");

const sent = () => calls.filter((c) => c.cmd === "crewmate_task");
let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	crew.tasks = [];
	crew.tasksLoading = false;
	crew.selected = { hostKey: "", crewmateId: "c1" };
});
afterEach(() => {
	done?.();
	done = undefined;
	crew.dispose();
});
const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};
function show(component, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	done = () => (unmount(app), target.remove());
	return target;
}

describe("the /readonly prefix", () => {
	test("is taken off the prompt, the way /ui is, and only at the start", () => {
		expect(splitReadOnly("/readonly which PRs are stuck")).toEqual({
			readOnly: true,
			prompt: "which PRs are stuck",
		});
		expect(splitReadOnly("/readonly   two\nlines")).toEqual({ readOnly: true, prompt: "two\nlines" });
		expect(splitReadOnly("which /readonly")).toEqual({ readOnly: false, prompt: "which /readonly" });
		expect(splitReadOnly("/readonlyx a")).toEqual({ readOnly: false, prompt: "/readonlyx a" });
		expect(splitReadOnly("/readonly")).toEqual({ readOnly: true, prompt: "" });
	});
});

describe("sending a read-only task", () => {
	test("the prefix sends read_only and not the prefix; it works with /ui in either order", async () => {
		const chat = new ChatState();
		for (const text of ["/readonly look at the PRs", "/ui /readonly look at the PRs"]) {
			chat.prompt = text;
			await chat.send();
		}
		expect(sent().map((c) => [c.args.prompt, c.args.read_only, c.args.ui])).toEqual([
			["look at the PRs", true, undefined],
			["look at the PRs", true, true],
		]);
	});

	test("the switch makes the next message read-only and goes back off, so the next one may change things", async () => {
		const chat = new ChatState();
		chat.readOnly = true;
		chat.prompt = "look";
		await chat.send();
		chat.prompt = "now change it";
		await chat.send();
		expect(sent().map((c) => [c.args.prompt, c.args.read_only])).toEqual([
			["look", true],
			["now change it", undefined],
		]);
		expect(chat.readOnly).toBe(false);
	});

	test("a bare /readonly is no task: it is said and the box keeps it", async () => {
		const chat = new ChatState();
		chat.prompt = "/readonly";
		await chat.send();
		expect(sent()).toEqual([]);
		expect(chat.prompt).toBe("/readonly");
	});

	test("an edit of a read-only task gives its mark back in the box, and a retry stays read-only", async () => {
		const chat = new ChatState();
		await chat.editTask(fixture.task);
		expect(chat.prompt).toBe("/readonly which of my PRs are stuck");
		await chat.retryTask(fixture.task);
		expect(sent().at(-1).args).toMatchObject({ prompt: "which of my PRs are stuck", read_only: true });
	});
});

describe("run again with changes allowed", () => {
	test("sends the same request as a new task that is not read-only, and only when the owner presses it", async () => {
		const chat = new ChatState();
		const t = show(ReadOnlyRefused, { task: fixture.task, chat });
		await settle();
		expect(t.textContent).toContain("hostd refused it 2 calls");
		expect(sent()).toEqual([]);
		[...t.querySelectorAll("button")]
			.find((b) => b.textContent.includes("Run again with changes allowed"))
			.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(sent()).toHaveLength(1);
		expect(sent()[0].args.prompt).toBe(fixture.task.prompt);
		expect(sent()[0].args.read_only).toBeUndefined();
	});
});

describe("what the owner sees", () => {
	test("the chip names the state and carries the rule", async () => {
		const t = show(ReadOnlyChip, {});
		await settle();
		const chip = t.querySelector("[data-read-only]");
		expect(chip.textContent.trim()).toBe("Read-only");
		expect(chip.getAttribute("title")).toContain("hostd refuses every call");
	});

	test("a compact chip is the eye alone with the word as its label and tooltip, so a narrow place keeps its text", async () => {
		const t = show(ReadOnlyChip, { compact: true });
		await settle();
		const chip = t.querySelector("[data-read-only]");
		expect(chip.textContent.trim()).toBe("");
		expect(chip.getAttribute("role")).toBe("img");
		expect(chip.getAttribute("aria-label")).toBe("Read-only");
		expect(chip.getAttribute("title")).toContain("hostd refuses every call");
	});

	test('on a board card the chip is the eye alone: the word is what squeezed the crewmate\'s name down to "N." at 900 px', async () => {
		const crewmate = { id: "c1", name: "Nora", state: "idle" };
		const lookup = { crewmateName: () => undefined, taskCrewmateName: () => undefined };
		const t = show(BoardCard, {
			card: { hostKey: "", crewmate, task: fixture.task },
			column: "done",
			now: 1700000100,
			onopen: () => {},
			lookup,
		});
		await settle();
		const head = t.querySelector(".card-head");
		const chip = head.querySelector("[data-read-only]");
		expect(chip).not.toBeNull();
		expect(head.querySelector(".card-name").textContent.trim()).toBe("Nora");
		expect(chip.textContent.trim()).toBe("");
		expect(chip.getAttribute("aria-label")).toBe("Read-only");
	});

	test("the toggle shows whether it is on, and pressing it flips the chat's flag", async () => {
		const chat = new ChatState();
		const t = show(ReadOnlyToggle, { chat });
		await settle();
		const chip = () => t.querySelector("[data-read-only-toggle]");
		expect(chip().getAttribute("aria-pressed")).toBe("false");
		chip().dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(chat.readOnly).toBe(true);
		expect(chip().getAttribute("aria-pressed")).toBe("true");
	});

	test("an older server's task has neither field and is a task like any other", () => {
		expect(fixture.plain.read_only).toBeUndefined();
		expect(fixture.plain.read_only_refused).toBeUndefined();
	});
});
