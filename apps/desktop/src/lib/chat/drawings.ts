/**
 * Owns: the formulas and diagrams of an answer. Each library loads with the first answer that needs it; what it cannot
 * read stays as the agent wrote it. Both are given untrusted text: Temml with no trust (no links, no HTML), Mermaid in
 * its strict mode (labels are text, no click handlers).
 */
import { themes } from "#lib/stores/theme.svelte.ts";

async function formulas(nodes: HTMLElement[]): Promise<void> {
	const { default: temml } = await import("temml");
	for (const node of nodes) {
		const display = node.hasAttribute("data-display");
		try {
			node.innerHTML = temml.renderToString(node.dataset.tex!, {
				displayMode: display,
				throwOnError: true,
				trust: false,
				maxExpand: 500,
				maxSize: [20, 20],
			});
			node.classList.add("drawn");
		} catch {
			// Half a formula, or one of a dialect of its own.
		}
	}
}

/** The theme's color as `#rrggbb`, over `under`: Mermaid computes with its colors and reads no `color-mix`. */
function inks(at: HTMLElement): (color: string, under?: string) => string {
	const probe = document.createElement("span");
	at.append(probe);
	const canvas = document.createElement("canvas");
	canvas.width = canvas.height = 1;
	const pen = canvas.getContext("2d", { willReadFrequently: true })!;
	return (color, under) => {
		if (!color) return (probe.remove(), "");
		for (const c of under ? [under, color] : [color]) {
			probe.style.color = c;
			pen.fillStyle = getComputedStyle(probe).color;
			pen.fillRect(0, 0, 1, 1);
		}
		const [r, g, b] = pen.getImageData(0, 0, 1, 1).data;
		return `#${[r, g, b].map((n) => n!.toString(16).padStart(2, "0")).join("")}`;
	};
}

let drawn = 0;
/** What was drawn, by theme and source: a message that comes back into view does not draw again. */
const held = new Map<string, string>();
const KEPT = 40;

async function diagrams(blocks: HTMLElement[]): Promise<void> {
	const dark = themes.current?.appearance !== "light";
	const theme = `${themes.current?.name} ${dark}`;
	const { default: mermaid } = await import("mermaid");
	const ink = inks(blocks[0]!);
	const [ground, words, quiet] = [
		ink("var(--ca-surface-base)"),
		ink("var(--ca-text-primary)"),
		ink("var(--ca-text-secondary)"),
	];
	const tint = (share: number) =>
		ink(`color-mix(in oklab, var(--ca-brand-main) ${share}%, var(--ca-surface-base))`);
	const themeVariables = {
		darkMode: dark,
		background: ground,
		primaryColor: tint(18),
		primaryTextColor: words,
		primaryBorderColor: tint(60),
		secondaryColor: tint(10),
		tertiaryColor: tint(5),
		lineColor: quiet,
		textColor: words,
		edgeLabelBackground: ground,
		fontSize: "14px",
	};
	ink("");
	mermaid.initialize({
		startOnLoad: false,
		securityLevel: "strict",
		suppressErrorRendering: true,
		theme: "base",
		themeVariables,
		fontFamily: getComputedStyle(document.body).fontFamily,
		maxTextSize: 20_000,
	});
	for (const block of blocks) {
		const source = block.querySelector("pre code")?.textContent ?? "";
		const key = `${theme} ${source}`;
		let svg = held.get(key);
		try {
			svg ??= (await mermaid.render(`chat-diagram-${++drawn}`, source)).svg;
		} catch {
			continue;
		}
		held.set(key, svg);
		if (held.size > KEPT) held.delete(held.keys().next().value!);
		if (!block.isConnected || block.querySelector(".diagram")) continue;
		const picture = document.createElement("div");
		picture.className = "diagram";
		picture.setAttribute("role", "img");
		picture.setAttribute("aria-label", source);
		picture.innerHTML = svg;
		block.querySelector(".code-head")!.after(picture);
		block.classList.add("drawn");
	}
}

/** Draw what `root` holds. Called once the words are whole. */
export function drawFigures(root: HTMLElement): void {
	const tex = [...root.querySelectorAll<HTMLElement>(".formula:not(.drawn)")];
	if (tex.length) void formulas(tex).catch(() => {});
	const charts = [...root.querySelectorAll<HTMLElement>(".code-block[data-lang='mermaid']:not(.drawn)")];
	if (charts.length) void diagrams(charts).catch(() => {});
}
