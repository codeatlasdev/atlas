/**
 * Owns: the change a turn made to one file, as far as the turn's events hold it (each call's input). `null` when they
 * do not hold all of it: the card then shows the file as git sees it now, and says so. Pure.
 */
import type { FileDiff } from "#lib/api.ts";
import type { ToolItem } from "./model.ts";

/** Lines marked for `Lines`: `+ `, `- `, `  ` for context. */
const marked = (text: string, mark: string) =>
	text
		.replace(/\n$/, "")
		.split("\n")
		.map((l) => `${mark} ${l}`);

function unified(diff: string): string[] {
	const lines = diff.replace(/\n$/, "").split("\n");
	// File headers stand before the first hunk; after it, `--- x` is a removed line that began with `-- x`.
	return lines
		.slice(
			Math.max(
				0,
				lines.findIndex((l) => l.startsWith("@@")),
			),
		)
		.filter((l) => !l.startsWith("\\"))
		.map((l) => (l.startsWith("@@") ? l : `${l[0] ?? " "} ${l.slice(1)}`));
}

const same = (said: unknown, path: string) =>
	typeof said === "string" && (said === path || said.endsWith(`/${path}`));

function replaced(e: Record<string, unknown>): string[] | null {
	const { old_string: old, new_string: now } = e;
	if (typeof old !== "string" || typeof now !== "string") return null;
	return [...(old ? marked(old, "-") : []), ...(now ? marked(now, "+") : [])];
}

/** One call's change to `path`. An input hostd cut has none of the fields below. */
function changeOf(input: Record<string, unknown>, path: string, added: boolean): string[] | null {
	if (Array.isArray(input.changes)) {
		const change = (input.changes as Record<string, unknown>[]).find((c) => same(c.path, path));
		const diff = change?.diff;
		if (typeof diff !== "string" || !diff) return null;
		if (diff.startsWith("@@") || diff.startsWith("---")) return unified(diff);
		return added ? marked(diff, "+") : null;
	}
	if (!same(input.file_path ?? input.path, path)) return null;
	if (Array.isArray(input.edits)) {
		const all = (input.edits as Record<string, unknown>[]).map(replaced);
		return all.every((x) => x !== null) ? all.flat() : null;
	}
	// The content of a new file is its change; over an old one it says nothing of what was there.
	if (typeof input.content === "string") return added ? marked(input.content, "+") : null;
	return replaced(input);
}

export function turnDiff(calls: readonly ToolItem[], path: string, added: boolean): string[] | null {
	const out: string[] = [];
	let found = false;
	for (const call of calls) {
		if (call.status === "failed" || !call.files.some((f) => f.path === path)) continue;
		const change = call.input && changeOf(call.input, path, added);
		if (!change) return null;
		found = true;
		out.push(...change);
	}
	return found ? out : null;
}

/** git's diff of one file as the same lines. */
export const gitLines = (files: readonly FileDiff[]) =>
	files.flatMap((f) =>
		f.hunks.flatMap((h) => [
			h.header,
			...h.lines.map((l) => `${l.kind === "add" ? "+" : l.kind === "del" ? "-" : " "} ${l.text}`),
		]),
	);
