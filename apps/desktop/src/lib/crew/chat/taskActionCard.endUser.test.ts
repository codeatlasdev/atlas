// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";

// A `choose` card of a task an end user of an app started is a question TO that end user (#1394): the team reads it and whom it
// waits for ("Waiting for Eduardo (via Koatla)"), has nothing to pick, and can still end the task. The task is the one real
// hostd wrote (`testdata/crew/crewmate_task_end_user_card.json`, from crates/atlas-host's
// `a_card_for_an_end_user_is_read_only_for_members_and_refused_when_a_member_answers`); only the Tauri boundary is stubbed.
const task = JSON.parse(
	readFileSync(
		join(import.meta.dir, "../../../../../../testdata/crew/crewmate_task_end_user_card.json"),
		"utf8",
	),
);

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string; args: Record<string, unknown> }) => {
		calls.push({ cmd: a.cmd, args: a.args });
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: TaskActionCard } = await import("./TaskActionCard.svelte");
const { ChatState } = await import("./chat.svelte.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	calls.length = 0;
});

const settle = async () => {
	for (let i = 0; i < 10; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};

function setup(forEndUser) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(TaskActionCard, {
			target,
			props: {
				action: task.action,
				taskId: task.id,
				crewmateId: "crewmate-1",
				crewmateName: "Dash",
				hostKey: "",
				attachments: [],
				chat: new ChatState(),
				forEndUser,
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return target;
}

describe("a card that waits for an end user", () => {
	test("hostd marks the task with whom it waits for, and it is the author", () => {
		expect(task.action.kind).toBe("choose");
		expect(task.for_end_user).toEqual(task.author);
		expect(task.for_end_user.kind).toBe("end_user");
	});

	test("the team reads the question, the options and whom it waits for, and has nothing to pick", async () => {
		const target = setup(task.for_end_user);
		await settle();
		expect(target.textContent).toContain(task.action.question);
		for (const o of task.action.options) expect(target.textContent).toContain(o);
		expect(target.textContent).toContain("Waiting for Eduardo (via Koatla)");
		expect(target.querySelectorAll("[data-card] li > button")).toHaveLength(0);
		expect(target.querySelector("input, textarea")).toBeNull();
		// Only what the team may still do: end the task.
		const buttons = [...target.querySelectorAll("button")];
		expect(buttons.map((b) => b.textContent.trim())).toEqual(["Cancel task"]);
	});

	test("ending the task is a cancel, never an answer", async () => {
		const target = setup(task.for_end_user);
		await settle();
		target.querySelector("button").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(calls.map((c) => c.cmd)).toEqual(["crewmate_cancel"]);
	});

	test("the same card for anyone else is answerable as it always was", async () => {
		const target = setup(undefined);
		await settle();
		// Every option, and the "Other" row.
		expect(target.querySelectorAll("[data-card] li > button").length).toBe(task.action.options.length + 1);
		expect(target.textContent).not.toContain("Waiting for");
	});
});
