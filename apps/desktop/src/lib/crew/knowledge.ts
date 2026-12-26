/**
 * Organization memory (#699) as the desktop reads it: `knowledge_list` replies, scopes and who wrote a record. Pure (no
 * Tauri, no Svelte): the contract test feeds it the fixture hostd's own serializer wrote
 * (`testdata/crew/knowledge_list.json`, `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::knowledge`).
 *
 * Tolerant like every crew reader: a record without an id or text is skipped, a key this build does not know is
 * ignored, and a state it does not know is left out (a newer hostd's: this build cannot decide it).
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { m } from "#lib/i18n/m.ts";

/** The capability a crew server reports in `info.caps` when it has organization memory. */
export const KNOWLEDGE_CAP = "crew_knowledge";

export const hasKnowledge = (caps: unknown): boolean => Array.isArray(caps) && caps.includes(KNOWLEDGE_CAP);

export type KnowledgeStatus = "pending" | "active" | "retracted";
export const STATUSES: KnowledgeStatus[] = ["pending", "active", "retracted"];
export type ScopeKind = "crew" | "team" | "project" | "crewmate";
export const KINDS: ScopeKind[] = ["crew", "team", "project", "crewmate"];
export type WriteMode = "allow" | "review" | "deny";
export const MODES: WriteMode[] = ["allow", "review", "deny"];
export type Confidence = "low" | "medium" | "high";

/** Longest text of a record, in bytes (what hostd accepts). */
export const MAX_TEXT_BYTES = 1500;

export interface KnowledgeRecord {
	id: string;
	/** `crew`, `team:<id>`, `project:<url>` or `crewmate:<id>`. */
	scope: string;
	text: string;
	status: KnowledgeStatus;
	confidence: Confidence;
	/** Unix seconds. */
	updated: number;
	/** Unix seconds; absent: it never expires. */
	expires?: number;
	expired: boolean;
	source: { kind: "agent" | "owner" | "system"; crewmate?: string; task?: string };
	/** The first author when the owner rewrote the text. */
	previous?: { crewmate?: string };
	/** Where the stranger's text came from, when a task that started from one wrote the record. */
	taint?: { source: string };
	/** Why hostd set the record back to pending (`writer_deleted`, `writer_moved`); absent after the owner decided. */
	resetReason?: "writer_deleted" | "writer_moved";
	/** Review item: records of the same scope this one overlaps (said close to it in other words) that crewmates still read. */
	conflicts?: { id: string; text: string }[];
	/** The record that replaced this retracted one (its writer said so with `supersedes`). */
	supersededBy?: string;
}

export interface KnowledgeScope {
	scope: string;
	kind: ScopeKind;
	/** The name of the team, the crewmate or the URL of the repository; `null` for the crew. */
	label: string | null;
}

export interface KnowledgePolicy {
	write: Record<ScopeKind, WriteMode>;
	ttl_days: number;
	/** Why the policy file could not be read (every record then waits for the owner). */
	error?: string;
}

export interface KnowledgeList {
	records: KnowledgeRecord[];
	counts: Record<KnowledgeStatus, number>;
	policy: KnowledgePolicy;
	scopes: KnowledgeScope[];
}

const str = (v: unknown): string | undefined => (typeof v === "string" && v !== "" ? v : undefined);
const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);

export function scopeKind(scope: string): ScopeKind | undefined {
	const kind = scope.split(":", 1)[0];
	return (KINDS as string[]).includes(kind) ? (kind as ScopeKind) : undefined;
}

function parseRecord(v: unknown): KnowledgeRecord | undefined {
	const o = (v ?? {}) as Record<string, unknown>;
	const id = str(o.id);
	const text = typeof o.text === "string" ? o.text : undefined;
	const scope = str(o.scope);
	const status = (STATUSES as unknown[]).includes(o.status) ? (o.status as KnowledgeStatus) : undefined;
	if (!id || text === undefined || !scope || !status) return undefined;
	const src = (o.source ?? {}) as Record<string, unknown>;
	const kind = src.kind === "agent" || src.kind === "owner" || src.kind === "system" ? src.kind : "owner";
	const taint = (o.taint ?? null) as Record<string, unknown> | null;
	const decided = (o.decided ?? null) as Record<string, unknown> | null;
	const reason = o.status === "pending" ? decided?.reason : undefined;
	const prev = (src.previous ?? null) as Record<string, unknown> | null;
	const conflicts = (Array.isArray(o.conflicts) ? o.conflicts : [])
		.map((c) => {
			const x = (c ?? {}) as Record<string, unknown>;
			return { id: str(x.id), text: typeof x.text === "string" ? x.text : undefined };
		})
		.filter((c): c is { id: string; text: string } => c.id !== undefined && c.text !== undefined);
	const supersededBy =
		o.status === "retracted" && decided?.reason === "superseded" ? str(o.superseded_by) : undefined;
	const confidence = o.confidence === "low" || o.confidence === "high" ? o.confidence : "medium";
	return {
		id,
		scope,
		text,
		status,
		confidence,
		updated: num(o.updated) ?? 0,
		...(num(o.expires) !== undefined ? { expires: num(o.expires) } : {}),
		expired: o.expired === true,
		source: { kind, crewmate: str(src.crewmate), task: str(src.task) },
		...(prev ? { previous: { crewmate: str(prev.crewmate) } } : {}),
		...(taint ? { taint: { source: str(taint.source) ?? "unknown" } } : {}),
		...(reason === "writer_deleted" || reason === "writer_moved" ? { resetReason: reason } : {}),
		...(conflicts.length > 0 ? { conflicts: dedupeBy(conflicts, (c) => c.id) } : {}),
		...(supersededBy ? { supersededBy } : {}),
	};
}

