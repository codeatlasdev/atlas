// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// Approval cards in plain words (alpha.29): a recognised call opens with one line saying what will happen, the tool and the
// whole input stay behind "Details"; a call a policy rule held names the rule (label, else id) and says why.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount } = await import("svelte");
const { default: ApprovalPrompt } = await import("./ApprovalPrompt.svelte");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
});

function show(approval) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(ApprovalPrompt, { target, props: { approval, name: "Ana", onanswer: () => {}, hostKey: "" } }),
	);
	done = () => (unmount(app), target.remove());
	return target;
}
const call = (tool_name, tool_input, extra = {}) => ({
	req: "r1",
	pane_key: "crew:c1:t1",
	tool_name,
	tool_input,
	...extra,
});

describe("the headline of an approval card", () => {
	test("a git push opens with the plain line and keeps the tool and the raw command behind Details", () => {
		const target = show(call("Bash", { command: "git push origin feat/x" }));
		expect(target.querySelector(".approval-headline").textContent).toBe("Push branch feat/x to origin");
		const details = target.querySelector("details");
		expect(details.querySelector("summary").textContent).toBe("Details");
		expect(details.hasAttribute("open")).toBe(false);
		expect(details.textContent).toContain("Wants to run");
		expect(details.textContent).toContain("Bash");
		expect(details.querySelector("pre").textContent).toBe("git push origin feat/x");
		// The line itself is not repeated outside the folded part as "Wants to run".
		expect(target.querySelector(".approval-headline").textContent).not.toContain("Wants to run");
	});

	test("a call with no headline keeps 'Wants to run <tool>' and the input in view", () => {
		const target = show(call("Bash", { command: "git push origin main && rm -rf /" }));
		expect(target.querySelector("details")).toBeNull();
		expect(target.querySelector(".approval-tool").textContent).toContain("Wants to run");
		expect(target.querySelector("pre").textContent).toBe("git push origin main && rm -rf /");
	});

	test("an input left out of the event gets no headline: Allow waits for the whole input", () => {
		const target = show(call("Bash", null, { tool_input_omitted: { bytes: 99999, sha256: "a".repeat(64) } }));
		expect(target.querySelector(".approval-headline")).toBeNull();
		expect(target.querySelector(".approval-tool").textContent).toContain("Wants to run");
	});
});

describe("a card held by a rule", () => {
	test("names the rule by its label and says why", () => {
		const target = show(
			call(
				"Bash",
				{ command: "ls" },
				{
					rule: {
						id: "org.no-push",
						label: "Asks before pushing to main",
						reason: "Releases stay with people",
						scope: "org",
					},
				},
			),
		);
		expect(target.textContent).toContain("Held by policy rule: Asks before pushing to main.");
		expect(target.textContent).toContain("Releases stay with people");
		expect(target.textContent).not.toContain("org.no-push");
	});

	test("falls back to the id without a label and shows no empty reason line", () => {
		const target = show(call("Bash", { command: "ls" }, { rule: { id: "org.no-push" } }));
		expect(target.textContent).toContain("Held by policy rule: org.no-push.");
		expect(target.querySelector(".approval-rule-reason")).toBeNull();
	});
});
