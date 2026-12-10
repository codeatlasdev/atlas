/**
 * The audit's hash chain as the desktop shows it (R14, #711), kept pure: reading the `crew_audit_verify` and
 * `crew_audit_head` replies, and the owner-side pins.
 *
 * Every time the desktop syncs with a crew server it asks for the head (`seq` and hash) of the logs it shows and gives
 * back the heads it remembers; hostd answers whether each remembered line is still in its log with the same hash. A
 * log the server edited and re-chained, or cut short, no longer holds a pinned line: that is the only way anyone but
 * the server can tell (the chain alone cannot see its own tail). A pin that fails stays, so the warning stays until the
 * person accepts the new history.
 */
import { toast } from "@codeatlasdev/ui";
import { invoke } from "@tauri-apps/api/core";
import { m } from "#lib/i18n/m.ts";
import { appLocale } from "#lib/i18n/locale.svelte.ts";

/** `info.caps` entry of a server with the commands. */
export const AUDIT_CHAIN_CAP = "crew_audit_chain";

export function hasAuditChainCap(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(AUDIT_CHAIN_CAP);
}

/** A head this machine saw: line `seq` of `log` had `hash`. `seen` is unix seconds; `alerted` that a notification went out. */
export interface AuditPin {
	log: string;
	seq: number;
	hash: string;
	seen: number;
	alerted?: boolean;
}

export type PinStatus = "ok" | "changed" | "shorter" | "aged_out" | "no_log";

export interface ChainChange {
	log: string;
	seq: number;
	status: "changed" | "shorter";
	/** When this machine saw the line (unix seconds). */
	since: number;
	/** The first time this change is reported: the one that notifies. */
	fresh: boolean;
}

const KEY = (host: string) => `crew:audit-pins:${host}`;

export function loadPins(storage: Pick<Storage, "getItem"> | undefined, host: string): AuditPin[] {
	try {
		const v: unknown = JSON.parse(storage?.getItem(KEY(host)) ?? "[]");
		if (!Array.isArray(v)) return [];
		return v.filter(
			(p): p is AuditPin =>
				!!p &&
				typeof p.log === "string" &&
				typeof p.seq === "number" &&
				typeof p.hash === "string" &&
				typeof p.seen === "number",
		);
	} catch {
		return [];
	}
}

export function savePins(
	storage: Pick<Storage, "setItem"> | undefined,
	host: string,
	pins: AuditPin[],
): void {
	try {
		storage?.setItem(KEY(host), JSON.stringify(pins));
	} catch {
		// Private mode or a full disk: the pins are an extra, never a reason to fail a sync.
	}
}

/** The `crew_audit_head` arguments: the logs to take the head of, and every pin this machine holds for them. */
export function headArgs(logs: string[], pins: AuditPin[]) {
	return {
		logs,
		pins: pins.filter((p) => logs.includes(p.log)).map(({ log, seq, hash }) => ({ log, seq, hash })),
	};
}

interface HeadReply {
	heads: { log: string; seq: number; hash: string }[];
	pins: { log: string; seq: number; status: PinStatus }[];
}

function parseHead(reply: unknown): HeadReply | null {
	const r = reply as Partial<HeadReply> | undefined;
	if (!r || !Array.isArray(r.heads) || !Array.isArray(r.pins)) return null;
	const heads = r.heads.filter(
		(h) => h && typeof h.log === "string" && typeof h.seq === "number" && typeof h.hash === "string",
	);
	const pins = r.pins.filter(
		(p) => p && typeof p.log === "string" && typeof p.seq === "number" && typeof p.status === "string",
	);
	return { heads, pins };
}

/**
 * Fold a `crew_audit_head` reply into the pins. A log whose pin failed keeps that pin (the warning stays) and is
 * reported; a log whose pin held, or that had none, moves its pin to the new head. A log the server no longer has
 * loses its pin (a deleted crewmate is not a rewrite).
 */
export function applyHead(
	reply: unknown,
	pins: AuditPin[],
	nowSeconds: number,
): { pins: AuditPin[]; changes: ChainChange[] } {
	const head = parseHead(reply);
	if (!head) return { pins, changes: [] };
	const changes: ChainChange[] = [];
	const failed = new Set<string>();
	for (const p of head.pins) {
		if (p.status !== "changed" && p.status !== "shorter") continue;
		const pin = pins.find((x) => x.log === p.log && x.seq === p.seq);
		failed.add(p.log);
		changes.push({
			log: p.log,
			seq: p.seq,
			status: p.status,
			since: pin?.seen ?? nowSeconds,
			fresh: !pin?.alerted,
		});
	}
	let next = pins
		.filter((p) => !head.pins.some((r) => r.log === p.log && r.seq === p.seq && r.status === "no_log"))
		.map((p) =>
			changes.some((c) => c.log === p.log && c.seq === p.seq && c.fresh) ? { ...p, alerted: true } : p,
		);
	for (const h of head.heads) {
		if (failed.has(h.log)) continue;
		const old = next.find((p) => p.log === h.log);
		if (old && old.seq === h.seq && old.hash === h.hash) continue;
		next = [
			...next.filter((p) => p.log !== h.log),
			{ log: h.log, seq: h.seq, hash: h.hash, seen: nowSeconds },
		];
	}
	return { pins: next, changes };
}

