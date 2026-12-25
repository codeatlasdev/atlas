// ast-grep has no Svelte grammar: a component is handed to it as TypeScript that keeps the scripts and every expression
// of the markup at its own line and column, so the TypeScript rules see `{..}` and event handlers too.
import { parse } from "../i18n/node_modules/svelte/compiler/index.js";

/** Node types of Svelte itself; anything else under the markup is a JavaScript expression. */
const MARKUP = /^(Svelte\w+|Fragment|Text|Comment|Component)$|(Tag|Block|Directive|Element|Attribute)$/;

interface Node {
	type: string;
	start: number;
	end: number;
}

export function asTypeScript(source: string): string {
	const out = source.split("").map((c) => (c === "\n" ? c : " "));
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
