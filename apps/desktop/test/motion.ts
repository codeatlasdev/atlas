// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Which `infinite` CSS animations a rendered tree would run. WebKitGTK on Linux keeps its whole compositing pipeline at
 * 60 fps for ONE running animation (docs/perf/linux-webkit-study.md), so a settled screen must have none.
 *
 * happy-dom does not resolve a cascade (`getComputedStyle` returns nothing for pseudo-elements), so this does the part
 * that matters here: the component's real compiled CSS (and `app.css`) goes into the document, and every rendered element
 * (and its `::before` / `::after`) is matched against every rule; the winner by specificity then order decides.
 * `prefers-reduced-motion: reduce` blocks are skipped (that is the reduced case, tested by the global rule in app.css).
 */
import { dirname, join } from "node:path";
import { compile } from "svelte/compiler";

const PSEUDO = /::(?:before|after)$/;

/** Specificity of one compound selector list item (ids, classes/attributes/pseudo-classes, elements); `:where()` counts 0. */
function specificity(sel: string): number {
	const s = sel.replace(/:where\([^)]*\)/g, "").replace(PSEUDO, "");
	const ids = (s.match(/#[\w-]+/g) ?? []).length;
	const cls = (s.match(/\.[\w-]+|\[[^\]]*\]|:(?!:)[\w-]+/g) ?? []).length;
	const els = (s.match(/(?:^|[\s>+~])[a-z][\w-]*/gi) ?? []).length;
	return ids * 10000 + cls * 100 + els;
}

type Win = { spec: number; order: number; infinite: boolean; text: string };

function* rulesOf(list: CSSRuleList): Generator<CSSStyleRule> {
	for (const r of list) {
		if (r.cssRules && r.media) {
			if (/prefers-reduced-motion:\s*reduce/.test(r.conditionText ?? r.media.mediaText ?? "")) continue;
			yield* rulesOf(r.cssRules);
		} else if (r.selectorText && r.style) yield r;
	}
}

/** Add the compiled `<style>` of each component (by absolute path) and the app's global CSS to the document. */
export async function loadStyles(componentPaths: string[], globalCss: string[] = []) {
	const sheets: HTMLStyleElement[] = [];
	for (const p of componentPaths) {
		const out = compile(await Bun.file(p).text(), { filename: p, generate: "client", dev: true });
		if (out.css) sheets.push(Object.assign(document.createElement("style"), { textContent: out.css.code }));
	}
	for (const p of globalCss)
		sheets.push(Object.assign(document.createElement("style"), { textContent: await Bun.file(p).text() }));
	document.head.append(...sheets);
	return () => sheets.forEach((s) => s.remove());
}

/** Winning declaration text of `props` (the first that any rule sets) per element and pseudo, as `[label, text]`. */
function winners(root: Element, props: string[]): [string, string][] {
	const rules = [...document.styleSheets].flatMap((s) => [...rulesOf(s.cssRules)]);
	const out: [string, string][] = [];
	for (const el of [root, ...root.querySelectorAll("*")]) {
		for (const pseudo of ["", "::before", "::after"]) {
			let win: Win | undefined;
			rules.forEach((rule, order) => {
				const text = props.map((p) => rule.style.getPropertyValue(p)).find(Boolean);
				if (!text) return;
				for (const sel of rule.selectorText.split(/,(?![^(]*\))/).map((x) => x.trim())) {
					if ((PSEUDO.exec(sel)?.[0] ?? "") !== pseudo) continue;
					if (!el.matches(sel.replace(PSEUDO, ""))) continue;
					const spec = specificity(sel);
					if (!win || spec > win.spec || (spec === win.spec && order > win.order))
						win = { spec, order, infinite: false, text };
				}
			});
			if (win) out.push([`${el.tagName.toLowerCase()}.${[...el.classList].join(".")}${pseudo}`, win.text]);
		}
	}
	return out;
}

/** `selector[::pseudo] {animation: ...}` of every element whose winning `animation` loops forever. */
export function infiniteAnimations(root: Element): string[] {
	return winners(root, ["animation", "animation-name"])
		.filter(([, text]) => /\binfinite\b/.test(text))
		.map(([label, text]) => `${label} {animation: ${text}}`);
}