/** The person accepted the new history: drop the failed pins, the next sync pins the current heads. */
export function acceptHistory(pins: AuditPin[], logs: string[]): AuditPin[] {
	return pins.filter((p) => !logs.includes(p.log));
}

export type ChainStatus = "ok" | "partial" | "broken" | "empty";

export interface ChainBreak {
	seq: number;
	successor?: number;
	reason: string;
	missing?: number[];
}

export interface ChainSegment {
	kind: string;
	from_seq: number;
	to_seq: number;
	lines: number;
	sealed_by?: number;
}

export interface LogReport {
	log: string;
	name: string | null;
	status: ChainStatus;
	lines: number;
	firstSeq: number | null;
	lastSeq: number | null;
	completeFromStart: boolean;
	breaks: ChainBreak[];
	segments: ChainSegment[];
}

export interface VerifyReply {
	logs: LogReport[];
	isolated: boolean;
	keysExposed: boolean;
}

/** The `crew_audit_verify` reply; a reply without logs (an older server) gives none. */
export function parseVerify(reply: unknown): VerifyReply {
	const r = reply as { logs?: unknown; isolated?: unknown; keys_exposed?: unknown } | undefined;
	const rows = Array.isArray(r?.logs) ? r.logs : [];
	const logs: LogReport[] = [];
	for (const row of rows as { log?: unknown; name?: unknown; report?: Record<string, unknown> }[]) {
		const rep = row?.report;
		if (!rep || typeof row.log !== "string" || typeof rep.status !== "string") continue;
		logs.push({
			log: row.log,
			name: typeof row.name === "string" ? row.name : null,
			status: rep.status as ChainStatus,
			lines: Number(rep.lines ?? 0),
			firstSeq: typeof rep.first_seq === "number" ? rep.first_seq : null,
			lastSeq: typeof rep.last_seq === "number" ? rep.last_seq : null,
			completeFromStart: rep.complete_from_start === true,
			breaks: Array.isArray(rep.breaks) ? (rep.breaks as ChainBreak[]) : [],
			segments: Array.isArray(rep.segments) ? (rep.segments as ChainSegment[]) : [],
		});
	}
	return { logs, isolated: r?.isolated === true, keysExposed: r?.keys_exposed === true };
}

/** The first line a person reads for one log. */
export function chainSummary(r: LogReport): string {
	switch (r.status) {
		case "ok":
			return r.completeFromStart
				? m.crew_settings_audit_chain_ok_from_start()
				: m.crew_settings_audit_chain_ok();
		case "partial": {
			const seg = r.segments.find((s) => s.kind === "unchained" && s.sealed_by === undefined);
			return m.crew_settings_audit_chain_partial({ from: seg?.from_seq ?? 0, to: seg?.to_seq ?? 0 });
		}
		case "broken":
			return m.crew_settings_audit_chain_broken({ seq: r.breaks[0]?.seq ?? 0 });
		default:
			return m.crew_settings_audit_chain_empty();
	}
}

/** The notification of a changed history. */
export function changeText(c: ChainChange, locale: string): { title: string; body: string } {
	const when = new Date(c.since * 1000).toLocaleString(locale);
	return {
		title: m.crew_settings_audit_chain_changed_title(),
		body: m.crew_settings_audit_chain_changed_body({ since: when }),
	};
}

/**
 * One sync of the pins (the store calls it, lazily): ask for the heads of `logs` and give back the ones this computer
 * remembers, keep what the server says, tell the person once about a history that changed. `null` when the server
 * could not be asked (a sync never fails for this).
 */
export async function syncAuditChain(
	key: string,
	logs: string[],
	call: (cmd: string, args: Record<string, unknown>) => Promise<unknown>,
): Promise<ChainChange[] | null> {
	let reply: unknown;
	try {
		reply = await call("crew_audit_head", headArgs(logs, loadPins(localStorage, key)));
	} catch {
		return null;
	}
	const { pins, changes } = applyHead(reply, loadPins(localStorage, key), Math.floor(Date.now() / 1000));
	savePins(localStorage, key, pins);
	for (const c of changes.filter((c) => c.fresh)) {
		const text = changeText(c, appLocale());
		toast.error(`${text.title}. ${text.body}`);
		void invoke("agent_notify", { title: text.title, body: text.body, sound: false }).catch(() => {});
	}
	return changes;
}

/** The person accepted a changed history: forget the pins of `logs`; the next sync pins the current heads. */
export function acceptAuditChain(key: string, logs: string[]): void {
	savePins(localStorage, key, acceptHistory(loadPins(localStorage, key), logs));
}
