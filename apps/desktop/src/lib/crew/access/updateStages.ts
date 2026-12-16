/**
 * The stages of `atlas crew update` as Atlas Desktop draws them. The CLI prints one `step: <key>` line per stage
 * (`download`, `upload`, `restore`, `swap`; the sentence next to it is translated, so it is never read) and, when the
 * swap ends badly, `outcome: rolled_back` or `outcome: down`. The last stage, `check`, is the desktop's own: it reads
 * hostd's answer after the CLI is done. Pure, so the rules are bun-testable.
 */
import { m } from "#lib/i18n/m.ts";

/** `fetch`: the server downloads the release or this computer uploads a binary. `install`: swap, restart, wait for hostd. */
export type StageId = "fetch" | "install" | "check";

export interface StageProgress {
	/** The run is a rollback: there is nothing to fetch, `install` restores the previous binary. */
	rollback: boolean;
	/** The binary came from this computer, not from a download. */
	upload: boolean;
	active: StageId | null;
	done: StageId[];
}

export type Outcome = "rolled_back" | "down";

export const initialStages = (rollback: boolean): StageProgress => ({
	rollback,
	upload: false,
	active: null,
	done: [],
});

const ORDER: StageId[] = ["fetch", "install", "check"];

/** Make `id` the running stage: the ones before it are done. */
function enter(p: StageProgress, id: StageId): StageProgress {
	const before = ORDER.slice(0, ORDER.indexOf(id));
	return { ...p, active: id, done: before.filter((s) => !p.rollback || s !== "fetch") };
}

/** Fold one output line of the update into the progress; lines that are not markers leave it unchanged. */
export function applyUpdateLine(p: StageProgress, line: string): StageProgress {
	const hit = /^step: (\w+)\s*$/.exec(line.trim());
	if (!hit) return p;
	switch (hit[1]) {
		case "download":
			return enter({ ...p, upload: false }, "fetch");
		case "upload":
			return enter({ ...p, upload: true }, "fetch");
		case "restore":
		case "swap":
			return enter(p, "install");
		default:
			return p;
	}
}

/** The desktop's own last stage: the CLI finished, hostd is being asked. */
export const startCheck = (p: StageProgress): StageProgress => enter(p, "check");

/** Everything ticked. */
export const finishStages = (p: StageProgress): StageProgress => ({
	...p,
	active: null,
	done: stagesOf(p).map((s) => s.id),
});

/** How a failed swap ended, from the lines the CLI printed (never from its translated error). */
export function outcomeOf(lines: string[]): Outcome | null {
	for (let i = lines.length - 1; i >= 0; i--) {
		const hit = /^outcome: (rolled_back|down)\s*$/.exec(lines[i].trim());
		if (hit) return hit[1] as Outcome;
	}
	return null;
}

export interface StageView {
	id: StageId;
	label: string;
	state: "pending" | "active" | "done";
}

/** The stages of this run, in order, with the words of the display language. */
export function stagesOf(p: StageProgress): StageView[] {
	const ids: StageId[] = p.rollback ? ["install", "check"] : ["fetch", "install", "check"];
	const label = (id: StageId) =>
		id === "fetch"
			? p.upload
				? m.crew_access_stage_upload()
				: m.crew_access_stage_download()
			: id === "install"
				? p.rollback
					? m.crew_access_stage_restore()
					: m.crew_access_stage_install()
				: m.crew_access_stage_check();
	return ids.map((id) => ({
		id,
		label: label(id),
		state: p.done.includes(id) ? "done" : p.active === id ? "active" : "pending",
	}));
}

/** Lines of the raw log worth showing: the markers are the stages' business. */
export const visibleLine = (line: string): string =>
	/^(step|outcome): /.test(line.trim()) ? "" : line.trimEnd();
