import type { ServiceDef } from "#lib/api.ts";
import { m } from "#lib/i18n/m.ts";

/**
 * What a runner service state means for the panel. One place for the strings the runner sends
 * (`ServiceState::name` in Rust): `unhealthy` (process alive, liveness probe not answering) and
 * `degraded` (liveness passes, `ready` probe fails or the same error keeps repeating) sit between
 * `running` and `failed`, so every counter, banner and button asks here instead of comparing strings.
 */

/** The fields of the runner's `service_json` that classification reads. */
export interface StateRow {
	state: string;
	note?: string | null;
	/** The runner's id for `note` and the values behind it; a runner that predates them sends neither. */
	note_code?: string | null;
	note_args?: Record<string, unknown> | null;
	exit_code?: number | null;
	probe_error?: string | null;
	unhealthy_since?: number | null;
	unhealthy_misses?: number | null;
}

/** Green: up and answering, ready probe (when there is one) included. */
export const isGreen = (s: Pick<StateRow, "state">): boolean => s.state === "running";

/** A process is alive: restart/stop make sense, and its log ticker is live. */
export const isAlive = (s: Pick<StateRow, "state">): boolean =>
	s.state === "running" || s.state === "starting" || s.state === "degraded" || s.state === "unhealthy";

/** Failed, hung or degraded: something a human should look at. */
export const needsAttention = (s: Pick<StateRow, "state">): boolean =>
	s.state === "failed" || s.state === "unhealthy" || s.state === "degraded";

/** Reasons this app says in its own language, by the runner's code; any other shows as the runner wrote it. */
const REASONS: Record<string, (args: never) => string> = {
	"sched.exited": () => m.panel_reason_exited(),
	"sched.exited_error": () => m.panel_reason_exited_error(),
	"sched.gave_up": (a: { attempts: number }) => m.panel_reason_gave_up(a),
	"sched.dependency_failed": (a: { dep: string }) => m.panel_reason_dependency_failed(a),
	"sched.start_timeout_port": (a: { port: number; secs: number }) => m.panel_reason_timeout_port(a),
	"sched.start_timeout_log": (a: { secs: number }) => m.panel_reason_timeout_log(a),
	"sched.start_timeout_health": (a: { url: string; secs: number }) => m.panel_reason_timeout_health(a),
	"docker.daemon_down": () => m.panel_reason_docker_down(),
	"docker.not_found": () => m.panel_reason_docker_missing(),
	"spawn.empty_command": () => m.panel_reason_empty_command(),
	"spawn.failed": (a: { command: string; dir: string; error: string }) => m.panel_reason_spawn_failed(a),
};

function note(s: StateRow): string | null {
	const code = s.note_code ?? "";
	return Object.hasOwn(REASONS, code) ? REASONS[code]((s.note_args ?? {}) as never) : (s.note ?? null);
}

/** Failed only because no Docker daemon can be used: the panel says it once, with one way to try again. */
export const lacksDocker = (s: StateRow): boolean =>
	s.state === "failed" &&
	(s.note_code === "docker.daemon_down" ||
		s.note_code === "docker.not_found" ||
		s.note_code === "docker.permission");

/** The rows that wait on Docker, and the problems that are still their own (not merely waiting on those). */
export function splitDocker<T extends StateRow & { name: string }>(
	problems: T[],
): { docker: T[]; others: T[] } {
	const docker = problems.filter(lacksDocker);
	const down = new Set(docker.map((s) => s.name));
	// In topological order or not: keep adding until nothing new depends on the ones already down.
	for (let grew = down.size > 0; grew;) {
		grew = false;
		for (const s of problems) {
			if (
				!down.has(s.name) &&
				s.note_code === "sched.dependency_failed" &&
				down.has(String(s.note_args?.dep))
			) {
				down.add(s.name);
				grew = true;
			}
		}
	}
	return { docker, others: problems.filter((s) => !down.has(s.name)) };
}

/**
 * Whether to offer the service to a browser. Known HTTP (the config says so): yes. Known not HTTP (the kinds that
 * draw the database and cache icons): no. A port that says neither stays offered: most are web servers.
 */
export const offersBrowser = (d: Pick<ServiceDef, "target" | "http" | "kind">): boolean =>
	d.target?.how === "browser" && (!!d.http || (d.kind !== "database" && d.kind !== "cache"));

/**
 * The card banner: why the service needs attention, or null. `now` (ms) is injectable so the
 * "for Ns" text is deterministic.
 */
export function problemText(s: StateRow, now: number = Date.now()): string | null {
	switch (s.state) {
		case "failed":
			return (
				note(s) ??
				(s.exit_code != null ? m.panel_problem_exit({ code: s.exit_code }) : m.panel_problem_start())
			);
		case "unhealthy": {
			const seconds =
				s.unhealthy_since != null ? Math.max(0, Math.floor((now - s.unhealthy_since * 1000) / 1000)) : 0;
			return s.unhealthy_misses != null
				? m.panel_problem_silent_missed({ seconds, misses: s.unhealthy_misses })
				: m.panel_problem_silent({ seconds });
		}
		case "degraded":
			return s.probe_error ?? note(s) ?? m.panel_problem_degraded();
		default:
			return null;
	}
}
