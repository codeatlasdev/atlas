// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import fx from "../../../../../../testdata/crew/crew_approval_merge_conditions.json" with { type: "json" };
import { tauriMock } from "../../../../test/tauri.ts";

// A merge held by a rule whose conditions did not hold (#1325), as hostd serializes it
// (`testdata/crew/crew_approval_merge_conditions.json`): the card names the rule and each condition that failed.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: ApprovalPrompt } = await import("./ApprovalPrompt.svelte");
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

describe("a merge held by conditions that did not hold", () => {
	test("the card names the rule and every condition that failed, with why", async () => {
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() =>
			mount(ApprovalPrompt, {
				target,
				props: {
					approval: fx,
					name: "Ana",
					chat: new ChatState(),
					hostKey: "",
					answered: undefined,
					onanswer: () => {},
				},
			}),
		);
		done = () => (unmount(app), target.remove());
		await settle();
		const text = target.textContent;
		expect(text).toContain("Merge on evidence");
		expect(text).toContain("Conditions not met");
		expect(text).toContain("labels (the pull request lacks the label risk:low)");
		expect(text).toContain("paths (the pull request changes migrations/001.sql)");
		expect(fx.rule.conditions[0].passed).toEqual(["checks", "review"]);
	});
});
