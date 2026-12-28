// One look for every text field (#1533): the box (edge, fill, radius, focus, error, disabled) is the kit's, drawn by its
// field components or, for a field the kit has no component for, by the class `atlas-field` on the control or on the
// box around it (apps/desktop/src/app.css). A raw field without it, or one whose
// component paints its own border, fill or radius, is a hit.
import { parse } from "../i18n/hardcoded/svelte.ts";

/** The fields that draw no box of their own on purpose: `<file> .<class>` (or `<file> <tag>`) → why. */
export const EXCEPTIONS: Record<string, string> = {
	"apps/desktop/src/lib/components/GpuTerminal.svelte .sink": "invisible keyboard sink of the GPU terminal",
	"apps/desktop/src/lib/crew/profile/InlineField.svelte .inline": "edit in place: reads as text until hovered or focused",
	"apps/desktop/src/lib/components/Palette.svelte input": "command line of the palette: the palette itself is the box",
	"apps/desktop/src/lib/crew/CrewPalette.svelte .pal-search__input": "command line of the palette: the palette itself is the box",
	"apps/desktop/src/routes/shots/editor/+page.svelte .text-edit": "text typed straight onto the screenshot, drawn as the annotation",
};

/** Inputs that are not a box to type in. */
const NOT_TEXT = /^(file|checkbox|radio|range|color|hidden|button|submit|reset|image)$/;
const BOX = /^(border(?!-(collapse|spacing))(-.+)?|background(-.+)?|box-shadow)$/;
const RESET = /^(0|0px|none|transparent|inherit|unset)( !important)?$/;

interface Markup {
	type: string;
	name?: string;
	start: number;
	data?: string;
	value?: unknown;
	attributes?: Markup[];
}

interface Css {
	type: string;
	start: number;
	name?: string;
	property?: string;
	value?: string;
	prelude?: { children: { children: { selectors: { type: string; name: string }[] }[] }[] };
	block?: { children: Css[] };
}

const attribute = (n: Markup, name: string) => n.attributes?.find((a) => a.type === "Attribute" && a.name === name);

/** The static text of an attribute, and the string literals of an expression in it. */
const text = (value: unknown): string =>
	Array.isArray(value) ? value.map((v: Markup) => v.data ?? "").join(" ") : "";

function classes(n: Markup): string[] {
	const out = text(attribute(n, "class")?.value).split(/\s+/);
	for (const a of n.attributes ?? []) if (a.type === "ClassDirective") out.push(a.name!);
	return out.filter(Boolean);
}

export interface FieldHit {
	line: number;
	message: string;
}

const UNBOXED =
	'a raw text field without the app\'s field box: use TextField/TextArea/SearchField from @codeatlasdev/ui, or add class="atlas-field"';
const RESTYLED = "a text field paints its own border, fill or radius: the theme's field tokens draw it (app.css, one look)";

export function fieldHits(file: string, source: string): FieldHit[] {
	const root = parse(source, { modern: true });
	const at = (offset: number) => source.slice(0, offset).split("\n").length;
	const hits: FieldHit[] = [];
	/** Selectors' last parts that paint a field's box: a tag or a class → whether only a reset is allowed there. */
	const painted = new Map<string, boolean>();

	const visit = (v: unknown, box: Markup | undefined) => {
		if (Array.isArray(v)) return v.forEach((c) => visit(c, box));
		if (typeof v !== "object" || v === null) return;
		const n = v as Markup;
		const element = n.type === "RegularElement";
		const boxed = element && classes(n).includes("atlas-field") ? n : box;
		if (element && (n.name === "input" || n.name === "textarea") && !NOT_TEXT.test(text(attribute(n, "type")?.value))) {
			const names = classes(n).filter((c) => c !== "atlas-field");
			const excused = [...names.map((c) => `.${c}`), n.name].some((s) => `${file} ${s}` in EXCEPTIONS);
			if (!excused) {
				if (!boxed) hits.push({ line: at(n.start), message: UNBOXED });
				else {
					// Inside a box of its own the control may only take its browser box away.
					for (const s of [n.name, ...names.map((c) => `.${c}`)]) painted.set(s, painted.get(s) === true || boxed !== n);
					if (boxed !== n) for (const c of classes(boxed)) if (c !== "atlas-field") painted.set(`.${c}`, false);
				}
			}
		}
		Object.values(n).forEach((c) => visit(c, boxed));
	};
	visit(root.fragment, undefined);

	const rules = (nodes: Css[]) => {
		for (const rule of nodes) {
			if (rule.type === "Atrule") rules(rule.block?.children ?? []);
			if (rule.type !== "Rule") continue;
			const subjects = rule.prelude!.children.flatMap((complex) =>
				(complex.children.at(-1)?.selectors ?? []).map((s) =>
					s.type === "ClassSelector" ? `.${s.name}` : s.type === "TypeSelector" ? s.name : "",
				),
			);
			const target = subjects.find((s) => painted.has(s));
			if (!target) continue;
			for (const d of rule.block!.children) {
				if (d.type !== "Declaration" || !BOX.test(d.property!)) continue;
				if (painted.get(target) && RESET.test(d.value!)) continue;
				if (d.property!.endsWith("radius") && d.value!.includes("var(--ca-radius")) continue;
				hits.push({ line: at(d.start), message: RESTYLED });
			}
		}
	};
	rules((root.css?.children ?? []) as unknown as Css[]);
	return hits;
}
