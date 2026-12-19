/**
 * CPU, disk and heavy-job limits of a crew server and of its crewmates (cap `crew_resources`, #710): the words and the
 * commands the desktop sends. hostd decides which limit applies (the crewmate's, else its group's, else the server's) and
 * whether the machine can apply it at all (`applies`).
 */
import { hostCall } from "#lib/host.ts";

export const RESOURCES_CAP = "crew_resources";

/** Whether a crew server's `info.caps` has CPU, disk and heavy-job limits. */
export function hasResources(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(RESOURCES_CAP);
}

/** The setting a limit came from. */
export type Source = "crewmate" | "group" | "server" | "built_in";

export interface Sourced<T> {
	value: T;
	source: Source;
}

/** Whether the server can apply one kind of limit, and why not. */
export interface Control {
	available: boolean;
	reason?: string;
	device?: string;
}

export interface Applies {
	cpu: Control;
	io: Control;
	heavy: { available: boolean };
}

export interface ServerResources {
	defaults: {
		agent_cpu_max_pct?: number;
		agent_io_read_bps_max?: number;
		agent_io_write_bps_max?: number;
		agent_heavy_hold_minutes?: number;
	};
	applies: Applies;
	heavy_hold_minutes: Sourced<number>;
}

export interface CrewmateResources {
	limits: {
		cpu_max_pct?: Sourced<number>;
		io_read_bps_max?: Sourced<number>;
		io_write_bps_max?: Sourced<number>;
		heavy_hold_minutes: Sourced<number>;
		memory_max?: Sourced<number>;
	};
	wall_minutes_per_task?: number;
	applies: Applies;
	now?: {
		cpu_usage_s: number;
		cpu_throttled_s: number;
		throttled_share: number;
		memory_current: number;
		memory_peak: number;
		oom_kills: number;
		io: { dev: string; read_bytes: number; write_bytes: number }[];
	};
}

/** What a save carries: an absent field is left as it is, `0` takes a CPU or disk cap off, `-1` takes the hold off. */
export interface Patch {
	cpu_max_pct?: number;
	io_read_bps_max?: number;
	io_write_bps_max?: number;
	heavy_hold_minutes?: number;
}

const MB = 1024 * 1024;

/** Cores to percent of one core, the unit hostd takes. An empty box is `0`: no cap. */
export function coresToPct(text: string): number | null {
	const t = text.trim();
	if (t === "") return 0;
	const n = Number(t.replace(",", "."));
	return Number.isFinite(n) && n >= 0 ? Math.round(n * 100) : null;
}

export function pctToCores(pct: number | undefined): string {
	return pct === undefined ? "" : String(Math.round(pct) / 100);
}

/** MB per second to bytes per second. An empty box is `0`: no cap. */
export function mbToBps(text: string): number | null {
	const t = text.trim();
	if (t === "") return 0;
	const n = Number(t.replace(",", "."));
	return Number.isFinite(n) && n >= 0 ? Math.round(n * MB) : null;
}

export function bpsToMb(bps: number | undefined): string {
	return bps === undefined ? "" : String(Math.round((bps / MB) * 10) / 10);
}

/** Minutes of a heavy job's hold: an empty box takes the setting off (`-1`), `0` is no limit. */
export function holdFromText(text: string): number | null {
	const t = text.trim();
	if (t === "") return -1;
	const n = Number(t);
	return Number.isInteger(n) && n >= 0 && n <= 1440 ? n : null;
}

/** hostd's reason when crewmates do not run as users of their own (no spawn helper): the case the app explains itself. */
export function isOneUser(reason: string | undefined): boolean {
	return reason !== undefined && /no spawn helper/i.test(reason);
}

/** The share of the time a crewmate's CPU limit slowed it, as a whole percent. */
export function slowedPercent(share: number): number {
	return Math.round(share * 100);
}

/** The server's limits, `null` from a hostd that has none (no `crew_resources` in its caps). */
export async function loadServerResources(hostKey: string): Promise<ServerResources | null> {
	const { caps } = await hostCall<{ caps?: unknown }>("info", { host: hostKey });
	if (!hasResources(caps)) return null;
	return hostCall<ServerResources>("crew_resources_get", { host: hostKey });
}

export function loadCrewmateResources(hostKey: string, id: string): Promise<CrewmateResources> {
	return hostCall<CrewmateResources>("crewmate_resources", { host: hostKey, id });
}

export async function saveServerResources(hostKey: string, p: Patch): Promise<ServerResources> {
	return hostCall<ServerResources>("crew_resources_set", {
		host: hostKey,
		agent_cpu_max_pct: p.cpu_max_pct,
		agent_io_read_bps_max: p.io_read_bps_max,
		agent_io_write_bps_max: p.io_write_bps_max,
		agent_heavy_hold_minutes: p.heavy_hold_minutes,
	});
}

export async function saveCrewmateLimits(hostKey: string, id: string, p: Patch): Promise<void> {
	await hostCall("crewmate_limits_set", { host: hostKey, id, ...p });
}
