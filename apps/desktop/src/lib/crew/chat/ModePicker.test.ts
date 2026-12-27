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
const { modeShort } = await import("#lib/crew/permissionMode.ts");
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
	// The full rules run past 200 characters; a line of the menu stays about half of that.
	for (const h of hints) expect(h.length, h).toBeLessThanOrEqual(120);
	const more = [...document.querySelectorAll("[role=menuitem]")].find((e) =>
		e.textContent.includes("What each mode allows"),
	);
	more.click();
	await settle();
	const rules = document.querySelector(".rules").textContent;
	expect(rules).toContain(m.crew_permission_hint_bypass());
	expect(rules).toContain(m.fullbypass_mode_hint());
});

// The short Bypass line once read as if Bypass asked before deleting or merging. The facts are the tables of
// docs/crew.md, which hostd's own test (crew/tests/permission_table.rs) checks cell by cell.
test("the short lines of Bypass and Full bypass say what the person's own task may do without asking", async () => {
	const page = await Bun.file(`${import.meta.dir}/../../../../../../docs/crew.md`).text();
	const own = (mode) => {
		const rows = page
			.split(`<!-- permission-table: ${mode} -->`)[1]
			.split("\n")
			.filter((l) => l.startsWith("|"));
		const cells = (l) =>
			l
				.split("|")
				.slice(2, -1)
				.map((c) => c.trim().replaceAll("`", ""));
		const values = cells(rows.find((l) => l.startsWith("| your own task")));
		return Object.fromEntries(cells(rows[0]).map((call, i) => [call, values[i]]));
	};
	const bypass = own("bypass");
	expect([bypass["rm -rf ~"], bypass["gh pr merge"], bypass["write .env"]]).toEqual(["runs", "runs", "asks"]);
	expect(modeShort("bypass")).toMatch(/delete.*merge.*without asking/i);
	expect(modeShort("bypass")).toMatch(/asks to change protected files/i);
	expect(own("full")["write .env"]).toBe("runs");
	expect(modeShort("full")).toMatch(/not even to change protected files/i);
});
