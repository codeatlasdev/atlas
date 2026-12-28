// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import fx from "../../../../../../testdata/crew/crew_approval_merge_conditions.json" with { type: "json" };
import { inLocale } from "../../../../test/locale.ts";
import { tauriMock } from "../../../../test/tauri.ts";

// A merge held by a rule whose conditions did not hold (#1325), as hostd serializes it
// (`testdata/crew/crew_approval_merge_conditions.json`): the card names the rule and each condition that failed.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: HeldExtra } = await import("./HeldExtra.svelte");
const { waitingCards } = await import("./heldCalls.ts");
const { ChatState } = await import("./chat.svelte.ts");

let done: (() => void) | undefined;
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

const render = async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(HeldExtra, { target, props: { approval: fx, chat: new ChatState(), hostKey: "", locked: true } }),
	);
	done = () => (unmount(app), target.remove());
	await settle();
	// The wording loads when a card has failed conditions (lazily, so the startup bundle does not carry it): wait for it.
	for (let i = 0; i < 100 && !target.querySelector("p"); i++) {
		await new Promise((r) => setTimeout(r, 20));
		await settle();
	}
	// What the shared card says of the rule, then the conditions under it.
	const [card] = waitingCards({ id: "c1" }, [], [fx], {
		noApprove: null,
		noAct: null,
		answered: () => false,
		failures: {},
		wholeInputs: {},
	});
	return `${card.notes.join("\n")}\n${target.textContent}`;
};

describe("a merge held by conditions that did not hold", () => {
	test("hostd sends each failed condition with a code and args, and the rule's reason untouched", () => {
		expect(fx.rule.reason).toBe("merging is the owner's unless the pull request proves itself");
		const failed = fx.rule.conditions[0].failed;
		expect(failed.map((f) => [f.condition, f.code, f.args])).toEqual([
			["labels", "label_missing", { label: "risk:low" }],
			["paths", "path_changed", { path: "migrations/001.sql" }],
		]);
		expect(fx.rule.conditions[0].passed).toEqual(["checks", "review"]);
	});

	test("the card names the rule and every condition that failed", async () => {
		const text = await render();
		expect(text).toContain("Merge on evidence");
		expect(text).toContain("Condition not met: labels. The pull request lacks the label risk:low.");
		expect(text).toContain("Condition not met: paths. The pull request changes migrations/001.sql");
	});

	test("in Portuguese the card words the conditions from the codes, with no English from hostd", async () => {
		const text = await inLocale("pt-BR", render);
		expect(text).toContain("Condição não atendida: labels. O pull request não tem o rótulo risk:low.");
		expect(text).toContain("Condição não atendida: paths. O pull request altera migrations/001.sql");
		expect(text).not.toContain("Condition");
		expect(text).not.toContain("lacks the label");
		for (const f of fx.rule.conditions[0].failed) expect(text).not.toContain(f.why);
	});

	test("a code from a newer hostd shows its English sentence instead of nothing", async () => {
		const { conditionDetail } = await import("./mergeConditions.ts");
		expect(conditionDetail({ condition: "labels", code: "from_the_future", why: "hostd says so" })).toBe(
			"hostd says so",
		);
	});

	test("every condition code hostd can send has a message", async () => {
		const { conditionDetail } = await import("./mergeConditions.ts");
		const codes = [
			"task_untrusted",
			"merge_admin",
			"merge_auto",
			"merge_graphql",
			"merge_unreadable",
			"pr_unreadable",
			"pr_no_head",
			"pr_not_open",
			"pr_head_moved",
			"checks_not_green",
			"checks_pending",
			"review_self",
			"review_missing",
			"review_by_author",
			"review_not_approved",
			"review_on_old_head",
			"label_missing",
			"path_changed",
			"path_changed_more",
		];
		for (const code of codes) {
			const text = await inLocale("pt-BR", () =>
				conditionDetail({ condition: "x", code, args: { count: 4 }, why: "ENGLISH" }),
			);
			expect(text, code).not.toBe("ENGLISH");
			expect(text.length, code).toBeGreaterThan(10);
		}
	});
});