/** Elements whose winning `transition` animates `prop` (or `all`) for a non-zero time: a change of it runs an animation. */
export function transitionsOf(root: Element, prop: string): string[] {
	return winners(root, ["transition"])
		.filter(([, text]) =>
			text.split(/,(?![^(]*\))/).some((t) => {
				const [name, dur] = t.trim().split(/\s+/);
				// A token (`var(--dur-slow)`) is a real duration that happy-dom leaves unresolved.
				return (name === prop || name === "all") && (dur?.startsWith("var(") || parseFloat(dur) > 0);
			}),
		)
		.map(([label, text]) => `${label} {transition: ${text}}`);
}

/** Sheets that stand for a kit `@layer` (see `loadKitStyles`). */
const layered = new WeakSet<object>();

/**
 * The kit's own styles for a component (`dist/components/<Name>/<Name>.svelte`). The kit writes them inside `@layer
 * ca.components`, which happy-dom drops, and a layer always loses to the app's unlayered CSS whatever the specificity.
 * So the layer wrapper is removed here and the sheet is remembered: `loops` ranks it below every unlayered rule.
 */
export async function loadKitStyles(names: string[]) {
	const { realKitPath } = await import("./uiKit.ts");
	const sheets: HTMLStyleElement[] = [];
	const tokens = join(dirname(realKitPath("Spinner")), "../../styles/tokens.css");
	const sources = [[tokens, await Bun.file(tokens).text()]];
	for (const name of names) {
		const p = realKitPath(name);
		sources.push([
			p,
			compile(await Bun.file(p).text(), { filename: p, generate: "client", dev: true }).css?.code ?? "",
		]);
	}
	for (const [, css] of sources) {
		const sheet = Object.assign(document.createElement("style"), { textContent: unlayer(css) });
		sheets.push(sheet);
	}
	document.head.append(...sheets);
	for (const s of sheets) layered.add(s.sheet);
	return () => sheets.forEach((s) => s.remove());
}

