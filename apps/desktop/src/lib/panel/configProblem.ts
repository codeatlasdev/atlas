/** Where in atlas.yaml a problem is, for "atlas.yaml has a mistake on line 7" and its button. */
import { isNode, parseDocument } from "yaml";

/** The 1-based line of `path` (`actions[1].key`), of its closest written parent, or of the line `message` names. */
export function problemLine(text: string, problem: { path: string; message: string }): number | null {
	const parts = (problem.path.match(/[^.[\]]+/g) ?? []).map((p) => (/^\d+$/.test(p) ? Number(p) : p));
	const doc = parts.length ? parseDocument(text) : null;
	for (; doc && parts.length; parts.pop()) {
		const node = doc.getIn(parts, true);
		if (isNode(node) && node.range) return text.slice(0, node.range[0]).split("\n").length;
	}
	const said = /\b(?:line|linha) (\d+)/i.exec(problem.message);
	return said ? Number(said[1]) : null;
}
