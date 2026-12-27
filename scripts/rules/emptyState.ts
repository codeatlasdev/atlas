// An `EmptyState` says its state with a picture (docs/desktop-art.md), or names why it has none.
import { parse } from "../i18n/hardcoded/svelte.ts";

interface Node {
	type: string;
	name?: string;
	start: number;
	data?: string;
	attributes?: { name?: string }[];
	expression?: { name?: string };
	/** A component's children. */
	fragment?: { nodes: Node[] };
}

const EXEMPT = /^\s*art:\s*none,\s*\S/;

/** The lines of `source` with an `<EmptyState>` that has neither art nor the comment `<!-- art: none, why -->`. */
export function bareEmptyStates(source: string): number[] {
	if (!source.includes("<EmptyState")) return [];
	const lines: number[] = [];
	const visit = (v: unknown) => {
		if (typeof v !== "object" || v === null) return;
		if (!Array.isArray(v)) return Object.values(v).forEach(visit);
		let exempt = false;
		for (const n of v as Node[]) {
			if (n?.type === "Comment") exempt ||= EXEMPT.test(n.data ?? "");
			else if (n?.type === "Component" && n.name === "EmptyState") {
				const drawn =
					n.attributes?.some((a) => a.name === "art") ||
					n.fragment?.nodes.some((c) => c.type === "SnippetBlock" && c.expression?.name === "art");
				if (!drawn && !exempt) lines.push(source.slice(0, n.start).split("\n").length);
				exempt = false;
				visit(n);
			} else {
				// Blank text between the comment and the component keeps the exemption.
				if (!(n?.type === "Text" && !n.data?.trim())) exempt = false;
				visit(n);
			}
		}
	};
	visit(parse(source, { modern: true }).fragment);
	return lines;
}
