// ast-grep has no Svelte grammar: a component is handed to it as TypeScript that keeps the scripts and every expression
// of the markup at its own line and column, so the TypeScript rules see `{..}` and event handlers too.
import { parse } from "../i18n/hardcoded/svelte.ts";

/** Node types of Svelte itself; anything else under the markup is a JavaScript expression. */
const MARKUP = /^(Svelte\w+|Fragment|Text|Comment|Component)$|(Tag|Block|Directive|Element|Attribute)$/;

interface Node {
	type: string;
	start: number;
	end: number;
}

export function asTypeScript(source: string): string {
	const out = source.split("").map((c): string => (c === "\n" ? c : " "));
	const keep = (start: number, end: number) => {
		for (let i = start; i < end; i++) out[i] = source[i]!;
		// The characters around an expression are `{`, `}` or blank: a `;` there ends the statement.
		for (const i of [start - 1, end]) if (i >= 0 && i < out.length && out[i] !== "\n") out[i] = ";";
	};
	const visit = (v: unknown) => {
		if (Array.isArray(v)) return v.forEach(visit);
		if (typeof v !== "object" || v === null) return;
		const n = v as Node;
		if (typeof n.type === "string" && !MARKUP.test(n.type)) return keep(n.start, n.end);
		Object.values(n).forEach(visit);
	};
	const root = parse(source, { modern: true });
	visit(root.fragment);
	for (const script of [root.module, root.instance]) {
		const body = script?.content as Node | undefined;
		if (body) keep(body.start, body.end);
	}
	return out.join("");
}

interface Markup extends Node {
	name?: string;
	data?: string;
	fragment?: { nodes: Markup[] };
	consequent?: { nodes: Markup[] };
	alternate?: { nodes: Markup[] };
}

/** The kit controls with a slot of their own for an icon. */
const ICON_SLOTS = new Set(["Button", "DropdownMenuItem", "TabsTrigger"]);

/**
 * The lines of each of those controls that draws an icon beside its text as `children`: inside a `<Button>` label it sits
 * off the text's centre line (codeatlasdev/ui#3077), and the others give it a fixed box only in their slot. A control
 * that is only an icon has nothing to sit off.
 */
export function iconChildren(source: string): number[] {
	const icons = new Set(["Spinner"]);
	for (const [, names] of source.matchAll(/import\s*\{([^}]*)\}\s*from\s*"@lucide\/svelte"/g))
		for (const n of names!.split(",")) icons.add(n.trim().split(/\s+as\s+/).pop()!);
	const isIcon = (n: Markup): boolean =>
		(n.type === "Component" && icons.has(n.name!)) ||
		(n.type === "IfBlock" && [...(n.consequent?.nodes ?? []), ...(n.alternate?.nodes ?? [])].some(isIcon));
	const lines: number[] = [];
	const visit = (v: unknown) => {
		if (Array.isArray(v)) return v.forEach(visit);
		if (typeof v !== "object" || v === null) return;
		const n = v as Markup;
		if (n.type === "Component" && ICON_SLOTS.has(n.name!)) {
			const kids = n.fragment!.nodes.filter((c) => c.type !== "Comment" && c.type !== "SnippetBlock" && !(c.type === "Text" && !c.data!.trim()));
			if (kids.length > 1 && kids.some(isIcon)) lines.push(source.slice(0, n.start).split("\n").length);
		}
		Object.values(n).forEach(visit);
	};
	visit(parse(source, { modern: true }).fragment);
	return lines;
}
