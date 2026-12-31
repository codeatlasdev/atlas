/**
 * What the Crew scenes share: one crew server with its crewmates, answered the way hostd answers (times in seconds), and
 * the store booted from it as the app boots. A screen is the real component over the real store.
 */
import { backend, hostd } from "./scenes/common.ts";

export const HOST = "ssh:atlas-crew@box";
/** Real time, so a running task reads as minutes old, not as old as the fixture. */
export const NOW = Math.floor(Date.now() / 1000);

const NAMES = ["Nami", "Zoro", "Robin", "Chopper", "Franky", "Usopp", "Sanji", "Brook"];
const ROLES = [
	"Review every pull request",
	"Keep CI green",
	"Write the changelog",
	"Watch the logs",
	"Upgrade dependencies",
	"Answer support reports",
	"Triage new issues",
	"Keep the docs true",
];

export const mate = (i: number, over: Record<string, unknown> = {}) => ({
	id: `c${i + 1}`,
	name: NAMES[i],
	role: ROLES[i],
	agent: i % 2 ? "claude" : "omp",
	approval: "ask",
	mode: "ask",
	state: "idle",
	status: "active",
	queued: 0,
	engine: { kind: i % 2 ? "claude" : "omp" },
	project: { kind: "git", url: "https://github.com/acme/shop.git" },
	...over,
});

/** A crew of `n`: the second one works, the third waits for the person. */
export const crewOf = (n: number) =>
	Array.from({ length: n }, (_, i) =>
		mate(
			i,
			i === 1 ? { state: "working", running_task: { id: "t-run" } } : i === 2 ? { state: "needs_you" } : {},
		),
	);

export const task = (over: Record<string, unknown>) => ({
	id: "t1",
	ts: NOW - 300,
	source: "desktop",
	prompt: "Review the open pull request of the cart and tell me if it can merge.",
	state: "done",
	...over,
});

/** The backend of a server whose crew is `crewmates`, with `tasks` in the open chat. */
export function crewBackend(crewmates: unknown[], tasks: unknown[] = [], more: Record<string, unknown> = {}) {
	const server = hostd({
		info: { version: "1.5.0", hostname: "box", caps: ["crewmate_status", "crew_recruit_turn"] },
		crewmate_list: { crewmates, paused: false },
		crewmate_tasks: { tasks },
		crew_settings_get: { default_approval: "ask", allow_bypass: true },
		crew_attention: [],
		crew_run_since: { events: [] },
		group_list: { groups: [] },
		crew_voice_status: {},
		crew_github_status: {},
		crew_engine_status: { engines: [] },
		member_list: { members: [] },
		crew_plan_usage: {},
		capability_list: { servers: [], grants: [], errors: [] },
		crew_engine_status: { engines: [], isolated: false },
		crew_github_app_status: {},
		crew_toolchain_status: {},
		crew_audit: { entries: [] },
		crew_agui_get: { listener: { enabled: false, bind: "127.0.0.1", port: 4780 }, tokens: [] },
		// What a press on these screens sends: each answers as hostd does when it takes it.
		member_prefs: { owner: true },
		// A crewmate's profile, which the chat's header opens, reads these.
		crewmate_memory: { text: "" },
		crewmate_usage: { records: [] },
		crew_telegram_status: {},
		mobile_devices: { devices: [] },
		crewmate_update: {},
		crewmate_cancel: {},
		crewmate_answer: {},
		agent_approve: {},
		crew_pause: {},
		crew_resume: {},
		crew_settings_set: { default_approval: "ask", allow_bypass: true },
		crew_recruit_turn: { say: "Got it." },
		exec: { code: 0, stdout: "", stderr: "", timed_out: false },
		mobile_pair_start: {
			node_id: "a1b2c3",
			code: "123-456",
			expires_in_s: 120,
			addrs: ["10.0.0.2:7777"],
			relay_url: null,
			hostname: "box",
		},
		...more,
	});
	return {
		...backend,
		crew_servers_list: [{ host: "atlas-crew@box", name: "box", admin: { target: "ubuntu@box" } }],
		crew_servers_take_removed: [],
		// The first step of the tour, which "Add a crew server" opens: this computer has no SSH host or key to offer.
		ssh_hosts_list: [],
		ssh_key_resolve: { ssh_found: true, key: null },
		crew_agent_check: { installed: true, signed_in: true },
		speech_available: true,
		speech_stop: null,
		crew_server_units: false,
		// This computer's own hostd has no crew: only the crew server's answers list one.
		host_call: (args: { cmd: string; args?: { host?: string } }) =>
			args.cmd === "crewmate_list" && !args.args?.host ? { crewmates: [], paused: false } : server(args),
	};
}

/** Boot the crew store as the app does, and open the chat of `id` when given. */
export async function bootCrew(id?: string) {
	const [{ crew }, { updates }] = await Promise.all([
		import("#lib/stores/crew.svelte.ts"),
		import("#lib/stores/updates.svelte.ts"),
	]);
	updates.info = backend.system_info as typeof updates.info;
	await crew.init();
	if (id) await crew.select(HOST, id);
}
