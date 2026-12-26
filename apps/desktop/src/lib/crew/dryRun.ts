/** Dry runs (R11, #708): the words and the commands of the "Preview a change" section. Pure, apart from the three calls. */
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";

/** The capability a crew server reports in `info.caps` when it answers `crew_dry_run`. */
export const DRY_RUN_CAP = "crew_dry_run";

/** Whether a crew server's `info` reply says it can rehearse a change. */
export function hasDryRun(info: unknown): boolean {
	const caps = (info as { caps?: unknown } | null)?.caps;
	return Array.isArray(caps) && caps.includes(DRY_RUN_CAP);
}

export type DryDecision = {
	decision: string;
	source: string;
	rule?: string;
	scope?: string;
	rail?: string;
};

/** One step of a report: an `event` the gate decided, a `call` of the recording, or the task's `end`. */
export type DryStep = {
	n: number;
	kind: string;
	event?: string;
	verdict?: string;
	reason?: string;
	tool?: string;
	input?: string;
	class?: string;
	decision?: DryDecision;
	after_stop?: boolean;
	state?: string;
	before?: unknown;
	changed?: boolean;
	removed?: boolean;
};

export type DryReport = {
	id: string;
	crewmate: string;
	engine: string;
	steps: DryStep[];
	summary: { changed: number; after_stop: number };
};

export type Replay = { ref: string; file: string; bytes: number; modified: number };

const obj = (v: unknown): Record<string, unknown> =>
	v && typeof v === "object" ? (v as Record<string, unknown>) : {};

function parseDecision(v: unknown): DryDecision | undefined {
	const d = obj(v);
	return typeof d.decision === "string"
		? {
				decision: d.decision,
				source: typeof d.source === "string" ? d.source : "",
				rule: typeof d.rule === "string" ? d.rule : undefined,
				scope: typeof d.scope === "string" ? d.scope : undefined,
				rail: typeof d.rail === "string" ? d.rail : undefined,
			}
		: undefined;
}

/** A `crew_dry_run` reply. A step or a field a newer crew server adds is ignored; one that is missing is empty. */
export function parseReport(v: unknown): DryReport {
	const r = obj(v);
	const steps = (Array.isArray(r.steps) ? r.steps : []).map((s, i): DryStep => {
		const o = obj(s);
		return {
			n: typeof o.n === "number" ? o.n : i + 1,
			kind: typeof o.kind === "string" ? o.kind : "",
			event: typeof o.event === "string" ? o.event : undefined,
			verdict: typeof o.verdict === "string" ? o.verdict : undefined,
			reason: typeof o.reason === "string" ? o.reason : undefined,
			tool: typeof o.tool === "string" ? o.tool : undefined,
			input: typeof o.input === "string" ? o.input : undefined,
			class: typeof o.class === "string" ? o.class : undefined,
			decision: parseDecision(o.decision),
			after_stop: o.after_stop === true,
			state: typeof o.state === "string" ? o.state : undefined,
			before: o.before,
			changed: o.changed === true,
			removed: o.removed === true,
		};
	});
	const sum = obj(r.summary);
	return {
		id: typeof r.id === "string" ? r.id : "",
		crewmate: typeof r.crewmate === "string" ? r.crewmate : "",
		engine: typeof r.engine === "string" ? r.engine : "",
		// `n` numbers the steps of one run.
		steps: dedupeBy(steps, (s) => s.n),
		summary: {
			changed: typeof sum.changed === "number" ? sum.changed : 0,
			after_stop: typeof sum.after_stop === "number" ? sum.after_stop : 0,
		},
	};
}

/** The recordings of a `crew_replays` reply, newest first as the server sends them. */
export function parseReplays(v: unknown): { enabled: boolean; replays: Replay[] } {
	const r = obj(v);
	const list = (Array.isArray(r.replays) ? r.replays : []).flatMap((x): Replay[] => {
		const o = obj(x);
		return typeof o.ref === "string"
			? [
					{
						ref: o.ref,
						file: String(o.file ?? ""),
						bytes: Number(o.bytes ?? 0),
						modified: Number(o.modified ?? 0),
					},
				]
			: [];
	});
	return { enabled: obj(r.recording).enabled === true, replays: list };
}

/** The text a person typed as the change: a JSON object, or a list of them. `null` when it is not JSON of that shape. */
export function parsePolicyText(text: string): unknown[] | null {
	const t = text.trim();
	if (!t) return [];
	try {
		const v: unknown = JSON.parse(t);
		if (Array.isArray(v)) return v.every((x) => x && typeof x === "object" && !Array.isArray(x)) ? v : null;
		return v && typeof v === "object" ? [v] : null;
	} catch {
		return null;
	}
}

/** The decision as a person reads it: "denied (policy org.no-push)". */
export function decisionText(d: DryDecision | undefined): string {
	if (!d) return "";
	const word =
		d.decision === "allow"
			? m.crew_dry_run_decision_allow()
			: d.decision === "hold"
				? m.crew_dry_run_decision_hold()
				: m.crew_dry_run_decision_deny();
	const source = [d.source, d.rule ?? d.rail].filter(Boolean).join(" ");
	return source ? m.crew_dry_run_decision_by({ decision: word, source }) : word;
}

/** What `before` (the run without the change) said at a step, in the same words. */
function beforeText(step: DryStep): string {
	const b = obj(step.before);
	if (typeof step.before === "string") return step.before;
	return decisionText(parseDecision(b));
}

/** One line per step worth showing: the steps that changed first, then the calls and events that did not. */
export function lines(
	report: DryReport,
): { n: number; text: string; changed: boolean; afterStop: boolean }[] {
	const out = report.steps
		.filter((s) => s.kind === "call" || s.kind === "event")
		.map((s) => {
			const after =
				s.kind === "call" ? decisionText(s.decision) : [s.verdict, s.reason].filter(Boolean).join(" ");
			const what = s.kind === "call" ? `${s.tool ?? ""} ${s.input ?? ""}`.trim() : (s.event ?? "");
			const text =
				s.changed && s.before !== undefined
					? m.crew_dry_run_step_changed({ what, before: beforeText(s), after: s.removed ? "—" : after })
					: s.kind === "event"
						? m.crew_dry_run_event({ event: what, outcome: after })
						: m.crew_dry_run_step({ what, after });
			return { n: s.n, text, changed: s.changed === true, afterStop: s.after_stop === true };
		});
	return [...out.filter((l) => l.changed), ...out.filter((l) => !l.changed)];
}

const host = (hostKey: string) => (hostKey ? { host: hostKey } : {});

export const listReplays = async (hostKey: string, crewmateId: string) =>
	parseReplays(await hostCall("crew_replays", { ...host(hostKey), crewmate: crewmateId }));

/** Rehearse `policy` (`crew_policy_set` arguments) on the recording `ref` of a crewmate. Nothing is applied. */
export async function preview(
	hostKey: string,
	crewmateId: string,
	ref: string,
	policy: unknown[],
): Promise<DryReport> {
	return parseReport(
		await hostCall("crew_dry_run", { ...host(hostKey), crewmate: crewmateId, replay_ref: ref, policy }),
	);
}
