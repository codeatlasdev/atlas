/**
 * Owns: what the first screen of a project chat says about its folder. Pure: every row comes from a fact handed in, and
 * pressing one writes words in the box (the last conversation opens); nothing is ever sent.
 */
import type { GitStatus } from "#lib/api.ts";
import type { Fact, FactFile } from "#lib/chat/StartFacts.svelte";
import { m } from "#lib/i18n/m.ts";

export interface Folder {
	/** A service of `atlas.yaml` that failed, with the line that explains it. */
	failed?: { name: string; line: string | null } | undefined;
	status?: GitStatus | null | undefined;
	/** Lines per path, from `git diff --numstat`; a new or binary file has none. */
	numstat?: Record<string, { added: number; removed: number }> | undefined;
	pr?: { number: number; title: string; state: string } | undefined;
	past?: { words?: string | undefined; when: string; engine: string; open: () => void } | undefined;
}

const SHOWN = 3;

/** `git diff --numstat --no-renames -z`: `added<TAB>removed<TAB>path<NUL>`; a binary file says "-". */
export function readNumstat(out: string): NonNullable<Folder["numstat"]> {
	const lines: NonNullable<Folder["numstat"]> = {};
	for (const entry of out.split("\0")) {
		const [added, removed, ...path] = entry.split("\t");
		if (!path.length || added === "-") continue;
		lines[path.join("\t")] = { added: Number(added), removed: Number(removed) };
	}
	return lines;
}

/** At most four, the most urgent first. */
export function factsOf(folder: Folder, write: (text: string) => void): Fact[] {
	const { failed, status, numstat = {}, pr, past } = folder;
	const out: Fact[] = [];
	const row = (fact: Omit<Fact, "onpick">, words: string) =>
		out.push({ ...fact, onpick: () => write(words) });

	if (failed)
		row(
			{
				id: "service",
				kind: "service",
				title: m.chat_fact_service({ name: failed.name }),
				...(failed.line ? { mono: failed.line } : {}),
				verb: m.chat_fact_fix(),
			},
			failed.line
				? m.chat_fact_fix_words({ name: failed.name, line: failed.line })
				: m.chat_fact_fix_words_bare({ name: failed.name }),
		);

	const paths = status?.entries.map((e) => e.path) ?? [];
	if (paths.length) {
		const files: FactFile[] = paths.slice(0, SHOWN).map((path) => ({
			path,
			name: path.replace(/\/$/, "").split("/").pop()!,
			...numstat[path],
		}));
		row(
			{
				id: "changes",
				kind: "changes",
				title: m.chat_fact_changes({ count: paths.length }),
				files,
				more: paths.length - files.length,
				verb: m.chat_fact_review(),
			},
			m.chat_fact_review_words(),
		);
	}

	// "+2 -0": only a branch with an upstream says how far ahead of it it is.
	const ahead = Number(status?.ab?.split(" ")[0]?.slice(1) ?? 0);
	if (ahead > 0 && status?.branch)
		row(
			{
				id: "ahead",
				kind: "ahead",
				title: m.chat_fact_ahead({ count: ahead }),
				detail: status.upstream ?? status.branch,
				verb: m.chat_fact_push(),
			},
			m.chat_fact_push_words({ branch: status.branch }),
		);

	if (pr?.state === "OPEN")
		row(
			{
				id: "pr",
				kind: "pr",
				title: m.chat_fact_pr({ number: pr.number }),
				detail: pr.title,
				verb: m.chat_fact_check(),
			},
			m.chat_fact_check_words({ number: pr.number }),
		);

	if (past)
		out.push({
			id: "past",
			kind: "chat",
			title: past.words ?? m.project_chat_past({ time: past.when }),
			detail: past.words ? m.project_chat_past({ time: past.when }) : past.engine,
			verb: m.common_action_continue(),
			onpick: past.open,
		});

	return out.slice(0, 4);
}
