/** What the scenes of the project share: the person's project with agents running, alone or with a crew of its own. */
import { docks } from "#lib/stores/docks.svelte.ts";
import { bootCrew, crewBackend, HOST, mate, NOW, task } from "./crew.ts";
import { crowdBackend, crowded } from "./crowd.ts";

/** What a press that starts an agent or opens a crewmate's chat asks of the host. */
const starts = {
	agent_command: { argv: ["omp"], env: {}, label: "omp" },
	pty_spawn: { id: "p-new" },
	term_create: null,
	agent_bind: null,
};

const repo = "https://github.com/acme/shop.git";
const project = { kind: "git", url: repo };

const crew = [
	mate(0, { state: "needs_you", project, waiting_task: { id: "t-ask", action: { kind: "confirm" } } }),
	mate(1, { state: "working", running_task: { id: "t-run" }, project }),
	mate(2, { queued: 2, project }),
];

const tasks = [
	task({ id: "t-run", prompt: "End to end tests of the cart", state: "running", started_at: NOW - 1140 }),
	task({ id: "t-next", prompt: "Expired coupon in the app", state: "queued" }),
	task({
		id: "t-ask",
		prompt: "Page size of the order list",
		state: "running",
		ask: { id: "q1", question: "Should the order list show 200 rows or 150?", options: [] },
	}),
	task({ id: "t-done", prompt: "Meta tags of the product pages", state: "done", finished_at: NOW - 600 }),
];

const entry = {
	id: "a1",
	kind: "question",
	crewmate_id: "c1",
	crewmate_name: "Nami",
	task_id: "t-ask",
	since: NOW - 420,
	age_s: 420,
	answer: { via: "crewmate_answer", ask_id: "q1", values: ["200", "150"] },
};

const server = crewBackend(crew, tasks, {
	crew_engine_status: { engines: [] },
	info: {
		version: "1.5.0",
		hostname: "harbor",
		caps: ["crewmate_status", "crew_run_events", "crew_side_answer"],
	},
	// The working crewmate has said something: it is working, not starting.
	crew_run_since: {
		events: [
			{
				crewmate_id: "c2",
				task_id: "t-run",
				seq: 1,
				ts: NOW - 30,
				ev: "crew_run",
				event: {
					type: "tool_started",
					call_id: "t1",
					tool: "Bash",
					verb: "run",
					summary: "bun run test cart",
				},
			},
		],
		more: false,
	},
	crew_attention: { entries: [entry] },
	fs_read: { data: "", truncated: false },
	chat_sessions: { sessions: [], more: false },
});

const team = {
	...crowdBackend,
	...starts,
	...server,
	crew_servers_list: [{ host: "atlas-crew@box", name: "harbor", admin: { target: "ubuntu@box" } }],
	// This computer has its own name and no crew, so no list of what waits either.
	host_call: (args: { cmd: string; args?: { host?: string } }) => {
		if (!args.args?.host && args.cmd === "crew_attention") return { entries: [] };
		if (!args.args?.host && args.cmd === "info")
			return { version: "1.5.0", hostname: "studio.local", caps: [] };
		if (!args.args?.host && args.cmd === "crew_host_start") return {};
		if (!args.args?.host && args.cmd === "pty_create") return {};
		// No repository to tell the crew about: a scene that draws the switch answers for itself.
		if (args.cmd === "mail_crew_sees") return { project: null };
		return server.host_call(args);
	},
	projects_list: crowdBackend.projects_list,
	agent_status_all: crowdBackend.agent_status_all,
	project_git_info: { url: repo },
	agent_mail: [],
	agent_names: [],
	agent_quiet: false,
};

export const alone = {
	backend: { ...crowdBackend, ...starts, crew_places: [], project_git_info: { url: repo } },
	setup: async () => {
		await crowded("project");
		// Read, and nobody on it: what the app has a moment after it starts for a person with no crew.
		const { crew: store } = await import("#lib/stores/crew.svelte.ts");
		store.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
	},
};

export const withTeam = {
	backend: team,
	setup: async () => {
		// What the app remembers of last time, so the server's tile has its place before the crew is read.
		docks.stripServers = [{ key: HOST, name: "harbor" }];
		await crowded("project");
		await bootCrew();
	},
};
