/** The project panel's gallery scenes (`scenes/panel-*.ts`): one project, its services and what the runner said. */
import views from "#lib/__fixtures__/project-views.json";
import { metrics } from "#lib/panel/metrics.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { scene } from "./scene.ts";
import { backend } from "./scenes/common.ts";

const APPS = ["api", "banco", "pagamentos", "web", "worker"];

/** What the runner of a started project said: states, its last lines and three minutes of samples. */
/** A project whose Docker is off: the database says so, what waits for it is blocked. */
const NO_DOCKER: Record<string, { code: string; args: Record<string, unknown>; note: string }> = {
	banco: { code: "docker.daemon_down", args: {}, note: "Docker is not running" },
	api: { code: "sched.dependency_failed", args: { dep: "banco" }, note: "dependency banco failed" },
};

function seedLive(names: string[], failed: (name: string) => boolean, docker: boolean) {
	store.live.loja = {
		services: names.map((name, i) => ({
			name,
			state: failed(name) ? "failed" : "running",
			exit_code: failed(name) ? 1 : null,
			restarts: 0,
			note: failed(name) ? ((docker && NO_DOCKER[name]?.note) || "exited with error") : null,
			note_code: failed(name) ? ((docker && NO_DOCKER[name]?.code) || "sched.exited_error") : null,
			note_args: failed(name) ? ((docker && NO_DOCKER[name]?.args) || {}) : null,
			cpu: failed(name) ? null : 1 + i,
			mem_mb: failed(name) ? null : 42 + i,
		})),
		mode: "runner",
		version: "1.5.0",
		tunnel: null,
		events: [],
		operation: null,
		logRev: 1,
	} as never;
	store.logs("loja").push(
		names.map((name) => ({
			name,
			line: failed(name) ? SAID.failed : SAID.fine,
			level: failed(name) ? "error" : "info",
			seq: 0,
			ts: 0,
		})) as never,
	);
	for (let t = 180_000; t >= 0; t -= 3000) metrics.sample(Date.now() - t);
}

/** The last line of each service: what the runner sends as events, which no command answers. */
const SAID = { fine: "GET /api/orders 200 in 17ms", failed: "connection refused at 127.0.0.1:5432" };

export function panel(kind: "failed" | "running" | "broken" | "twenty" | "docker") {
	const extra = kind === "twenty" ? Array.from({ length: 15 }, (_, i) => `servico-${i + 1}`) : [];
	// A file that does not load gives no config, so no services either.
	const names = kind === "broken" ? [] : [...APPS, ...extra];
	const failed = (name: string) =>
		kind === "docker" ? name in NO_DOCKER : (kind === "failed" || kind === "twenty") && name === "pagamentos";
	const defs = names.map((name, i) => ({
		name,
		kind: name === "web" ? "web" : name === "worker" ? "worker" : name === "banco" ? "database" : "api",
		enabled: true,
		port: 24310 + i,
		hostname: null,
		url: null,
		target:
			name === "banco"
				? { how: "copy", url: `postgresql://localhost:${24310 + i}` }
				: { how: "browser", url: `http://localhost:${24310 + i}` },
		open_key: null,
		http: name === "web",
		command: "bun dev",
		dir: null,
		depends_on: name === "api" ? ["banco"] : [],
	}));
	const running = kind !== "broken";
	const project = {
		...views.detected,
		id: "loja",
		name: "loja-orbita",
		root: "/projects/loja-orbita",
		branch: "main",
		running,
		config_source: "file",
		error: running ? null : "atlas.yaml: services.web.porta: unknown field (did you mean 'port'?)",
	};

	const config = {
		name: "loja-orbita",
		services: defs,
		actions: [],
		setup: { command: "bun install", when: "lockfile", auto: false },
		detected: null,
	};

	return scene({
		component: () => import("#lib/panel/Panel.svelte"),
		props: { project },
		backend: {
			...backend,
			projects_list: [project],
			project_config: config,
			"gallery:events": SAID,
			setup_run: { ok: true, skipped: false },
			config_read: { text: "services:\n  web:\n    porta: 3000\n", path: "/projects/loja-orbita/atlas.yaml" },
			config_validate: [{ path: "services.web.porta", message: "unknown field (did you mean 'port'?)" }],
			setup_status: { status: null, output: "" },
			reveal: null,
			host_call: null,
			start: null,
			service_cmd: null,
		},
		setup: () => {
			store.projects = [project as never];
			store.configs.loja = config as never;
			if (running) seedLive(names, failed, kind === "docker");
		},
	});
}
