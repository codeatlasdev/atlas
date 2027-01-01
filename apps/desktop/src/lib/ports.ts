/** The ports of a worktree: what its terminals listen on, joined with the services of its atlas.yaml. */
import { invoke } from "@tauri-apps/api/core";
import type { ServiceDef } from "#lib/api.ts";
import { dedupeBy, joinDistinct } from "#lib/dedupe.ts";
import { host } from "#lib/host.ts";
import { ws, type Worktree } from "#lib/stores/workspace.svelte.ts";

export interface ListeningPort {
	port: number;
	pid: number;
	command: string;
}

export interface PortRow {
	port: number;
	/** The atlas.yaml service that owns this port, if any. */
	service: string | null;
	/** `node (4242)` for a port found in a terminal's process tree; null for a service the runner started. */
	process: string | null;
}

/** A service state that means the process is up (runner `service_json`). */
const UP = new Set(["running"]);

/**
 * The ports to list: every port a terminal of the worktree listens on (named after the service that declares it in
 * atlas.yaml), plus the declared port of each service that is running but not seen in a terminal (`atlas dev` starts
 * services outside the terminals, so their ports are never in the process trees).
 */
export function portRows(
	listening: readonly ListeningPort[],
	defs: readonly ServiceDef[],
	running: readonly { name: string; state: string }[],
): PortRow[] {
	const owner = new Map<number, string>();
	for (const d of defs) if (d.port && (d.enabled || !owner.has(d.port))) owner.set(d.port, d.name);
	// Two processes on one port (IPv4 and IPv6) are one row that names both.
	const rows: PortRow[] = dedupeBy<PortRow>(
		listening.map((p) => ({
			port: p.port,
			service: owner.get(p.port) ?? null,
			process: p.command ? `${p.command} (${p.pid})` : null,
		})),
		(r) => r.port,
		(a, b) => ({ ...a, process: joinDistinct(a.process ?? "", b.process ?? "") || null }),
	);
	const seen = new Set(rows.map((r) => r.port));
	const up = new Set(running.filter((s) => UP.has(s.state)).map((s) => s.name));
	for (const d of defs)
		if (d.port && up.has(d.name) && !seen.has(d.port)) {
			seen.add(d.port);
			rows.push({ port: d.port, service: d.name, process: null });
		}
	return rows.sort((a, b) => a.port - b.port);
}

/** What listens now: in the process trees of the worktree's terminals, or, on an SSH host, anywhere on it. */
export async function readPorts(at: Worktree): Promise<ListeningPort[]> {
	if (at.hostId) {
		const r = await host.exec(at.path, ["sh", "-c", "ss -Hltnp 2>/dev/null"]);
		if (r.code !== 0) throw r.stderr.trim() || `ss: exit ${r.code}`;
		return r.stdout
			.split("\n")
			.map((l) => {
				const port = Number(l.split(/\s+/)[3]?.split(":").pop());
				const cmd = l.match(/users:\(\("([^"]+)",pid=(\d+)/);
				return { port, pid: Number(cmd?.[2] ?? 0), command: cmd?.[1] ?? "" };
			})
			.filter((p) => p.port > 0);
	}
	// A terminal opened since the last sync is not in `ws.ptys` yet.
	await ws.syncPtys();
	const pids = Object.values(ws.ptys)
		.filter((p) => p.scope.worktree_id === at.id && p.pid)
		.map((p) => p.pid!);
	return pids.length ? await invoke<ListeningPort[]>("listening_ports", { pids }) : [];
}