function parsePolicy(v: unknown): KnowledgePolicy {
	const o = (v ?? {}) as Record<string, unknown>;
	const w = (o.write ?? {}) as Record<string, unknown>;
	// A mode this build does not know reads as `review`: the safe one.
	const mode = (x: unknown): WriteMode => (x === "allow" || x === "deny" ? x : "review");
	return {
		write: { crew: mode(w.crew), team: mode(w.team), project: mode(w.project), crewmate: mode(w.crewmate) },
		ttl_days: num(o.ttl_days) ?? 90,
		...(str(o.error) ? { error: str(o.error) } : {}),
	};
}

/** A `knowledge_list` reply; `null` for anything that is not one. */
export function parseKnowledge(reply: unknown): KnowledgeList | null {
	const o = (reply ?? null) as Record<string, unknown> | null;
	if (!o || !Array.isArray(o.records)) return null;
	const c = (o.counts ?? {}) as Record<string, unknown>;
	const scopes: KnowledgeScope[] = [];
	for (const s of Array.isArray(o.scopes) ? o.scopes : []) {
		const x = (s ?? {}) as Record<string, unknown>;
		const scope = str(x.scope);
		const kind = scope ? scopeKind(scope) : undefined;
		if (scope && kind) scopes.push({ scope, kind, label: str(x.label) ?? null });
	}
	return {
		records: dedupeBy(
			o.records.map(parseRecord).filter((r): r is KnowledgeRecord => r !== undefined),
			(r) => r.id,
		),
		counts: { pending: num(c.pending) ?? 0, active: num(c.active) ?? 0, retracted: num(c.retracted) ?? 0 },
		policy: parsePolicy(o.policy),
		scopes: dedupeBy(scopes, (s) => s.scope),
	};
}

/** What a scope is called: "The whole crew", "Group Payments", "Only Alice". An unknown id says it is gone. */
export function scopeLabel(scope: string, scopes: KnowledgeScope[]): string {
	const kind = scopeKind(scope);
	const label = scopes.find((s) => s.scope === scope)?.label ?? undefined;
	switch (kind) {
		case "crew":
			return m.crew_knowledge_scope_crew();
		case "team":
			return label ? m.crew_knowledge_scope_team({ name: label }) : m.crew_knowledge_scope_team_gone();
		case "project":
			return m.crew_knowledge_scope_project({ name: label ?? scope.slice("project:".length) });
		case "crewmate":
			return label
				? m.crew_knowledge_scope_crewmate({ name: label })
				: m.crew_knowledge_scope_crewmate_gone();
		default:
			return scope;
	}
}

export function kindLabel(kind: ScopeKind): string {
	return {
		crew: m.crew_knowledge_kind_crew,
		team: m.crew_knowledge_kind_team,
		project: m.crew_knowledge_kind_project,
		crewmate: m.crew_knowledge_kind_crewmate,
	}[kind]();
}

export function modeLabel(mode: WriteMode): string {
	return {
		allow: m.crew_knowledge_mode_allow,
		review: m.crew_knowledge_mode_review,
		deny: m.crew_knowledge_mode_deny,
	}[mode]();
}

export function confidenceLabel(c: Confidence): string {
	return {
		low: m.crew_knowledge_confidence_low,
		medium: m.crew_knowledge_confidence_medium,
		high: m.crew_knowledge_confidence_high,
	}[c]();
}

/**
 * Who wrote a record, as hostd saw it: the crewmate and its task, the owner, or the owner who rewrote what a crewmate
 * wrote. `names` maps a crewmate id to its name (`undefined` for one that is gone).
 */
export function sourceLine(r: KnowledgeRecord, names: (id: string) => string | undefined): string {
	const name = (id?: string) => (id ? names(id) : undefined);
	const task = (r.source.task ?? "").slice(0, 8);
	if (r.source.kind === "agent") {
		const n = name(r.source.crewmate);
		return n ? m.crew_knowledge_by_agent({ name: n, task }) : m.crew_knowledge_by_agent_gone({ task });
	}
	if (r.source.kind === "system") return m.crew_knowledge_by_system();
	const first = r.previous ? (name(r.previous.crewmate) ?? "?") : undefined;
	return first ? m.crew_knowledge_rewritten({ name: first }) : m.crew_knowledge_by_owner();
}

/** The bytes a text takes on the wire: what hostd's 1500-byte cap counts. */
export const byteLength = (text: string): number => new TextEncoder().encode(text.trim()).length;

/** The records in `status`, in the order hostd listed them. */
export const inStatus = (records: KnowledgeRecord[], status: KnowledgeStatus): KnowledgeRecord[] =>
	records.filter((r) => r.status === status);