/** `@layer a, b;` statements and the `@layer x { ... }` wrapper removed, its rules kept. */
function unlayer(css: string): string {
	css = css.replace(/@layer[^{;]*;/g, "");
	for (let at = css.indexOf("@layer"); at >= 0; at = css.indexOf("@layer")) {
		const open = css.indexOf("{", at);
		let depth = 1;
		let i = open + 1;
		for (; depth && i < css.length; i++) depth += css[i] === "{" ? 1 : css[i] === "}" ? -1 : 0;
		css = css.slice(0, at) + css.slice(open + 1, i - 1) + css.slice(i);
	}
	return css;
}

export type Loop = {
	label: string;
	name: string;
	seconds: number;
	count: number;
	/** The timing function: `steps(…)` jumps, anything else paints a new frame at every vsync. */
	timing: string;
};

const TIMING = /^(linear|ease|ease-in|ease-out|ease-in-out|step-start|step-end|(steps|cubic-bezier)\(.*\))$/;

const KEYWORDS =
	/^(infinite|none|linear|ease|ease-in|ease-out|ease-in-out|normal|reverse|alternate|alternate-reverse|both|forwards|backwards|running|paused)$/;
const secondsOf = (t: string) => parseFloat(t) / (/\dms$/.test(t) ? 1000 : 1);

/** `animation: <name> <duration> <timing> <count>` (the parts a loop depends on), custom properties already resolved. */
function parseAnimation(value: string) {
	const t = value.split(/\s+(?![^(]*\))/);
	const time = t.find((x) => /^[\d.]+m?s$/.test(x));
	return {
		name:
			t.find((x) => !KEYWORDS.test(x) && !/^[\d.]+m?s$/.test(x) && !/^[\d.]+$/.test(x) && !x.includes("(")) ??
			"none",
		seconds: time ? secondsOf(time) : 0,
		count: t.includes("infinite") ? Infinity : Number(t.find((x) => /^\d+(\.\d+)?$/.test(x)) ?? 1),
		timing: t.find((x) => TIMING.test(x)) ?? "ease",
	};
}

/**
 * The animations a rendered tree would run, resolved through the cascade: layered (kit) rules lose to unlayered ones,
 * then specificity, then order; `animation` and the longhands `animation-duration` / `animation-iteration-count`
 * apply in that order, so an app rule that only sets the iteration count changes what the kit's shorthand declared.
 * `count` is `Infinity` for `infinite`. Elements with no animation (or `none`) are left out.
 */
export function loops(root: Element): Loop[] {
	const hit = [...document.styleSheets].flatMap((sheet) => {
		return [...rulesOf(sheet.cssRules)].map((rule) => ({ rule, layered: layered.has(sheet) }));
	});
	const matches = (el: Element, sel: string) => {
		try {
			return el.matches(sel);
		} catch {
			return false; // a selector happy-dom cannot parse (`:is([data-style=...], :root:not(...))`) matches nothing here
		}
	};
	/** `var(--x)` -> the value some `:root` rule gives `--x` (the kit's tokens). */
	const resolve = (v: string): string =>
		v.replace(/var\((--[\w-]+)(?:,\s*([^)]*))?\)/g, (_, name, fallback = "") => {
			const decl = hit
				.map(({ rule }) => rule.style.getPropertyValue(name))
				.filter(Boolean)
				.pop();
			return decl ? resolve(decl.trim()) : fallback;
		});
	const out: Loop[] = [];
	for (const el of [root, ...root.querySelectorAll("*")]) {
		for (const pseudo of ["", "::before", "::after"]) {
			const decls: { layered: boolean; spec: number; order: number; prop: string; value: string }[] = [];
			hit.forEach(({ rule, layered }, order) => {
				for (const sel of rule.selectorText.split(/,(?![^(]*\))/).map((x) => x.trim())) {
					if ((PSEUDO.exec(sel)?.[0] ?? "") !== pseudo || !matches(el, sel.replace(PSEUDO, ""))) continue;
					for (const prop of [
						"animation",
						"animation-name",
						"animation-duration",
						"animation-iteration-count",
						"animation-timing-function",
					]) {
						const value = rule.style.getPropertyValue(prop);
						if (value) decls.push({ layered, spec: specificity(sel), order, prop, value: resolve(value) });
					}
				}
			});
			decls.sort((a, b) => +!a.layered - +!b.layered || a.spec - b.spec || a.order - b.order);
			let loop = { name: "none", seconds: 0, count: 1, timing: "ease" };
			for (const { prop, value } of decls) {
				if (prop === "animation") loop = parseAnimation(value);
				else if (prop === "animation-name") loop.name = value;
				else if (prop === "animation-duration") loop.seconds = secondsOf(value);
				else if (prop === "animation-timing-function") loop.timing = value.trim();
				else loop.count = value.trim() === "infinite" ? Infinity : Number(value);
			}
			if (loop.name !== "none")
				out.push({ label: `${el.tagName.toLowerCase()}.${[...el.classList].join(".")}${pseudo}`, ...loop });
		}
	}
	return out;
}

/** The delay of `prop` in the winning `transition` of `el` itself; undefined when it changes at once. */
export function delayOf(el: Element, prop: string): string | undefined {
	const label = `${el.tagName.toLowerCase()}.${[...el.classList].join(".")}`;
	const text = winners(el, ["transition"]).find(([l]) => l === label)?.[1] ?? "";
	const parts = text.split(/,(?![^(]*\))/).map((t) => t.trim().split(/\s+(?![^(]*\))/));
	return parts.find(([name]) => name === prop)?.[3];
}

/**
 * Whether an element between `el` and `top` scrolls vertically by the loaded styles (happy-dom has no layout), with the
 * kit's sheet `css` (which it imports beside the component, inside `@layer`) added.
 */
export async function scrollsWithin(el: Element, top: Element, css: string) {
	const sheet = Object.assign(document.createElement("style"), {
		textContent: unlayer(await Bun.file(css).text()),
	});
	document.head.prepend(sheet);
	const rules = [...document.styleSheets].flatMap((s) => [...rulesOf(s.cssRules)]);
	let found = false;
	for (let e = el.parentElement; e && e !== top && !found; e = e.parentElement) {
		let win = { spec: -1, value: "" };
		for (const rule of rules) {
			const value = rule.style.getPropertyValue("overflow-y") || rule.style.getPropertyValue("overflow");
			if (!value) continue;
			for (const sel of rule.selectorText.split(/,(?![^(]*\))/).map((x) => x.trim())) {
				const spec = specificity(sel);
				if (!PSEUDO.test(sel) && spec >= win.spec && e.matches(sel)) win = { spec, value };
			}
		}
		found = /^(auto|scroll)/.test(win.value);
	}
	sheet.remove();
	return found;
}
