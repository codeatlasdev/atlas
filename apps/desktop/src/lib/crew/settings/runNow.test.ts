// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { inLocale } from "../../../../test/locale.ts";
import { tauriMock } from "../../../../test/tauri.ts";

// "Run now" on an automation: the call carries the crewmate and the automation, and a refusal of the server's start gate
// reaches the person as a sentence in their language, not as a code or an English log line.
let sent: { cmd: string; args: Record<string, unknown> }[] = [];
let refuse: { code: string; args: Record<string, unknown>; message: string } | null = null;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string; args: Record<string, unknown> }) => {
		sent.push(a);
		if (a.cmd === "crewmate_trigger_run") {
			if (refuse) throw refuse;
			return { task_id: "task-1" };
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();
const { CrewmateSettings } = await import("./settings.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());

beforeEach(() => {
	sent = [];
	refuse = null;
	crew.selected = { hostKey: "", crewmateId: "c1", hostName: "box" };
});

describe("Run now", () => {
	test("asks the server to run that automation of the open crewmate, and resolves with the task", async () => {
		expect(await crew.runTrigger("nightly")).toBe("task-1");
		expect(sent.find((c) => c.cmd === "crewmate_trigger_run").args).toMatchObject({
			id: "c1",
			trigger: "nightly",
		});
		expect(await new CrewmateSettings().runTrigger("nightly", "Dora")).toBe(true);
	});

	test("a start the gate refuses says why in the app's language and starts nothing", async () => {
		refuse = {
			code: "crew.trigger.skipped",
			args: { reason: "cooldown" },
			message: "the automation did not start: cooldown",
		};
		const err = await crew.runTrigger("nightly").catch((e) => e);
		expect(err.message).toMatch(/cooldown/);
		expect(err.message).not.toMatch(/^the automation did not start/);
		const pt = await inLocale("pt-BR", () => crew.runTrigger("nightly").catch((e) => e.message));
		expect(pt).toMatch(/intervalo de espera/);
		expect(await new CrewmateSettings().runTrigger("nightly", "Dora")).toBe(false);
	});
});
