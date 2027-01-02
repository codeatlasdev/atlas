/**
 * Owns: what the chat does when hostd ended a task because its engine cannot work on the crew server (`crew.engine.*`
 * error codes, `crew/engine_login.rs`): which engine and which server it is about, opening the engine's own sign-in
 * terminal (hostd's `crew_engine_login`, the one every client uses), asking again whether it is signed in
 * (`crew_engine_status`) and the install of a missing engine (`crew_agent_install`, the onboarding's). No Svelte.
 */
import { invoke } from "@tauri-apps/api/core";
import { builtinAgent } from "#lib/agentRegistry.ts";
import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
import { hostCall } from "#lib/host.ts";

/** hostd's `Task::error_code` of a task that did not start: the engine is not signed in / not installed on the server. */
export const NEEDS_SIGNIN = "crew.engine.needs_signin";
export const NOT_INSTALLED = "crew.engine.not_installed";

export type EngineSetup = "needs_signin" | "not_installed";

/** What is wrong with the engine of a failed task, when hostd named it; `undefined` for any other failure. */
export function engineSetupOf(
	t: Pick<CrewmateTask, "state" | "error_code">,
): EngineSetup | undefined {
	if (t.state !== "failed") return undefined;
	if (t.error_code === NEEDS_SIGNIN) return "needs_signin";
	if (t.error_code === NOT_INSTALLED) return "not_installed";
	return undefined;
}

/**
 * What the card shows for `t`: only the newest task of the crewmate that failed for the engine (`tasks`, any order)
 * carries the Connect card. Older ones stay a plain failed line: one fix serves them all, and a card under each (every
 * Retry adds another failed task) repeats the same button down the thread.
 */
export function setupCardFor(
	t: Pick<CrewmateTask, "id" | "state" | "error_code" | "ts">,
	tasks: readonly Pick<CrewmateTask, "id" | "state" | "error_code" | "ts">[],
): EngineSetup | undefined {
	const kind = engineSetupOf(t);
	if (!kind) return undefined;
	const newer = tasks.some(
		(u) => u.id !== t.id && engineSetupOf(u) && u.ts > t.ts,
	);
	return newer ? undefined : kind;
}

/** The engine a crewmate runs: its headless engine, else the agent in its terminal. */
export function engineIdOf(c: Pick<Crewmate, "engine" | "agent">): string {
	return c.engine?.kind ?? c.agent;
}

/** The engine's name for a person ("omp", "Claude Code"). */
export function engineLabel(id: string): string {
	return builtinAgent(id)?.label ?? id;
}

/** The command that installs the engine on a server, for the one place Atlas cannot run it. */
export function installCommand(id: string): string {
	return builtinAgent(id)?.install ?? id;
}

const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});

/**
 * The sign-in is the crewmate's own on a server where crewmates run as their own Linux users (a crewmate that
 * is not flagged `hook_task_unbound`), else the crew user's: hostd refuses a per-crewmate sign-in anywhere else.
 */
function subject(
	c?: Pick<Crewmate, "id" | "hook_task_unbound">,
): Record<string, unknown> {
	return !c || c.hook_task_unbound === true ? {} : { crewmate: c.id };
}

/**
 * Start the engine's own sign-in terminal on the crew server and return its id. The card shows it inline
 * (`watchSigninPty`, `writeSigninLine`: the onboarding's), so it never depends on a project being open to hold a tab:
 * a crew-only person has none. hostd runs only the engine's login command, as the crewmate whose sign-in it is.
 */
export async function startLogin(
	hostKey: string,
	crewmate: Pick<Crewmate, "id" | "hook_task_unbound"> | undefined,
	engine: string,
	account?: string,
): Promise<string> {
	const { pty } = await hostCall<{ pty: string }>("crew_engine_login", {
		...route(hostKey),
		engine,
		...(account && account !== "default" ? { account } : {}),
		...subject(crewmate),
	});
	// Title and exit events only: the output is read from the stream the card opens.
	await hostCall("pty_attach", { ...route(hostKey), pty, output: false });
	return pty;
}

/** What hostd's check says of the engine now (it runs the engine's own status command): `signed_in`, `needs_signin`, `not_installed` or `unknown`. */
export async function engineState(
	hostKey: string,
	crewmate: Pick<Crewmate, "id" | "hook_task_unbound">,
	engine: string,
	account?: string,
): Promise<string> {
	const r = await hostCall<{ engines: { engine: string; state: string }[] }>(
		"crew_engine_status",
		{
			...route(hostKey),
			refresh: true,
			engine,
			...(account && account !== "default" ? { account } : {}),
			...subject(crewmate),
		},
	);
	return r.engines.find((e) => e.engine === engine)?.state ?? "unknown";
}

/**
 * What would end the crewmate's next task before it starts, by the check that task meets on `hostKey`; `undefined` when
 * nothing would, and from a hostd that does not know the question.
 */
export async function setupBefore(
	hostKey: string,
	crewmate: Pick<Crewmate, "id" | "engine" | "agent">,
): Promise<EngineSetup | undefined> {
	const { blocked } = await hostCall<{ blocked?: string | null }>(
		"crew_engine_status",
		{
			...route(hostKey),
			engine: engineIdOf(crewmate),
			ready_for: crewmate.id,
		},
	);
	return blocked === "needs_signin" || blocked === "not_installed"
		? blocked
		: undefined;
}

/** Install the engine on the crew server `hostKey` (the onboarding's own install). A crew server only: nothing installs on this computer from here. */
export function installEngine(
	hostKey: string,
	engine: string,
): Promise<unknown> {
	return invoke("crew_agent_install", { hostKey, agentId: engine });
}
