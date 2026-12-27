/** Pure view-model helpers of the project panel: the service rows, ports label and log tickers. */
import type { ProjectConfig, ProjectView, ServiceDef } from "#lib/api.ts";
import type { Service } from "#lib/stores/projects.svelte.ts";
import { byAttention } from "./panel.ts";
import { needsAttention } from "./serviceState.ts";

export type ServiceRow = Service & { def: ServiceDef | undefined };

/**
 * Rows of the grid, most urgent first: the live services while the stack is up, otherwise
 * the declared ones as stopped/disabled placeholders.
 */
export function serviceRows(defs: ServiceDef[], live: Service[] | undefined, running: boolean): ServiceRow[] {
	const byName: Record<string, ServiceDef> = Object.fromEntries(defs.map((s) => [s.name, s]));
	const rows =
		running && live?.length
			? live
			: defs.map((s): Service => ({
					name: s.name,
					state: s.enabled ? "stopped" : "disabled",
					exit_code: null,
					restarts: 0,
					note: null,
				}));
	return byAttention(rows).map((s) => {
		const d = byName[s.name];
		// A runner that predates named URLs sends none: the declared service says what it would serve.
		return {
			...s,
			port: s.port ?? d?.port,
			hostname: s.hostname ?? d?.hostname,
			url: s.url ?? d?.url,
			def: d,
		};
	});
}

/** An address that is a name (`web.shop.localhost`), not `localhost:<port>`. */
function isNamed(url: string | null | undefined): boolean {
	try {
		return !!url && new URL(url).hostname !== "localhost";
	} catch {
		return false;
	}
}

/**
 * The services of the project are reached by name. The `+100` port shift only explained why a worktree's ports moved, so
 * it is hidden then; it stays while any service still answers on `localhost:<port>`.
 */
export function hasNamedUrls(...lists: (readonly { url?: string | null }[] | undefined)[]): boolean {
	return lists.some((l) => l?.some((s) => isNamed(s.url)));
}

/** `:3000 :3001 … +2`: the first five enabled service ports. */
export function portsLabel(defs: ServiceDef[]): string {
	const ports = defs.flatMap((s) => (s.enabled && s.port ? [s.port] : []));
	if (!ports.length) return "";
	return `${ports
		.slice(0, 5)
		.map((x) => `:${x}`)
		.join(" ")}${ports.length > 5 ? ` +${ports.length - 5}` : ""}`;
}

/** Last non-marker log line of each of `names`, scanning `items` (oldest first) from the end. */
export function lastLines(
	items: readonly { name: string; line: string; mark?: unknown }[],
	names: string[],
): Record<string, string> {
	const want = new Set(names);
	const out: Record<string, string> = {};
	for (let i = items.length - 1; i >= 0 && want.size; i--) {
		const l = items[i];
		if (!l.mark && want.delete(l.name)) out[l.name] = l.line;
	}
	return out;
}

/** `a, b, c, d, +2`: up to four names of the stack being started. */
export function namesLabel(names: string[]): string {
	return `${names.slice(0, 4).join(", ")}${names.length > 4 ? `, +${names.length - 4}` : ""}`;
}

/**
 * What the panel shows. `services` and `loading`/`broken` never produce the "nothing to run" copy: the grid shows the
 * services, a config that is still loading says nothing, and a broken atlas.yaml is the banner's to explain.
 */
export type PanelEmpty = { kind: "services" | "loading" | "broken" | "nothing" | "empty-file" | "detected" };

export function emptyPanel(
	project: Pick<ProjectView, "config_source" | "error">,
	cfg: Pick<ProjectConfig, "services" | "detected"> | undefined,
	/** `project_config` failed and there is no config: without this the panel would stay "loading" for good. */
	failed = false,
): PanelEmpty {
	if (project.error) return { kind: "broken" };
	if (!cfg) return failed ? { kind: "nothing" } : { kind: "loading" };
	if (cfg.services.length) return { kind: "services" };
	if (project.config_source === "file") return { kind: "empty-file" };
	return { kind: cfg.detected ? "detected" : "nothing" };
}

/** What the top of the panel says. `up` of `total` counts what is meant to stay running. */
export interface Verdict {
	kind: "problem" | "starting" | "up" | "partial" | "stopped";
	/** Failed, hung or degraded services, most urgent first. */
	problems: ServiceRow[];
	up: number;
	total: number;
}

export function verdict(rows: ServiceRow[], running: boolean): Verdict {
	const meant = rows.filter((s) => s.state !== "disabled" && !s.deselected && !s.completed_ok);
	const problems = running ? rows.filter(needsAttention) : [];
	const up = meant.filter((s) => s.state === "running").length;
	const kind = !running
		? "stopped"
		: problems.length
			? "problem"
			: meant.some((s) => s.state === "starting")
				? "starting"
				: up === meant.length && up > 0
					? "up"
					: "partial";
	return { kind, problems, up, total: meant.length };
}

/** For each of `names`, its last error line, else its last line (markers skipped). */
export function explainingLines(
	items: readonly { name: string; line: string; level?: string | null; mark?: unknown }[],
	names: string[],
): Record<string, string> {
	const errors = lastLines(
		items.filter((l) => l.level === "error"),
		names,
	);
	return { ...lastLines(items, names), ...errors };
}
