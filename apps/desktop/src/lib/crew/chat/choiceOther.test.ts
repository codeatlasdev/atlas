// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import fx from "../../../../../../testdata/crew/crew_voice_answers.json" with { type: "json" };

// #842: every conversational choice card ends with a client-made "Other…" that opens a field for the owner's own
// answer. Real `TaskActionCard` (the `choose` action) and `AskCard` (an agent's question with options); only the
// Tauri boundary is stubbed, so the answer the card sends is the wire shape hostd parses.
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
const { default: AskCard } = await import("./AskCard.svelte");
const { ChatState } = await import("./chat.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const options: string[] = fx.task_agent_line.action.options;
const question: string = fx.task_agent_line.action.question;

let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	crew.selected = { hostKey: "", crewmateId: "c1" };
});
afterEach(() => {
	done?.();
	done = undefined;
});
const settle = async () => {
	for (let i = 0; i < 30; i++) await Promise.resolve();
	flushSync();
	await tick();
};

/** The two cards, each mounted with the same suggestions; `answers()` is what reached the agent's side. */
const surfaces = {
	"choose action": () => {
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() =>
			mount(TaskActionCard, {
				target,
				props: {
					action: { kind: "choose", question, options },
					taskId: "t2",
					crewmateId: "c1",
					crewmateName: "Ana",
					hostKey: "",
					chat: new ChatState(),
				},
			}),
		);
		done = () => (unmount(app), target.remove());
		return {
			target,
			answers: () => calls.filter((c) => c.cmd === "crewmate_action_answer").map((c) => c.args.value),
		};
	},
	"ask card": () => {
		const target = document.createElement("div");
		document.body.append(target);
		const sent: string[] = [];
		const ask = {
			id: "a1",
			question,
			options: options.map((title, i) => ({ key: `k${i}`, title })),
			// The agent said no free text: the owner still gets "Other…" (the card does not rely on the agent).
			allow_text: false,
		};
		const app = flushSync(() =>
			mount(AskCard, { target, props: { ask, onanswer: (t: string) => sent.push(t), ondismiss: () => {} } }),
		);
		done = () => (unmount(app), target.remove());
		return { target, answers: () => sent };
	},
};

const buttons = (t: Element) => [...t.querySelectorAll("button")];
const other = (t: Element) => buttons(t).find((b) => b.textContent.includes("Other…"));
const field = (t: Element) =>
	t.querySelector("input[type=text], input:not([type])") as HTMLInputElement | null;
const sendBtn = (t: Element) => buttons(t).find((b) => b.textContent.trim() === "Submit");
const click = (el: Element) => el.dispatchEvent(new MouseEvent("click", { bubbles: true }));
const type = (el: HTMLInputElement, value: string) => {
	el.value = value;
	el.dispatchEvent(new Event("input", { bubbles: true }));
};
const key = (el: Element, k: string) =>
	el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));

for (const [name, mountCard] of Object.entries(surfaces)) {
	describe(`${name}: Other…`, () => {
		test("comes after the agent's options, which stay as they were", async () => {
			const { target } = mountCard();
			await settle();
			const titles = buttons(target)
				.map((b) => b.textContent.replace(/\s+/g, " ").trim())
				.filter((t) => t && t !== "×"); // not the dismiss cross or the icon-only microphone
			// Letter badge + title per option, "Other…" last with the next letter.
			expect(titles).toEqual([
				...options.map((o, i) => `${String.fromCharCode(65 + i)} ${o}`),
				`${String.fromCharCode(65 + options.length)} Other…`,
			]);
			expect(field(target)).toBeNull();
		});

		test("selecting it opens the field and answers nothing", async () => {
			const { target, answers } = mountCard();
			await settle();
			click(other(target));
			await settle();
			expect(field(target)).not.toBeNull();
			expect(other(target).getAttribute("aria-expanded")).toBe("true");
			expect(answers()).toEqual([]);
			expect(calls.filter((c) => c.cmd === "crewmate_task")).toEqual([]);
		});

		test("an empty or whitespace-only answer cannot be sent, by button or by Enter", async () => {
			const { target, answers } = mountCard();
			await settle();
			click(other(target));
			await settle();
			expect(sendBtn(target).disabled).toBe(true);
			click(sendBtn(target));
			key(field(target), "Enter");
			type(field(target), "   \t ");
			await settle();
			expect(sendBtn(target).disabled).toBe(true);
			key(field(target), "Enter");
			await settle();
			expect(answers()).toEqual([]);
		});

		test('the typed text is the answer, trimmed, never the label "Other…"', async () => {
			const { target, answers } = mountCard();
			await settle();
			click(other(target));
			await settle();
			type(field(target), "  Registrar no Cloudflare  ");
			await settle();
			expect(sendBtn(target).disabled).toBe(false);
			click(sendBtn(target));
			await settle();
			expect(answers()).toEqual(["Registrar no Cloudflare"]);
		});

		test("Enter in the field sends the text", async () => {
			const { target, answers } = mountCard();
			await settle();
			click(other(target));
			await settle();
			type(field(target), "outra coisa");
			key(field(target), "Enter");
			await settle();
			expect(answers()).toEqual(["outra coisa"]);
		});

		test("switching back to a suggested option before sending answers with that option, not the typed text", async () => {
			const { target, answers } = mountCard();
			await settle();
			click(other(target));
			await settle();
			type(field(target), "half typed");
			await settle();
			click(buttons(target).find((b) => b.textContent.includes(options[1])));
			await settle();
			expect(answers()).toEqual([options[1]]);
		});

		test("is reachable and operable by keyboard: a focusable button, focus moves to the field, Escape comes back", async () => {
			const { target, answers } = mountCard();
			await settle();
			const btn = other(target);
			expect(btn.tagName).toBe("BUTTON");
			expect(btn.tabIndex).toBeGreaterThanOrEqual(0);
			btn.focus();
			click(btn); // Enter or Space on a focused button is a click
			await settle();
			expect(document.activeElement).toBe(field(target));
			type(field(target), "draft");
			key(field(target), "Escape");
			await settle();
			expect(field(target)).toBeNull();
			expect(document.activeElement).toBe(other(target));
			expect(other(target).getAttribute("aria-expanded")).toBe("false");
			expect(answers()).toEqual([]);
			// Back in: the draft is gone, the owner starts clean.
			click(other(target));
			await settle();
			expect(field(target).value).toBe("");
		});

		test("the field has an accessible name", async () => {
			const { target } = mountCard();
			await settle();
			click(other(target));
			await settle();
			expect(field(target).getAttribute("aria-label")).toBe("Type your own answer");
		});
	});
}

describe("restricted cards", () => {
	test("a permission-style or decision card gets no Other…", async () => {
		for (const action of [
			{ kind: "add_trigger", reason: "r", trigger: { kind: "interval", every_secs: 60 }, prompt: "p" },
			{ kind: "refused", reasons: ["no"] },
			{ kind: "sign_in_engine", engine: "omp" },
		]) {
			const target = document.createElement("div");
			document.body.append(target);
			const app = flushSync(() =>
				mount(TaskActionCard, {
					target,
					props: {
						action,
						taskId: "t3",
						crewmateId: "c1",
						crewmateName: "Ana",
						hostKey: "",
						chat: new ChatState(),
					},
				}),
			);
			await settle();
			expect(target.textContent).not.toContain("Other…");
			unmount(app);
			target.remove();
		}
	});
});
