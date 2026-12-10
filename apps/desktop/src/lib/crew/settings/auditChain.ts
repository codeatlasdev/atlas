/**
 * The audit's hash chain as the desktop shows it (R14, #711), kept pure: reading the `crew_audit_verify` and
 * `crew_audit_head` replies, and the owner-side pins.
 *
 * Every time the desktop syncs with a crew server it asks for the head (`seq` and hash) of the logs it shows and gives
 * back the heads it remembers; hostd answers whether each remembered line is still in its log with the same hash. A
 * log the server edited and re-chained, or cut short, no longer holds a pinned line: that is the only way anyone but
 * the server can tell (the chain alone cannot see its own tail). The server returns the raw lines from the pinned one
 * to the head and this computer checks them itself (`judgePins`): what the server says about the pins is never taken
 * on trust. A pin that fails stays, so the warning stays until the person accepts the new history.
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

export type PinStatus = "ok" | "changed" | "shorter" | "aged_out" | "too_long" | "no_log";

/**
 * A pinned line that is not provably in the server's log any more: `changed` (re-chained or edited), `shorter` (cut),
 * `aged_out` (older than anything the server keeps: retention, or a log rewritten from just past the pin), `too_long`
 * (more lines than a proof carries) or `key_changed` (another signing key than the one first seen).
 */
export interface ChainChange {
	log: string;
	seq: number;
	/** The pinned hash (empty for `key_changed`). */
	hash: string;
	status: "changed" | "shorter" | "aged_out" | "too_long" | "key_changed";
	/** The head the server reports now, what accepting would pin. */
	head?: { seq: number; hash: string };
	/** When this machine saw the line (unix seconds). */
	since: number;
	/** The first time this change is reported: the one that notifies. */
	fresh: boolean;
}

