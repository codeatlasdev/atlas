// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { m } from "#lib/i18n/m.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const kit = await import("../../../../test/uiKit.ts");
await kit.installUiKit();
await kit.useRealKit("DropdownMenu", "DropdownMenu/DropdownMenuItem", "Dialog");
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: ModePicker } = await import("./ModePicker.svelte");

// The kit's layer stack is process-wide: a dialog left open would take the focus of the next file's tests.
let done;
afterEach(async () => {
	done?.();
	await settle();
});

const settle = async () => (
	flushSync(),
	await tick(),
	await new Promise((r) => setTimeout(r, 30)),
	flushSync()
);

// Regression: picture 91, the menu printed every mode's full rules and was cut off mid-sentence.
test("the menu gives one line per mode and the full rules, warnings included, are one step away", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const crewmate = { id: "z", name: "Zoro", agent: "omp", approval: "ask", state: "idle", queued: 0 };
	const app = mount(ModePicker, { target, props: { crewmate, hostKey: "" } });
	done = () => (unmount(app), target.remove());
	await settle();
	const trigger = target.querySelector("button.chip");
	trigger.dispatchEvent(new MouseEvent("click", { bubbles: true }));
	await settle();
	const hints = [...document.querySelectorAll(".option-hint")].map((e) => e.textContent);
	expect(hints.length).toBeGreaterThan(2);
	for (const h of hints) expect(h.length, h).toBeLessThanOrEqual(60);
	const more = [...document.querySelectorAll("[role=menuitem]")].find((e) =>
		e.textContent.includes("What each mode allows"),
	);
	more.click();
	await settle();
	const rules = document.querySelector(".rules").textContent;
	expect(rules).toContain(m.crew_permission_hint_bypass());
	expect(rules).toContain(m.fullbypass_mode_hint());
});
