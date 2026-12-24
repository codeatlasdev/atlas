/**
 * The failures of a `bun test --reporter=junit` report, to print last: a one-process run of the whole suite prints the
 * reason of a failure thousands of lines before its end, and a CI job's log must end with the test and why it failed.
 */

const ENTITIES: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
const decode = (s: string) =>
	s.replace(/&(#x?[\da-fA-F]+|\w+);/g, (all, e: string) =>
		e[0] === "#" ? String.fromCodePoint(Number(`0${e.slice(1)}`)) : (ENTITIES[e] ?? all),
	);
const attr = (tag: string, name: string) => decode(new RegExp(` ${name}="([^"]*)"`).exec(tag)?.[1] ?? "");
/** Lines of one reason: an assertion diff of a whole store says nothing more after these. */
const REASON_LINES = 30;

/** One block per failed test: `FAILED <file> › <describe> > <name>` and the reason under it. */
export function failureBlocks(junit: string): string[] {
	const blocks: string[] = [];
	for (const [, open, body] of junit.matchAll(/(<testcase [^>]*?)(?:\/>|>([\s\S]*?)<\/testcase>)/g)) {
		const failure = /<(?:failure|error)\b([^>]*?)(?:\/>|>([\s\S]*?)<\/(?:failure|error)>)/.exec(body ?? "");
		if (!failure) continue;
		const name = [attr(open!, "classname"), attr(open!, "name")].filter(Boolean).join(" > ");
		const reason = decode(failure[2]?.trim() || attr(failure[1]!, "message") || attr(failure[1]!, "type"));
		const lines = reason.split("\n");
		const cut = lines.length > REASON_LINES ? [...lines.slice(0, REASON_LINES), "…"] : lines;
		blocks.push(`FAILED ${attr(open!, "file")} › ${name}\n${cut.map((l) => `    ${l}`).join("\n")}`);
	}
	return blocks;
}
