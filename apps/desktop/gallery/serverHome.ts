/** A crew server's Overview, for the `server-home*` scenes: what hostd answers, per server. */
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import ServerHome from "./ServerHome.svelte";
import { scene } from "./scene.ts";
import { bootCrew, crewBackend, HOST, mate, NOW, task } from "./crew.ts";

export const SOUTH = "ssh:atlas-crew@south";

export const running = (i: number) => mate(i, { state: "working", running_task: { id: `t-${i}` } });

const RUNNING = [
	task({
		id: "t-0",
		state: "running",
		prompt: "Review the open pull request of the cart and tell me if it can merge.",
	}),
	task({
		id: "t-1",
		state: "running",
		ts: NOW - 4000,
		prompt: "Find why the nightly build of the checkout service fails on Linux only.",
	}),
];

export const question = {
	id: "q1",
	kind: "question",
	crewmate_id: "c3",
	crewmate_name: "Robin",
	task_id: "t-ask",
	since: NOW - 120,
	age_s: 120,
	answer: { via: "crewmate_answer", input: "text", ask_id: "a1" },
};

export function serverHome(
	mates: unknown[],
	{
		waiting = [] as unknown[],
		hostKey = HOST,
		hostd = {} as Record<string, unknown>,
		more = {} as Record<string, unknown>,
		after = undefined as undefined | (() => Promise<void> | void),
	} = {},
) {
	const backend = crewBackend(mates, RUNNING, {
		info: { version: "1.5.0", hostname: "box", caps: ["crewmate_status", "crew_run_events"] },
		crew_attention: { entries: waiting },
		crew_github_status: { installed: true, login: "acme-bot" },
		crew_telegram_status: { configured: false, chats: 0 },
		capability_list: { servers: [], grants: [], errors: [] },
		crew_agui_get: { listener: { enabled: true, bind: "127.0.0.1", port: 4780 }, tokens: [] },
		crew_settings_get: {
			default_approval: "ask",
			allow_bypass: true,
			memory_budget: { caps_sum: 6 * 1024 ** 3, mem_total: 16 * 1024 ** 3, over: false },
		},
		...hostd,
	});
	return scene({
		component: () => import("./InApp.svelte"),
		props: { part: ServerHome, page: true },
		backend: { ...backend, ...more },
		setup: async () => {
			await bootCrew();
			await after?.();
			crewNav.openSettings({ hostKey, section: "overview" });
		},
	});
}
