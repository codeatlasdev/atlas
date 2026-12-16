// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The warning under a crewmate's permission mode when the server's omp cannot be told to load only the Atlas MCP
// server (W4, #695): the real `BehaviourCard`, the Tauri boundary stubbed.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const { flushSync, mount, unmount } = await import("svelte");
const { default: BehaviourCard } = await import("./BehaviourCard.svelte");
const { CrewmateSettings } = await import("./settings.svelte.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
});

function show(crewmate) {
	const target = document.createElement("div");
	document.body.append(target);
	const settings = new CrewmateSettings();
	const app = flushSync(() => mount(BehaviourCard, { target, props: { crewmate, settings } }));
	done = () => (unmount(app), target.remove());
	return target.textContent;
}

describe("BehaviourCard", () => {
	test("warns when the server's omp has no --only-mcp", () => {
		const text = show({ id: "c1", name: "Ana", engine_mcp_not_exclusive: true, approval_supported: true });
		expect(text).toContain("older than 19.4.3");
	});
	test("says nothing for a crewmate whose omp has it", () => {
		const text = show({ id: "c1", name: "Ana", approval_supported: true });
		expect(text).not.toContain("19.4.3");
	});
	// #1091: without isolation a task's hook calls are tied to it only by a token a sibling can read.
	test("says that task binding needs isolation for a crewmate that is not its own user", () => {
		const text = show({ id: "c1", name: "Ana", hook_task_unbound: true, approval_supported: true });
		expect(text).toContain("Turn isolation on");
	});
	test("says nothing about task binding for an isolated crewmate", () => {
		const text = show({ id: "c1", name: "Ana", approval_supported: true });
		expect(text).not.toContain("Turn isolation on");
	});
	// R16 (#713): an upgrade that left codex without a sealed home says why, and what to run.
	test("says that the engine has no sealed directory, and what to run", () => {
		const text = show({ id: "c1", name: "Ana", engine_unsealed: true, approval_supported: true });
		expect(text).toContain("configuration directory hostd owns");
		expect(text).toContain("atlas crew update");
	});
	test("says nothing about a home for a crewmate whose codex is sealed", () => {
		const text = show({ id: "c1", name: "Ana", approval_supported: true });
		expect(text).not.toContain("configuration directory hostd owns");
	});
});