/** A history the person accepted, kept on this computer next to the pins. */
export interface AcceptedHistory {
	log: string;
	seq: number;
	hash: string;
	status: ChainChange["status"];
	head?: { seq: number; hash: string };
	at: number;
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

interface ProofLines {
	lines: string[];
	truncated: boolean;
}

interface HeadReply {
	heads: { log: string; seq: number; hash: string; key_id?: string }[];
	pins: { log: string; seq: number; status: PinStatus; proof?: ProofLines | null }[];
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

async function sha256Hex(text: string): Promise<string> {
	const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
	return Array.from(new Uint8Array(d), (b) => b.toString(16).padStart(2, "0")).join("");
}

function seqOf(line: string): number | null {
	try {
		const v: unknown = JSON.parse(line);
		const s = (v as { seq?: unknown } | null)?.seq;
		return typeof s === "number" && Number.isSafeInteger(s) ? s : null;
	} catch {
		return null;
	}
}

/**
 * What this computer decides from a proof, mirroring `atlas_core::audit_chain::check_proof`: `lines` are the raw lines
 * of the log from the pinned `seq` to the head; the pinned line must be there with the pinned hash, every next line
 * the next `seq` naming the hash of the one before it, and the last must be the head.
 */
export async function checkProof(
	pin: { seq: number; hash: string },
	proof: ProofLines | null | undefined,
	head: { seq: number; hash: string },
): Promise<"ok" | "changed" | "too_long"> {
	if (proof?.truncated) return "too_long";
	const lines = proof?.lines ?? [];
	if (!lines.length) return head.seq === pin.seq && head.hash === pin.hash ? "ok" : "changed";
	if (seqOf(lines[0]) !== pin.seq || (await sha256Hex(lines[0])) !== pin.hash) return "changed";
	let seq = pin.seq;
	let hash = pin.hash;
	for (const l of lines.slice(1)) {
		let prev: unknown;
		try {
			prev = (JSON.parse(l) as { prev_hash?: unknown } | null)?.prev_hash;
		} catch {
			return "changed";
		}
		if (seqOf(l) !== seq + 1 || (typeof prev === "string" && prev !== hash)) return "changed";
		seq += 1;
		hash = await sha256Hex(l);
	}
	return seq === head.seq && hash === head.hash ? "ok" : "changed";
}

/**
 * The reply with every pin's status decided here: `no_log` and `aged_out` are the server's to say (nothing to check),
 * the rest comes from the lines it returned. A server that answers `ok` without lines that prove it is `changed`.
 */
export async function judgePins(reply: unknown, pins: AuditPin[]): Promise<unknown> {
	const head = parseHead(reply);
	if (!head) return reply;
	const judged = await Promise.all(
		head.pins.map(async (p) => {
			const h = head.heads.find((x) => x.log === p.log);
			const pin = pins.find((x) => x.log === p.log && x.seq === p.seq);
			if (p.status === "no_log" || p.status === "aged_out" || !h || !pin) return p;
			if (h.seq < pin.seq) return { ...p, status: "shorter" as const };
			return { ...p, status: await checkProof(pin, p.proof, h) };
		}),
	);
	return { ...head, pins: judged };
}

/** The signing key against the one first seen on this server: `first` (nothing stored yet), `same`, `changed`. */
export function keyState(
	stored: string | null,
	keyId: string | undefined,
): "none" | "first" | "same" | "changed" {
	if (!keyId) return "none";
	if (!stored) return "first";
	return stored === keyId ? "same" : "changed";
}

const KEY_ID = (host: string) => `crew:audit-key:${host}`;
const KEY_ALERTED = (host: string) => `crew:audit-key-alerted:${host}`;

/** Fold a `crew_audit_head` reply, judged by `judgePins`, into the pins. */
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
		if (p.status === "ok" || p.status === "no_log") continue;
		const pin = pins.find((x) => x.log === p.log && x.seq === p.seq);
		const h = head.heads.find((x) => x.log === p.log);
		failed.add(p.log);
		changes.push({
			log: p.log,
			seq: p.seq,
			hash: pin?.hash ?? "",
			status: p.status,
			head: h && { seq: h.seq, hash: h.hash },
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

/** What went wrong with a pin, for the person who is asked to accept it. */
export function changeStatusLabel(status: ChainChange["status"]): string {
	switch (status) {
		case "changed":
			return m.crew_settings_audit_chain_status_changed();
		case "shorter":
			return m.crew_settings_audit_chain_status_shorter();
		case "aged_out":
			return m.crew_settings_audit_chain_status_aged_out();
		case "too_long":
			return m.crew_settings_audit_chain_status_too_long();
		default:
			return m.crew_settings_audit_chain_status_key_changed();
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
 * remembers, check what the server returns, tell the person once about a history that changed. `null` when the server
 * could not be asked (a sync never fails for this). The signing key is pinned too: another key is a change.
 */
export async function syncAuditChain(
	key: string,
	logs: string[],
	call: (cmd: string, args: Record<string, unknown>) => Promise<unknown>,
): Promise<ChainChange[] | null> {
	let reply: unknown;
	const known = loadPins(localStorage, key);
	try {
		reply = await call("crew_audit_head", headArgs(logs, known));
	} catch {
		return null;
	}
	const now = Math.floor(Date.now() / 1000);
	const { pins, changes } = applyHead(await judgePins(reply, known), loadPins(localStorage, key), now);
	savePins(localStorage, key, pins);
	const keyId = parseHead(reply)?.heads.find((h) => typeof h.key_id === "string")?.key_id;
	const stored = localStorage.getItem(KEY_ID(key));
	const state = keyState(stored, keyId);
	if (state === "first" && keyId) localStorage.setItem(KEY_ID(key), keyId);
	if (state === "changed" && keyId) {
		const alerted = localStorage.getItem(KEY_ALERTED(key)) === keyId;
		changes.push({ log: "key", seq: 0, hash: "", status: "key_changed", since: now, fresh: !alerted });
		localStorage.setItem(KEY_ALERTED(key), keyId);
	}
	for (const c of changes.filter((c) => c.fresh)) {
		const text = changeText(c, appLocale());
		toast.error(`${text.title}. ${text.body}`);
		void invoke("agent_notify", { title: text.title, body: text.body, sound: false }).catch(() => {});
	}
	return changes;
}

const ACCEPTED = (host: string) => `crew:audit-accepted:${host}`;

export function loadAccepted(host: string): AcceptedHistory[] {
	try {
		const v: unknown = JSON.parse(localStorage.getItem(ACCEPTED(host)) ?? "[]");
		return Array.isArray(v) ? (v as AcceptedHistory[]) : [];
	} catch {
		return [];
	}
}

/**
 * The person confirmed `changes`: the server records who accepted them (`crew_audit_accept`; a server that cannot is
 * not accepted and the pins stay), then this computer forgets the failed pins (the next sync pins the current heads)
 * and keeps what it accepted.
 */
export async function acceptAuditChain(
	key: string,
	changes: ChainChange[],
	call: (cmd: string, args: Record<string, unknown>) => Promise<unknown>,
): Promise<void> {
	await Promise.all(
		changes
			.filter((c) => c.status !== "key_changed" && c.head)
			.map((c) =>
				call("crew_audit_accept", {
					log: c.log,
					seq: c.seq,
					hash: c.hash,
					new_seq: c.head?.seq,
					new_hash: c.head?.hash,
				}),
			),
	);
	const logs = changes.map((c) => c.log);
	savePins(localStorage, key, acceptHistory(loadPins(localStorage, key), logs));
	if (changes.some((c) => c.status === "key_changed")) localStorage.removeItem(KEY_ID(key));
	const at = Math.floor(Date.now() / 1000);
	const kept = [
		...changes.map(({ log, seq, hash, status, head }) => ({ log, seq, hash, status, head, at })),
		...loadAccepted(key),
	].slice(0, 50);
	try {
		localStorage.setItem(ACCEPTED(key), JSON.stringify(kept));
	} catch {
		// Same as the pins: an extra, never a reason to fail.
	}
}
