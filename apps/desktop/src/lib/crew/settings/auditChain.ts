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

/**
 * `more` is not a failure: the sync proved the pin part of the way (`next`, the line it got to, is the pin from now on)
 * or has to wait for another log to be proven first (no `next`).
 */
export type PinStatus = "ok" | "changed" | "shorter" | "aged_out" | "too_long" | "no_log" | "more";

/**
 * A pinned line that is not provably in the server's log any more: `changed` (re-chained or edited), `shorter` (cut),
 * `aged_out` (older than anything the server keeps: retention, or a log rewritten from just past the pin), `too_long`
 * (more lines than a proof carries), `key_changed` (another signing key than the one first seen) or `contradicted` (the
 * crew log says the crewmate was deleted while its log was still there: someone wrote that line).
 */
export interface ChainChange {
	log: string;
	seq: number;
	/** The pinned hash (empty for `key_changed`). */
	hash: string;
	status: "changed" | "shorter" | "aged_out" | "too_long" | "key_changed" | "contradicted";
	/** The head the server reports now, what accepting would pin. */
	head?: { seq: number; hash: string };
	/** For `key_changed`: the key the server signs with now. */
	keyId?: string;
	/**
	 * For `contradicted`: the deletion line of the crew log that is accepted (its `seq` and hash). The row's `seq`/`hash`
	 * (and `head`) are the pin this computer holds of the crewmate's log: it is what the server records the acceptance
	 * against, and accepting never replaces it.
	 */
	line?: { seq: number; hash: string };
	/** When this machine saw the line (unix seconds). */
	since: number;
	/** The first time this change is reported: the one that notifies. */
	fresh: boolean;
}

/**
 * A pin dropped because the crew log says the crewmate was deleted: a notice, not an alert (nothing to accept).
 * `unproven`: the deletion names a later line of the log than the pinned one, so lines this computer never checked
 * went with it.
 */
export interface ChainNotice {
	log: string;
	unproven: boolean;
	/** Unix seconds. */
	at: number;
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

/** The most pins one `crew_audit_head` answers (hostd's bound): a computer with more asks in batches. */
export const PIN_BATCH = 64;
/** The most pages of a proof read for one pin in one sync (a page is at most 400 lines). */
const MAX_PAGES = 32;
/** The most bytes of proof read for one pin in one sync: past it the pin is `too_long`. */
const MAX_PROOF_BYTES = 8 * 1024 * 1024;
/** The most bytes of proof read in one sync across all logs: the logs not done by then go to `more`. */
const MAX_SYNC_BYTES = 32 * 1024 * 1024;
/** A page carries at most this many lines or bytes: a shorter one that says there is more is no progress. */
const PAGE_LINES = 400;
const PAGE_BYTES = 256 * 1024;
/** A log in `more` this many syncs running, or this long, or not catching up, is called behind. */
const BEHIND_AFTER_SYNCS = 3;
const BEHIND_AFTER_SECS = 86_400;

/**
 * The `crew_audit_head` arguments: the head of every log (`all`, so every log is pinned on every sync) and the pins
 * of `batch`. The next batches ask for the heads of the logs they carry.
 */
export function headArgs(batch: AuditPin[], first: boolean) {
	const pins = batch.map(({ log, seq, hash }) => ({ log, seq, hash }));
	return first ? { all: true, pins } : { logs: [...new Set(pins.map((p) => p.log))], pins };
}

interface ProofLines {
	lines: string[];
	truncated: boolean;
}

interface HeadReply {
	heads: { log: string; seq: number; hash: string; key_id?: string }[];
	pins: {
		log: string;
		seq: number;
		status: PinStatus;
		proof?: ProofLines | null;
		/** `more`: the line this computer proved up to. */
		next?: { seq: number; hash: string };
		/** `no_log`: lines this computer never checked went with the deleted log. */
		unproven?: boolean;
	}[];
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

/** One step of checking a pin: decided, or good so far and the next page starts at this line. */
export type Step = { status: PinStatus } | { more: { seq: number; hash: string } };

/**
 * What this computer decides from a page of a proof, mirroring `atlas_core::audit_chain::check_proof`: `lines` are
 * the raw lines of the log from the pinned `seq` onward; the pinned line must be there with the pinned hash, every
 * next line the next `seq` naming the hash of the one before it (never without that link after a chained line), and
 * the line at the head's `seq` must be the head (lines after it are not looked at). A page the server says has more
 * that is good but stops short is `more`; one that gets nowhere is `too_long`.
 */
export async function checkProof(
	pin: { seq: number; hash: string },
	proof: ProofLines | null | undefined,
	head: { seq: number; hash: string },
): Promise<Step> {
	const lines = proof?.lines ?? [];
	const truncated = proof?.truncated === true;
	if (!lines.length) {
		return {
			status: truncated ? "too_long" : head.seq === pin.seq && head.hash === pin.hash ? "ok" : "changed",
		};
	}
	if (seqOf(lines[0]) !== pin.seq || (await sha256Hex(lines[0])) !== pin.hash) return { status: "changed" };
	let seq = pin.seq;
	let hash = pin.hash;
	let chained = linkOf(lines[0]) !== undefined;
	for (const l of lines.slice(1)) {
		if (seq >= head.seq) break;
		const link = linkOf(l);
		if (seqOf(l) !== seq + 1 || link === null || (link !== undefined && link !== hash)) {
			return { status: "changed" };
		}
		// A line with no link after one that has it: someone took the link off.
		if (link === undefined && chained) return { status: "changed" };
		chained = link !== undefined;
		seq += 1;
		hash = await sha256Hex(l);
	}
	if (seq === head.seq) return { status: hash === head.hash ? "ok" : "changed" };
	// Only a full page counts: a server that answers a few lines at a time, saying there is more, would keep a pin
	// from ever reaching the tail, so a short page is no progress.
	const full = lines.length >= PAGE_LINES || lines.reduce((n, l) => n + l.length, 0) >= PAGE_BYTES;
	if (truncated && full && seq > pin.seq && seq < head.seq) return { more: { seq, hash } };
	return { status: truncated ? "too_long" : "changed" };
}

/** `prev_hash` of a line: the hash, `undefined` when it has none, `null` when the line does not read. */
function linkOf(line: string): string | undefined | null {
	try {
		const v = (JSON.parse(line) as { prev_hash?: unknown } | null)?.prev_hash;
		return typeof v === "string" ? v : undefined;
	} catch {
		return null;
	}
}

/**
 * What this computer decides about one pin it sent, mirroring `atlas_core::audit_chain::judge_pin`: a pin the server
 * left out of its answer, or gave no head for, is `changed` (a server that wants a pin to vanish only has to leave it
 * out); `no_log` and `aged_out` are returned as they are (see `deletedIn`), the rest comes from the lines.
 */
export async function judgePin(
	pin: { seq: number; hash: string },
	server: PinStatus | undefined,
	head: { seq: number; hash: string } | undefined,
	proof: ProofLines | null | undefined,
): Promise<Step> {
	if (!server) return { status: "changed" };
	if (server === "no_log") return { status: "no_log" };
	if (!head) return { status: "changed" };
	if (server === "aged_out") return { status: "aged_out" };
	if (head.seq < pin.seq) return { status: "shorter" };
	return checkProof(pin, proof, head);
}

/**
 * Whether the lines of the crew-wide log (checked against its pin, only up to the head: what comes after was never
 * proven) say crewmate `id` was deleted after the line `pin` names: the line carries the last line of that crewmate's
 * own log (`audit_head`), which must be the pinned line or a later one. Mirrors `atlas_core::audit_chain::deleted_in`.
 */
export function deletedIn(
	lines: string[],
	id: string,
	pin: { seq: number; hash: string },
	headSeq: number,
): boolean {
	return deletionHead(lines, id, pin, headSeq) !== null;
}

/**
 * `deletedIn`, and the `seq` of the last line of the crewmate's log that the deletion names (`audit_head`): when it is
 * later than the pinned line, lines this computer never checked went with the log.
 */
export function deletionHead(
	lines: string[],
	id: string,
	pin: { seq: number; hash: string },
	headSeq: number,
): number | null {
	for (const l of lines) {
		try {
			const v = JSON.parse(l) as {
				kind?: unknown;
				id?: unknown;
				seq?: unknown;
				audit_head?: { seq?: unknown; hash?: unknown } | null;
			} | null;
			if (v?.kind !== "crewmate_deleted" || v.id !== id) continue;
			if (typeof v.seq !== "number" || v.seq > headSeq) continue;
			const q = v.audit_head?.seq;
			if (typeof q !== "number") continue;
			if (q > pin.seq || (q === pin.seq && v.audit_head?.hash === pin.hash)) return q;
		} catch {
			continue;
		}
	}
	return null;
}

/** The `crewmate_deleted` lines of `lines` numbered at or before `provenSeq`: the part of the crew log that was proven. */
export function provenDeletions(lines: string[], provenSeq: number): string[] {
	return lines.filter((l) => {
		try {
			const v = JSON.parse(l) as {
				kind?: unknown;
				seq?: unknown;
				audit_head?: { seq?: unknown } | null;
			} | null;
			return (
				v?.kind === "crewmate_deleted" &&
				typeof v.audit_head?.seq === "number" &&
				typeof v.seq === "number" &&
				v.seq <= provenSeq
			);
		} catch {
			return false;
		}
	});
}

/**
 * The logs the judged pins left in `more`, with how long and for how many syncs, and which of them are behind (the
 * chip). A log that is no longer in `more` has caught up and drops out.
 */
export function updateBehind(
	before: BehindRec[],
	judged: { log: string; status: string; gap?: number }[],
	now: number,
): { recs: BehindRec[]; shown: BehindLog[]; fresh: BehindLog[] } {
	const recs: BehindRec[] = [];
	const shown: BehindLog[] = [];
	const fresh: BehindLog[] = [];
	for (const p of judged.filter((p) => p.status === "more" && p.gap !== undefined)) {
		const prior = before.find((b) => b.log === p.log);
		const rec: BehindRec = {
			log: p.log,
			since: prior?.since ?? now,
			syncs: (prior?.syncs ?? 0) + 1,
			gap: p.gap ?? 0,
			alerted: prior?.alerted,
		};
		if (isBehind(rec.syncs, rec.since, now, rec.gap, prior?.gap)) {
			shown.push({ log: rec.log, gap: rec.gap });
			// Told once, when it first becomes behind: a chip alone never reaches anyone who is not looking.
			if (!rec.alerted) fresh.push({ log: rec.log, gap: rec.gap });
			rec.alerted = true;
		}
		recs.push(rec);
	}
	return { recs, shown, fresh };
}

/** Mirrors `atlas_core::audit_chain::is_behind`. */
export function isBehind(syncs: number, since: number, now: number, gap: number, prevGap?: number): boolean {
	return (
		syncs >= BEHIND_AFTER_SYNCS ||
		now - since > BEHIND_AFTER_SECS ||
		(syncs >= 2 && prevGap !== undefined && gap >= prevGap)
	);
}

/**
 * The reply with the status of every pin in `pins` decided here and never taken from the server: one entry for each
 * pin sent (a missing answer is `changed`), the proof read page by page through `more` (the last line of a page is
 * the pin of the next), a `no_log` kept only for a crewmate the crew log says was deleted.
 */
export async function judgePins(
	reply: unknown,
	pins: AuditPin[],
	more: (pin: { log: string; seq: number; hash: string }) => Promise<unknown>,
	deletions: string[] = [],
	accepted: { seq: number; hash: string }[] = [],
	held: { seq: number; hash: string }[] = [],
): Promise<unknown> {
	const head = parseHead(reply) ?? { heads: [], pins: [] };
	let spent = 0;
	const entryOf = (r: HeadReply, log: string, seq: number) =>
		r.pins.find((p) => p.log === log && p.seq === seq);
	const decided: {
		log: string;
		seq: number;
		status: PinStatus;
		next?: { seq: number; hash: string };
		unproven?: boolean;
		gap?: number;
	}[] = [];
	const read: Record<string, string[]> = {};
	const heads: Record<string, number | undefined> = {};
	for (const pin of pins) {
		const server = entryOf(head, pin.log, pin.seq)?.status;
		const h = head.heads.find((x) => x.log === pin.log);
		let proof = entryOf(head, pin.log, pin.seq)?.proof;
		let at = { seq: pin.seq, hash: pin.hash };
		let status: PinStatus = "too_long";
		let next: { seq: number; hash: string } | undefined;
		const lines: string[] = [];
		let bytes = 0;
		for (let page = 1; ; page++) {
			const got = proof?.lines ?? [];
			const gotBytes = got.reduce((n, l) => n + l.length, 0);
			bytes += gotBytes;
			spent += gotBytes;
			// Only the crew log's lines are kept: they are what a deleted crewmate's `no_log` is checked against.
			if (pin.log === "crew") lines.push(...got);
			const step = await judgePin(at, server, h, proof);
			if ("status" in step) {
				status = step.status;
				break;
			}
			// One sync reads a bounded part of a log; what was proven by then is kept as the pin, and the next sync
			// goes on from it, so a long history is proven over a few syncs and is never `too_long` for being long.
			if (page >= MAX_PAGES || bytes > MAX_PROOF_BYTES || spent > MAX_SYNC_BYTES) {
				status = "more";
				next = step.more;
				break;
			}
			at = step.more;
			proof = entryOf(parseHead(await more({ log: pin.log, ...at })) ?? head, pin.log, at.seq)?.proof;
		}
		read[pin.log] = lines;
		heads[pin.log] = h?.seq;
		decided.push({
			log: pin.log,
			seq: pin.seq,
			status,
			next,
			gap: next && h ? Math.max(0, h.seq - next.seq) : undefined,
		});
	}
	// A deletion line for a crewmate whose log is still there is false (or its id was reused): it is not kept, not used,
	// and it is said.
	const alive = new Set(head.heads.map((h) => h.log));
	const idOf = (l: string): string | null => {
		try {
			const v = JSON.parse(l) as { id?: unknown } | null;
			return typeof v?.id === "string" ? v.id : null;
		} catch {
			return null;
		}
	};
	const isAlive = (l: string) => {
		const id = idOf(l);
		return id !== null && alive.has(`crewmate:${id}`);
	};
	// The lines the person accepted, and the ones already listed and waiting for them, are said once (the pinned crew line
	// is the first line of the next proof), and such a line must not answer a later `no_log` either: the crewmate's log
	// going is not a deletion because a line the person called false says so.
	const skip = new Set([...accepted, ...held].map((x) => `${x.seq}:${x.hash}`));
	// The crew log, as far as it was proven (to its head, or to the line this sync got to): what it says about deleted
	// crewmates is kept, so a deletion proven in one sync still answers the `no_log` of a later one.
	const crew = decided.find((x) => x.log === "crew");
	let provenTo = crew?.status === "ok" ? heads.crew : crew?.status === "more" ? crew.next?.seq : undefined;
	// The list holds MAX_CONTRADICTED lines: a log with more is proven only up to the line before the first that does not
	// fit, so the next sync (after the person accepted the listed ones) lists the rest instead of losing them.
	let contradictedCut = false;
	if (crew && provenTo !== undefined) {
		const dels = new Set(provenDeletions(read.crew ?? [], provenTo));
		const listed = new Set<string>();
		let room = Math.max(0, MAX_CONTRADICTED - held.length);
		let last: { seq: number; line: string } | undefined;
		for (const l of read.crew ?? []) {
			const seq = seqOf(l);
			if (seq === null || seq > provenTo) continue;
			const id = idOf(l);
			if (dels.has(l) && id !== null && VALID_ID.test(id) && alive.has(`crewmate:${id}`)) {
				const key = `${seq}:${await sha256Hex(l)}`;
				if (!skip.has(key) && !listed.has(key)) {
					if (room === 0) {
						const at = last
							? { seq: last.seq, hash: await sha256Hex(last.line) }
							: {
									seq: pins.find((p) => p.log === "crew")?.seq ?? 0,
									hash: pins.find((p) => p.log === "crew")?.hash ?? "",
								};
						crew.status = "more";
						crew.next = at;
						crew.gap = Math.max(0, (heads.crew ?? at.seq) - at.seq);
						provenTo = at.seq;
						contradictedCut = true;
						break;
					}
					room--;
					listed.add(key);
				}
			}
			if (!last || seq > last.seq) last = { seq, line: l };
		}
	}
	const provenNow = provenTo === undefined ? [] : provenDeletions(read.crew ?? [], provenTo);
	// One that cannot be listed (not an id hostd writes, no `seq`) still counts: it is `more`.
	const contradicted: ContradictedLine[] = [];
	let contradictedMore = false;
	for (const l of provenNow.filter(isAlive)) {
		const id = idOf(l) as string;
		const seq = seqOf(l);
		const hash = await sha256Hex(l);
		if (seq !== null && skip.has(`${seq}:${hash}`)) continue;
		if (seq === null || !VALID_ID.test(id)) contradictedMore = true;
		else if (!contradicted.some((c) => c.seq === seq && c.hash === hash))
			contradicted.push({ id, seq, hash });
	}
	const lines: string[] = [];
	for (const l of [...deletions, ...provenNow]) {
		if (isAlive(l)) continue;
		const seq = seqOf(l);
		if (seq !== null && skip.has(`${seq}:${await sha256Hex(l)}`)) continue;
		lines.push(l);
	}
	for (const d of decided) {
		if (d.status !== "no_log") continue;
		const id = d.log.startsWith("crewmate:") ? d.log.slice("crewmate:".length) : null;
		const pin = pins.find((p) => p.log === d.log && p.seq === d.seq);
		const named =
			id && pin && provenTo !== undefined ? deletionHead(lines, id, pin, Number.MAX_SAFE_INTEGER) : null;
		if (named !== null && pin) d.unproven = named !== pin.seq;
		// Not in the part proven so far, and the crew log has more: this decision waits for a later sync.
		else d.status = crew?.status === "more" ? "more" : "changed";
	}
	// What stays kept: the lines that have not matched (a match tombstones the log: the line is spent) and whose
	// crewmate's log has not been seen again.
	const matched = new Set(
		decided.filter((d) => d.status === "no_log").map((d) => d.log.slice("crewmate:".length)),
	);
	const keep = [...new Set(lines)].filter((l) => {
		const id = idOf(l);
		return id !== null && !matched.has(id);
	});
	return { heads: head.heads, pins: decided, keep, contradicted, contradictedMore, contradictedCut };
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

/** Tombstoned logs this session already told the person about. */
const alertedGone = new Set<string>();
/** Crewmates whose false deletion line this session already told the person about. */
const alertedLies = new Set<string>();

/** A `crewmate_deleted` line of the crew log (its `seq` and the SHA-256 of the line) for a crewmate whose log is still there. */
export interface ContradictedLine {
	id: string;
	seq: number;
	hash: string;
}

/** An id as hostd writes it: one plain path component. */
const VALID_ID = /^[A-Za-z0-9_-]{1,128}$/;
/** The most contradictions kept, and the most accepted lines remembered. */
const MAX_CONTRADICTED = 100;
const MAX_ACCEPTED_LINES = 200;

/**
 * The contradictions kept, since when. The planted line is proven in one sync only (the next ones start past it), so
 * this is what keeps the alert until the person accepts it.
 */
export interface Contradicted extends ContradictedLine {
	since: number;
}

const NOTICES = (host: string) => `crew:audit-notices:${host}`;
/** How long a notice of a deletion stays on the Audit section (seconds). */
const NOTICE_TTL = 7 * 86400;

export function loadNotices(host: string, nowSeconds: number): ChainNotice[] {
	try {
		const v: unknown = JSON.parse(localStorage.getItem(NOTICES(host)) ?? "[]");
		return Array.isArray(v)
			? (v as ChainNotice[]).filter((n) => typeof n?.log === "string" && n.at > nowSeconds - NOTICE_TTL)
			: [];
	} catch {
		return [];
	}
}

const DELETIONS = (host: string) => `crew:audit-deletions:${host}`;
const CONTRADICTED = (host: string) => `crew:audit-contradicted:${host}`;
/** More contradictions than the list keeps (or one that cannot be listed) were found: an alert until accepted. */
const CONTRADICTED_MORE = (host: string) => `crew:audit-contradicted-more:${host}`;
const ACCEPTED_LINES = (host: string) => `crew:audit-accepted-lines:${host}`;
const BEHIND = (host: string) => `crew:audit-behind:${host}`;
const BEHIND_SHOWN = (host: string) => `crew:audit-behind-shown:${host}`;
/** The most proven deletion lines kept. */
const MAX_DELETIONS = 200;

function loadList<T>(key: string, ok: (x: unknown) => x is T): T[] {
	try {
		const v: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
		return Array.isArray(v) ? v.filter(ok) : [];
	} catch {
		return [];
	}
}

/** A log that is in `more` (proven part of the way): since when, for how many syncs, and how far from its head. */
export interface BehindRec {
	log: string;
	since: number;
	syncs: number;
	gap: number;
	/** The person was notified when this log first became behind. */
	alerted?: boolean;
}

/** Logs the last sync could not catch up on: a chip says so (nothing to accept; it clears when they catch up). */
export interface BehindLog {
	log: string;
	gap: number;
}

export function loadBehind(host: string): BehindLog[] {
	return loadList(
		BEHIND_SHOWN(host),
		(x): x is BehindLog =>
			!!x && typeof (x as BehindLog).log === "string" && typeof (x as BehindLog).gap === "number",
	);
}

const isLine = (x: unknown): x is ContradictedLine =>
	!!x &&
	typeof (x as ContradictedLine).id === "string" &&
	VALID_ID.test((x as ContradictedLine).id) &&
	typeof (x as ContradictedLine).seq === "number" &&
	typeof (x as ContradictedLine).hash === "string";

function loadContradicted(host: string): Contradicted[] {
	return loadList(
		CONTRADICTED(host),
		(x): x is Contradicted => isLine(x) && typeof (x as Contradicted).since === "number",
	);
}

function loadAcceptedLines(host: string): ContradictedLine[] {
	return loadList(ACCEPTED_LINES(host), isLine);
}

const sameLine = (a: { seq: number; hash: string }, b: { seq: number; hash: string }) =>
	a.seq === b.seq && a.hash === b.hash;

/**
 * The alerts of the deletion lines the crew log claims falsely: those kept from earlier syncs and those `found` now,
 * each against the pin this computer holds of the crewmate's log (`pins`), which is what accepting records and never
 * replaces. The list is at most MAX_CONTRADICTED long (`judgePins` proves the crew log no further than that); `more` (a
 * line that cannot be listed, or more lines waiting behind the listed ones) is a row of its own. They stay until the
 * person accepts them.
 */
export function contradictedChanges(
	held: Contradicted[],
	found: ContradictedLine[],
	foundMore: boolean,
	heldMore: boolean,
	pins: AuditPin[],
	nowSeconds: number,
): { kept: Contradicted[]; more: boolean; changes: ChainChange[] } {
	const kept = [
		...held,
		...found.filter((f) => !held.some((h) => sameLine(h, f))).map((f) => ({ ...f, since: nowSeconds })),
	];
	const more = heldMore || foundMore;
	const changes = kept.map(({ id, seq, hash, since }): ChainChange => {
		const log = `crewmate:${id}`;
		const pin = pins.find((p) => p.log === log);
		const key = `${log}:${seq}:${hash}`;
		const fresh = !alertedLies.has(key);
		alertedLies.add(key);
		return {
			log,
			seq: pin?.seq ?? 0,
			hash: pin?.hash ?? "",
			status: "contradicted",
			head: pin && { seq: pin.seq, hash: pin.hash },
			line: { seq, hash },
			since,
			fresh,
		};
	});
	if (more) {
		const fresh = !alertedLies.has("more");
		alertedLies.add("more");
		changes.push({ log: "crew", seq: 0, hash: "", status: "contradicted", since: nowSeconds, fresh });
	}
	return { kept, more, changes };
}

const GONE = (host: string) => `crew:audit-gone:${host}`;

function loadGone(host: string): string[] {
	try {
		const v: unknown = JSON.parse(localStorage.getItem(GONE(host)) ?? "[]");
		return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
	} catch {
		return [];
	}
}

const KEY_ID = (host: string) => `crew:audit-key:${host}`;
const KEY_ALERTED = (host: string) => `crew:audit-key-alerted:${host}`;

/** Fold a `crew_audit_head` reply, judged by `judgePins`, into the pins. */
export function applyHead(
	reply: unknown,
	pins: AuditPin[],
	nowSeconds: number,
	gone: string[] = [],
): { pins: AuditPin[]; changes: ChainChange[]; gone: string[]; notices: ChainNotice[] } {
	const head = parseHead(reply);
	if (!head) return { pins, changes: [], gone, notices: [] };
	const changes: ChainChange[] = [];
	const failed = new Set<string>();
	// Logs proven part of the way (or waiting on another log): their head is not pinned yet.
	const waiting = new Set(head.pins.filter((p) => p.status === "more").map((p) => p.log));
	for (const p of head.pins) {
		if (p.status === "ok" || p.status === "no_log" || p.status === "more") continue;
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
		.map((p) => {
			// What this computer proved of a long history is the pin from now on.
			const prog = head.pins.find((r) => r.log === p.log && r.seq === p.seq && r.status === "more")?.next;
			if (prog) return { ...p, seq: prog.seq, hash: prog.hash, alerted: undefined };
			return changes.some((c) => c.log === p.log && c.seq === p.seq && c.fresh) ? { ...p, alerted: true } : p;
		});
	const notices: ChainNotice[] = head.pins
		.filter((r) => r.status === "no_log")
		.map((r) => ({ log: r.log, unproven: r.unproven === true, at: nowSeconds }));
	// Logs whose crewmate the crew log said was deleted: the tombstones. One that has a head again is a change, not a
	// new log to pin: a deletion is not a way to get a rewritten log pinned without a word.
	const tombstones = new Set([...gone, ...head.pins.filter((r) => r.status === "no_log").map((r) => r.log)]);
	for (const h of head.heads) {
		if (tombstones.has(h.log)) {
			failed.add(h.log);
			changes.push({
				log: h.log,
				seq: 0,
				hash: "",
				status: "changed",
				head: { seq: h.seq, hash: h.hash },
				since: nowSeconds,
				fresh: !alertedGone.has(h.log),
			});
			alertedGone.add(h.log);
		}
	}
	for (const h of head.heads) {
		if (failed.has(h.log) || waiting.has(h.log)) continue;
		const old = next.find((p) => p.log === h.log);
		if (old && old.seq === h.seq && old.hash === h.hash) continue;
		next = [
			...next.filter((p) => p.log !== h.log),
			{ log: h.log, seq: h.seq, hash: h.hash, seen: nowSeconds },
		];
	}
	return { pins: next, changes, gone: [...tombstones], notices };
}

/**
 * The person accepted `changes`: the pin of each log becomes the head they were shown (not whatever the head is by the
 * next look: that one is proven from this one on the next sync), and a log without a head to show loses its pin. A
 * contradicted deletion line is not a change of the crewmate's history: its pin is the one this computer proved and
 * stays as it is.
 */
export function acceptHistory(pins: AuditPin[], changes: ChainChange[], nowSeconds: number): AuditPin[] {
	const rows = changes.filter((c) => c.status !== "contradicted");
	const logs = rows.map((c) => c.log);
	return [
		...pins.filter((p) => !logs.includes(p.log)),
		...rows.flatMap((c) =>
			c.head && c.status !== "key_changed"
				? [{ log: c.log, seq: c.head.seq, hash: c.head.hash, seen: nowSeconds }]
				: [],
		),
	];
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
export function changeStatusLabel(c: ChainChange): string {
	switch (c.status) {
		case "changed":
			return m.crew_settings_audit_chain_status_changed();
		case "shorter":
			return m.crew_settings_audit_chain_status_shorter();
		case "aged_out":
			return m.crew_settings_audit_chain_status_aged_out();
		case "too_long":
			return m.crew_settings_audit_chain_status_too_long();
		case "contradicted":
			// The overflow row is no crewmate's: it has no line.
			return c.line
				? m.crew_settings_audit_chain_status_contradicted()
				: m.crew_settings_audit_chain_status_contradicted_more();
		default:
			return m.crew_settings_audit_chain_status_key_changed();
	}
}

/** What the accept dialog says of one row: the history it replaces, the deletion line it calls false, or the overflow. */
export function acceptRowText(c: ChainChange): string {
	if (c.status === "contradicted") {
		if (!c.line) return m.crew_settings_audit_chain_accept_more_row();
		const args = { id: c.log.slice("crewmate:".length), seq: c.line.seq };
		// No pin of that crewmate's log on this computer: accepted by the line alone.
		return c.head
			? m.crew_settings_audit_chain_accept_deleted_row(args)
			: m.crew_settings_audit_chain_accept_deleted_row_no_pin(args);
	}
	if (!c.head) return c.log;
	return m.crew_settings_audit_chain_accept_row({
		log: c.log,
		seq: c.seq,
		hash: c.hash.slice(0, 12),
		head: c.head.seq,
		headHash: c.head.hash.slice(0, 12),
	});
}

/** The notification of a changed history. */
export function changeText(c: ChainChange, locale: string): { title: string; body: string } {
	if (c.status === "contradicted") {
		return {
			title: m.crew_settings_audit_chain_contradicted_title(),
			body: c.line
				? m.crew_settings_audit_chain_notice_deleted_alive({ id: c.log.slice("crewmate:".length) })
				: m.crew_settings_audit_chain_contradicted_more(),
		};
	}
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
	call: (cmd: string, args: Record<string, unknown>) => Promise<unknown>,
): Promise<ChainChange[] | null> {
	const known = loadPins(localStorage, key);
	let reply: HeadReply = { heads: [], pins: [] };
	try {
		// Every log is pinned on every sync; the pins go in batches of what hostd answers.
		for (let i = 0; i === 0 || i < known.length; i += PIN_BATCH) {
			const r = parseHead(await call("crew_audit_head", headArgs(known.slice(i, i + PIN_BATCH), i === 0)));
			if (!r) return null;
			reply = {
				heads: [...reply.heads, ...r.heads.filter((h) => !reply.heads.some((x) => x.log === h.log))],
				pins: [...reply.pins, ...r.pins],
			};
		}
	} catch {
		return null;
	}
	const more = (pin: { log: string; seq: number; hash: string }) =>
		call("crew_audit_head", { logs: [pin.log], pins: [pin] });
	const now = Math.floor(Date.now() / 1000);
	let behindNow: BehindLog[] = [];
	const deletions = loadList(DELETIONS(key), (x): x is string => typeof x === "string");
	const heldLies = loadContradicted(key);
	const judged = (await judgePins(reply, known, more, deletions, loadAcceptedLines(key), heldLies)) as {
		pins: { log: string; status: string; gap?: number }[];
		keep: string[];
		contradicted: ContradictedLine[];
		contradictedMore: boolean;
		contradictedCut: boolean;
	};
	const { pins, changes, gone, notices } = applyHead(judged, loadPins(localStorage, key), now, loadGone(key));
	// A deletion the crew log claims for a crewmate whose log is still there: an alert like a changed pin, kept until
	// the person accepts it.
	const heldMore = localStorage.getItem(CONTRADICTED_MORE(key)) === "1";
	const lies = contradictedChanges(
		heldLies,
		judged.contradicted,
		judged.contradictedMore || judged.contradictedCut,
		heldMore,
		pins,
		now,
	);
	changes.push(...lies.changes);
	// First: what keeps the alert is written before the crew pin moves past the line that raised it. A write that fails
	// leaves every pin where it was, so the line is proven again by the next sync instead of being lost; this sync still
	// shows it.
	let kept = true;
	try {
		// Only what changed is written: a storage that is full for everything else never holds the pins back.
		const list = JSON.stringify(lies.kept);
		if (list !== (localStorage.getItem(CONTRADICTED(key)) ?? "[]"))
			localStorage.setItem(CONTRADICTED(key), list);
		if (judged.contradictedMore && !heldMore) localStorage.setItem(CONTRADICTED_MORE(key), "1");
	} catch {
		kept = false;
	}
	if (kept) {
		savePins(localStorage, key, pins);
		try {
			localStorage.setItem(GONE(key), JSON.stringify(gone));
			// What the crew log proved about deleted crewmates is kept for the sync that finds their logs gone.
			localStorage.setItem(DELETIONS(key), JSON.stringify(judged.keep.slice(-MAX_DELETIONS)));
			// Logs in `more`: for how long, and whether the gap to the head shrinks (`isBehind`).
			const before = loadList(
				BEHIND(key),
				(x): x is BehindRec => !!x && typeof (x as BehindRec).log === "string",
			);
			const { recs, shown, fresh } = updateBehind(before, judged.pins, now);
			behindNow = fresh;
			localStorage.setItem(BEHIND(key), JSON.stringify(recs));
			localStorage.setItem(BEHIND_SHOWN(key), JSON.stringify(shown));
			if (notices.length) {
				localStorage.setItem(
					NOTICES(key),
					JSON.stringify(
						[...notices, ...loadNotices(key, now)]
							.filter((n, i, all) => all.findIndex((x) => x.log === n.log) === i)
							.slice(0, 20),
					),
				);
			}
		} catch {
			// An extra, like the pins.
		}
	}
	const keyId = reply.heads.find((h) => typeof h.key_id === "string")?.key_id;
	const stored = localStorage.getItem(KEY_ID(key));
	const state = keyState(stored, keyId);
	if (state === "first" && keyId) localStorage.setItem(KEY_ID(key), keyId);
	if (state === "changed" && keyId) {
		const alerted = localStorage.getItem(KEY_ALERTED(key)) === keyId;
		changes.push({ log: "key", seq: 0, hash: "", status: "key_changed", keyId, since: now, fresh: !alerted });
		localStorage.setItem(KEY_ALERTED(key), keyId);
	}
	for (const b of behindNow) {
		const body = m.crew_settings_audit_chain_behind({ log: b.log, gap: b.gap });
		toast.error(body);
		void invoke("agent_notify", {
			title: m.crew_settings_audit_chain_behind_title(),
			body,
			sound: false,
		}).catch(() => {});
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
 * and keeps what it accepted. A contradicted deletion line is recorded on its own, against the pin this computer holds
 * of that crewmate's log (old and new head alike) and naming the line, the whole list in one call: one the server
 * refuses stays an alert and does not stop the others. A row with no pin of that log (it is gone, or was never pinned)
 * goes by its line alone and the server records it only for a log it does not have. The pins are never touched by it.
 */
export async function acceptAuditChain(
	key: string,
	changes: ChainChange[],
	call: (cmd: string, args: Record<string, unknown>) => Promise<unknown>,
): Promise<void> {
	const history = changes.filter((c) => c.status !== "contradicted");
	await Promise.all(
		history.map((c) =>
			c.status === "key_changed"
				? call("crew_audit_accept", { key_id: c.keyId })
				: c.head &&
					call("crew_audit_accept", {
						log: c.log,
						seq: c.seq,
						hash: c.hash || "0".repeat(64),
						new_seq: c.head.seq,
						new_hash: c.head.hash,
					}),
		),
	);
	// The whole list in one call (the server counts a call, not a line, against the accepts a minute): the person
	// confirmed it once. A line the server refuses stays an alert and does not stop the others. A row with no pin of that
	// crewmate's log (it is gone, or was never pinned) goes by its line alone, with no pin: the server records that only
	// for a log it does not have and checks the exact deletion line either way, so a held line is never stuck for good.
	const lies = changes.filter((c) => c.status === "contradicted" && c.line);
	let refused: { index: number; error: string }[] = [];
	// A call the server does not answer leaves every line an alert; what was accepted before it is still kept below.
	let failure: unknown;
	if (lies.length) {
		try {
			const reply = (await call("crew_audit_accept", {
				reason: "contradicted",
				lines: lies.map((c) => ({
					log: c.log,
					seq: c.seq,
					hash: c.hash || "0".repeat(64),
					line_seq: c.line?.seq,
					line_hash: c.line?.hash,
				})),
			})) as { refused?: { index: number; error: string }[] } | undefined;
			refused = reply?.refused ?? [];
			if (refused.length) failure = new Error(refused[0].error);
		} catch (e) {
			failure = e;
			refused = lies.map((_, index) => ({ index, error: String(e) }));
		}
	}
	const done = lies.filter((_, i) => !refused.some((r) => r.index === i));
	const at = Math.floor(Date.now() / 1000);
	savePins(localStorage, key, acceptHistory(loadPins(localStorage, key), history, at));
	try {
		const logs = history.map((c) => c.log);
		localStorage.setItem(GONE(key), JSON.stringify(loadGone(key).filter((g) => !logs.includes(g))));
	} catch {
		// An extra, like the pins.
	}
	if (done.length || changes.some((c) => c.status === "contradicted" && !c.line)) {
		try {
			// The accepted lines first: a write that fails after them leaves the line in the accepted ones, never in neither
			// (a line that is neither listed nor accepted could answer a later `no_log`).
			localStorage.setItem(
				ACCEPTED_LINES(key),
				JSON.stringify(
					[
						...loadAcceptedLines(key),
						...done.map((d) => ({
							id: d.log.slice("crewmate:".length),
							...(d.line as { seq: number; hash: string }),
						})),
					].slice(-MAX_ACCEPTED_LINES),
				),
			);
			const left = loadContradicted(key).filter(
				(c) => !done.some((d) => d.line && sameLine(d.line, c) && d.log === `crewmate:${c.id}`),
			);
			localStorage.setItem(CONTRADICTED(key), JSON.stringify(left));
			// The overflow row clears when every listed line is accepted: the ones that did not fit are accepted with them.
			if (changes.some((c) => c.status === "contradicted" && !c.line) && left.length === 0) {
				localStorage.removeItem(CONTRADICTED_MORE(key));
			}
		} catch {
			// An extra, like the pins.
		}
	}
	if (changes.some((c) => c.status === "key_changed")) localStorage.removeItem(KEY_ID(key));
	const kept = [
		...[...history, ...done].map(({ log, seq, hash, status, head, line }) => ({
			log,
			// A contradicted row is the deletion line that was accepted (its pin may be none): say that line's seq.
			seq: status === "contradicted" && line ? line.seq : seq,
			hash,
			status,
			head,
			at,
		})),
		...loadAccepted(key),
	].slice(0, 50);
	try {
		localStorage.setItem(ACCEPTED(key), JSON.stringify(kept));
	} catch {
		// Same as the pins: an extra, never a reason to fail.
	}
	if (failure) throw failure;
}
