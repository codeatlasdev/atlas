/**
 * The layout rules, asked of the page as it stands: what is painted outside its box, covered, cut, off its line or under
 * a scrim (#1531). Real geometry, so it only means something in a real engine (`layout.test.ts`).
 */
import { source } from "./source.ts";

export type LayoutRule =
	| "spill"
	| "offscreen"
	| "overlap"
	| "cut"
	| "off-line"
	| "under-scrim"
	| "over-modal"
	| "under-notice"
	| "under-window-buttons"
	| "uneven-pair";

export interface LayoutFinding {
	rule: LayoutRule;
	/** The element at fault. */
	selector: string;
	/** `file:line` of the ancestor that causes it, or of the element. */
	source: string;
	detail: string;
}

/** Sub-pixel rounding is not a fault. */
const SLACK = 1;
const CONTROLS = "button, a[href], input, select, textarea, [role=button], [role=switch], [role=tab]";
/** A layer: what opens over the page. */
export const LAYERS = 'dialog[open], .ca-floating[data-state="open"], [popover]:popover-open';

const name = (el: Element) => {
	const cls = [...el.classList].filter((c) => !c.startsWith("s-") && !c.startsWith("svelte-"))[0];
	const text = (el.getAttribute("aria-label") ?? el.textContent ?? "").replace(/\s+/g, " ").trim();
	return `${el.tagName.toLowerCase()}${cls ? `.${cls}` : ""}${text ? ` "${text.slice(0, 40)}"` : ""}`;
};

const shown = (el: Element) =>
	el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) && !el.closest("[inert]");

const clear = (color: string) => color === "transparent" || /^rgba\(.*,\s*0\)$|\/\s*0\)$/.test(color);

const edged = (css: CSSStyleDeclaration) =>
	!clear(css.backgroundColor) ||
	css.backgroundImage !== "none" ||
	css.boxShadow !== "none" ||
	["Top", "Right", "Bottom", "Left"].some(
		(side) =>
			parseFloat(css.getPropertyValue(`border-${side.toLowerCase()}-width`)) > 0 &&
			!clear(css.getPropertyValue(`border-${side.toLowerCase()}-color`)),
	);

/** Does the element draw an edge a person sees: is text past it "outside the box"? */
function boxed(el: Element, css: CSSStyleDeclaration) {
	if (css.display === "inline" || css.display === "contents") return false;
	return el.matches("button, input, select, textarea, td, th, dialog, .ca-floating") || edged(css);
}

/** The outermost ancestor that hands down the inherited value which keeps the line from breaking or centres it. */
function cause(el: Element, box: Element | null): Element {
	for (const property of ["white-space", "text-transform", "letter-spacing", "text-align"]) {
		const value = getComputedStyle(el).getPropertyValue(property);
		if (["normal", "none", "start", "left", "0px", "collapse"].includes(value)) continue;
		let at = el;
		while (at.parentElement && getComputedStyle(at.parentElement).getPropertyValue(property) === value)
			at = at.parentElement;
		if (at !== document.body && at !== document.documentElement) return at;
	}
	return box ?? el;
}

/** Where `rect`, drawn for `el`, ends up against every box around it. */
function contained(el: Element, rect: DOMRect): { rule: "spill" | "cut"; box: Element | null } | undefined {
	const done = { x: false, y: false };
	/** Past a positioned element, edges further out are not meant to hold it. */
	let held = true;
	for (let at: Element | null = el; at && at !== document.documentElement; at = at.parentElement) {
		const css = getComputedStyle(at);
		const r = at.getBoundingClientRect();
		if (css.display === "contents") continue;
		// A box made to hide its content from the eye (screen-reader text).
		if (r.width <= 2 || r.height <= 2) return;
		for (const [axis, start, end, overflow] of [
			["x", "left", "right", css.overflowX],
			["y", "top", "bottom", css.overflowY],
		] as const) {
			// A line box is taller than its glyphs: a few pixels above or below lose nothing.
			const slack = axis === "x" ? SLACK : Math.max(SLACK, rect.height / 4);
			if (done[axis] || (rect[start] >= r[start] - slack && rect[end] <= r[end] + slack)) continue;
			done[axis] = true;
			// The person scrolls to it.
			if (overflow === "auto" || overflow === "scroll" || at === document.body) continue;
			if (overflow !== "visible") {
				const marked = axis === "x" ? css.textOverflow === "ellipsis" : css.webkitLineClamp !== "none";
				// Wholly outside is not shown at all: a closed section, a slide off stage.
				const gone = rect[start] >= r[end] || rect[end] <= r[start];
				if (!marked && !gone) return { rule: "cut", box: at };
			} else if (held && boxed(at, css)) return { rule: "spill", box: at };
			else done[axis] = false;
		}
		if (css.position === "fixed" || css.position === "absolute") held = false;
		if (at.matches("dialog, .ca-floating, :popover-open")) break;
	}
	if (!done.x && (rect.left < -SLACK || rect.right > innerWidth + SLACK)) return { rule: "spill", box: null };
}

function textRects(node: Node) {
	const range = document.createRange();
	range.selectNodeContents(node);
	return [...range.getClientRects()].filter((r) => r.width >= 1 && r.height >= 1);
}

function* texts(root: Node) {
	const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
	for (let node = walker.nextNode(); node; node = walker.nextNode())
		if (node.textContent?.trim() && node.parentElement && !node.parentElement.closest("svg, option"))
			yield node as Text;
}

function escaped(add: (f: LayoutFinding) => void) {
	const judge = (el: Element, rects: DOMRect[]) => {
		for (const rect of rects) {
			const out = contained(el, rect);
			if (!out) continue;
			const blame = cause(el, out.box);
			const where = out.box ? name(out.box) : "the window";
			add({
				rule: out.rule,
				selector: name(el),
				source: source(blame) || source(el),
				detail:
					out.rule === "cut"
						? `cut by ${where} with no ellipsis and no way to scroll; cause: ${name(blame)}`
						: `painted outside ${where}; cause: ${name(blame)}`,
			});
			return;
		}
	};
	for (const node of texts(document.body)) {
		const el = node.parentElement!;
		if (shown(el)) judge(el, textRects(node));
	}
	for (const el of document.body.querySelectorAll(CONTROLS))
		if (shown(el)) judge(el.parentElement!, [el.getBoundingClientRect()]);
}

function offscreen(add: (f: LayoutFinding) => void) {
	for (const layer of document.querySelectorAll(LAYERS)) {
		const r = layer.getBoundingClientRect();
		if (!shown(layer) || r.width < 2 || !boxed(layer, getComputedStyle(layer))) continue;
		if (
			r.left >= -SLACK &&
			r.top >= -SLACK &&
			r.right <= innerWidth + SLACK &&
			r.bottom <= innerHeight + SLACK
		)
			continue;
		add({
			rule: "offscreen",
			selector: name(layer),
			source: source(layer),
			detail: `the layer is partly outside the window: ${[r.left, r.top, r.right, r.bottom].map(Math.round).join(",")} of ${innerWidth}x${innerHeight}`,
		});
	}
}

/** What a menu hides under its edge is not found: it scrolls only when the window cannot hold all of it. */
function cutMenu(add: (f: LayoutFinding) => void) {
	for (const menu of document.querySelectorAll<HTMLElement>('.ca-floating[role="menu"]')) {
		const hidden = menu.scrollHeight - menu.clientHeight;
		if (hidden <= SLACK || !shown(menu) || menu.scrollHeight > innerHeight - 48) continue;
		add({
			rule: "cut",
			selector: name(menu),
			source: source(menu),
			detail: `${hidden} px of the menu are hidden, and the window (${innerHeight} px) has room for all ${menu.scrollHeight}`,
		});
	}
}

/** A notice floats over the page; a status line that is part of a page is dimmed with it, as meant. */
const floats = (el: Element | null): boolean =>
	!!el && (getComputedStyle(el).position === "fixed" || floats(el.parentElement));

/** In the flow: two of these have no reason to share pixels. */
const flows = (el: Element) => {
	const css = getComputedStyle(el);
	return (
		(css.position === "static" || css.position === "relative") &&
		css.transform === "none" &&
		parseFloat(css.marginLeft) >= 0 &&
		parseFloat(css.marginTop) >= 0 &&
		(el.matches(CONTROLS) || !!el.textContent?.trim()) &&
		shown(el)
	);
};

/** What of the element is painted: its own box, or the pieces of its lines. */
const painted = (el: Element) => [...el.getClientRects()].filter((r) => r.width >= 2 && r.height >= 2);

function overlapping(add: (f: LayoutFinding) => void) {
	for (const parent of document.body.querySelectorAll("*")) {
		if (parent.children.length < 2 || parent.closest("svg")) continue;
		const kids = [...parent.children].filter(flows);
		for (let i = 0; i < kids.length; i++)
			for (let j = i + 1; j < kids.length; j++) {
				const hit = painted(kids[i]).some((a) =>
					painted(kids[j]).some(
						(b) =>
							Math.min(a.right, b.right) - Math.max(a.left, b.left) > SLACK + 1 &&
							Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > Math.min(a.height, b.height) / 4,
					),
				);
				if (hit)
					add({
						rule: "overlap",
						selector: name(kids[j]),
						source: source(parent),
						detail: `painted over ${name(kids[i])}, inside ${name(parent)}`,
					});
			}
	}
}

/**
 * How far an icon's painted centre may sit from the centre of the letters beside it. A 1x screen (CI's Mac) also lays
 * text out on whole pixels, up to half a pixel from where a Retina one has it: there only a fault past 1 px is sure.
 */
const OFF_LINE = devicePixelRatio >= 2 ? 0.5 : 1;
/** Per font: how far below the top of a text's rectangle its baseline is, and how tall its capitals are. */
const fonts = new Map<string, { baseline: number; cap: number }>();

/**
 * An edge as a Retina screen paints it, on half pixels, whatever screen this runs on: CI's Mac has a 1x one, where the
 * same page would read a whole pixel off.
 */
const onGrid = (v: number) => Math.round(v * 2) / 2;

/** The middle of the capital letters of a one line text: what an icon beside it is centred on. */
function middle(node: Text, line: DOMRect) {
	const css = getComputedStyle(node.parentElement!);
	const font = `${css.fontStyle} ${css.fontWeight} ${css.fontSize} ${css.fontFamily}`;
	let metrics = fonts.get(font);
	if (!metrics) {
		// Off to the side, so nothing of the page moves: the same font has the same rectangle and baseline anywhere.
		const probe = document.createElement("div");
		probe.style.cssText = `position:absolute;top:0;left:0;visibility:hidden;line-height:normal;white-space:nowrap;font:${font}`;
		probe.innerHTML =
			'H<span style="display:inline-block;width:0;height:1cap;vertical-align:baseline"></span>';
		document.body.append(probe);
		const cap = probe.lastElementChild!.getBoundingClientRect();
		metrics = {
			baseline: cap.bottom - textRects(probe.firstChild!)[0].top,
			cap: cap.height,
		};
		probe.remove();
		fonts.set(font, metrics);
	}
	const baseline = onGrid(line.top + metrics.baseline);
	return (baseline + onGrid(baseline - metrics.cap)) / 2;
}

/** The middle of what the icon draws, which is not always the middle of its box. */
function drawn(icon: SVGSVGElement) {
	const box = icon.getBoundingClientRect();
	// The `viewBox` onto the box, as `xMidYMid meet` does. `getScreenCTM` gets a shifted `viewBox` wrong in WebKit.
	const view = icon.viewBox.baseVal;
	const scale = view?.width ? Math.min(box.width / view.width, box.height / view.height) : 1;
	const origin = box.top + (view?.width ? (box.height - view.height * scale) / 2 - view.y * scale : 0);
	let top = Infinity;
	let bottom = -Infinity;
	// Points along the strokes: the box WebKit gives for an arc is larger than the arc.
	for (const part of icon.querySelectorAll<SVGGeometryElement>(
		"path, circle, rect, line, polyline, polygon, ellipse",
	)) {
		if (part.closest("defs, clipPath, mask")) continue;
		// The Material icons carry a frame that paints nothing, larger than the icon itself.
		const paint = getComputedStyle(part);
		if (paint.fill === "none" && paint.stroke === "none") continue;
		let matrix = new DOMMatrix();
		for (let at: Element | null = part; at && at !== icon; at = at.parentElement) {
			const own = (at as SVGGraphicsElement).transform?.baseVal.consolidate()?.matrix;
			if (own) matrix = new DOMMatrix([own.a, own.b, own.c, own.d, own.e, own.f]).multiply(matrix);
		}
		const length = part.getTotalLength();
		for (let i = 0; i <= 96; i++) {
			const p = part.getPointAtLength((length * i) / 96);
			const y = origin + matrix.transformPoint({ x: p.x, y: p.y }).y * scale;
			top = Math.min(top, y);
			bottom = Math.max(bottom, y);
		}
	}
	return bottom > top ? (onGrid(top) + onGrid(bottom)) / 2 : undefined;
}

/** An icon beside one line of text sits on the middle of its letters. */
function offLine(add: (f: LayoutFinding) => void) {
	for (const icon of document.body.querySelectorAll("svg")) {
		const box = icon.getBoundingClientRect();
		if (box.width < 8 || box.width > 24 || !shown(icon) || icon.closest("[data-animated]")) continue;
		// The nearest ancestor that also holds words: an icon in its own wrapper still sits beside them.
		let row: Element | null = icon.parentElement;
		for (let up = 0; row && up < 2 && !row.textContent?.trim(); up++) row = row.parentElement;
		if (!row) continue;
		// A button placed over the words (copy, in the corner of a code block) is not in their line.
		const button = icon.closest("button, a");
		if (button && row.contains(button) && row !== button && getComputedStyle(button).position === "absolute")
			continue;
		for (const node of texts(row)) {
			// An icon under an open menu is not beside the menu's words.
			if (!shown(node.parentElement!) || node.parentElement!.closest(LAYERS) !== icon.closest(LAYERS))
				continue;
			const rects = textRects(node);
			const [line] = rects;
			// Beside it: left or right, within a gap, and sharing height. Above or below is another layout.
			if (!line || Math.max(line.left - box.right, box.left - line.right) > 16) continue;
			if (line.left < box.right - SLACK && line.right > box.left + SLACK) continue;
			if (Math.min(line.bottom, box.bottom) - Math.max(line.top, box.top) < box.height / 3) continue;
			// A paragraph, or a title over a second line: the icon answers to the block, not to one line.
			const block = [...row.children].find((c) => c.contains(node) && !c.contains(icon));
			const lines = block ? [...texts(block)].flatMap((t) => textRects(t)) : rects;
			if (lines.some((r) => Math.abs(r.top - line.top) > line.height / 2)) break;
			const at = drawn(icon);
			if (at === undefined) break;
			const off = at - middle(node, line);
			if (Math.abs(off) > OFF_LINE + 0.01)
				add({
					rule: "off-line",
					selector: name(node.parentElement!),
					source: source(row),
					detail: `the icon is ${Math.abs(off).toFixed(2)} px ${off < 0 ? "above" : "below"} the middle of its label's capitals`,
				});
			break;
		}
	}
}

/*
 * The order pieces came in, which the layer rules are about: a floating piece belongs to the layer that was on top
 * when it was born. What was there before a modal stays under it; what is born after is over it and can be pressed.
 */
const NOTICES = '[role="status"], [role="alert"]';
let seq = 0;
const born = new WeakMap<Node, number>();
/** When an element last entered the browser's top layer. */
const raised = new WeakMap<Element, number>();

function stamp(records: MutationRecord[]) {
	for (const r of records) {
		for (const node of r.addedNodes) born.set(node, ++seq);
		// A notice that says something new (the same toast again, a count) is born now.
		const at = r.target instanceof Element ? r.target : r.target.parentElement;
		const notice = at?.closest(NOTICES);
		if (notice) born.set(notice, ++seq);
	}
}
const arrivals = new MutationObserver(stamp);
arrivals.observe(document, {
	subtree: true,
	childList: true,
	characterData: true,
});
for (const [proto, method] of [
	[globalThis.HTMLDialogElement?.prototype, "showModal"],
	[globalThis.HTMLElement?.prototype, "showPopover"],
] as const) {
	const original = (proto as unknown as Record<string, ((...args: unknown[]) => unknown) | undefined>)?.[
		method
	];
	if (!original) continue;
	(proto as unknown as Record<string, unknown>)[method] = function (this: Element, ...args: unknown[]) {
		// What is already in the page came before.
		stamp(arrivals.takeRecords());
		raised.set(this, ++seq);
		return original.apply(this, args);
	};
}

const bornAt = (el: Node | null): number => (el ? (born.get(el) ?? bornAt(el.parentNode)) : 0);

/** A notice born under an open modal is over it; a piece older than the modal is under it. */
function layers(add: (f: LayoutFinding) => void) {
	stamp(arrivals.takeRecords());
	const modals = [...document.querySelectorAll("dialog:modal")];
	if (!modals.length) return;
	const since = Math.max(...modals.map((d) => raised.get(d) ?? 0));
	const outside = (el: Element) => shown(el) && !modals.some((d) => d.contains(el) || el.contains(d));
	for (const notice of document.querySelectorAll(NOTICES)) {
		if (!outside(notice) || !floats(notice) || bornAt(notice) < since) continue;
		const r = notice.getBoundingClientRect();
		if (r.width < 2 || r.height < 2 || !notice.textContent?.trim()) continue;
		const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
		if (hit && notice.contains(hit)) continue;
		add({
			rule: "under-scrim",
			selector: name(notice),
			source: source(notice),
			detail: "a notice raised while this dialog is open is under its scrim: nobody can read it or press it",
		});
	}
	// Only the top layer is over a modal, in the order things entered it.
	for (const piece of document.querySelectorAll("[popover]:popover-open")) {
		if (!outside(piece) || (raised.get(piece) ?? 0) < since || bornAt(piece) > since) continue;
		if (!piece.textContent?.trim()) continue;
		add({
			rule: "over-modal",
			selector: name(piece),
			source: source(piece),
			detail: "it was on screen before the dialog opened and is painted over it",
		});
	}
}

/** What of a rectangle drawn for `el` is on screen: every box around it that scrolls or hides takes its part. */
function visible(el: Element, rect: DOMRect) {
	let { left, top, right, bottom } = rect;
	for (let at: Element | null = el; at && at !== document.documentElement; at = at.parentElement) {
		if (getComputedStyle(at).overflow === "visible") continue;
		const r = at.getBoundingClientRect();
		[left, top] = [Math.max(left, r.left), Math.max(top, r.top)];
		[right, bottom] = [Math.min(right, r.right), Math.min(bottom, r.bottom)];
	}
	return { left, top, right, bottom };
}

/**
 * A place that makes room for notices (`data-corner-room`: the chat) has no card of the corner over what it shows; one
 * that leaves by itself may lie on the conversation, never on the message box.
 */
function underNotice(add: (f: LayoutFinding) => void) {
	const cards = [...document.querySelectorAll("[data-corner-card] > *")]
		.filter(shown)
		.map((c) => [c, c.getBoundingClientRect(), (c as HTMLElement).dataset.kind === "toast"] as const);
	if (!cards.length) return;
	for (const room of document.querySelectorAll("[data-corner-room]")) {
		const drawn: [Element, DOMRect[]][] = [];
		for (const node of texts(room))
			if (shown(node.parentElement!)) drawn.push([node.parentElement!, textRects(node)]);
		for (const el of room.querySelectorAll(CONTROLS))
			if (shown(el)) drawn.push([el, [el.getBoundingClientRect()]]);
		for (const [el, rects] of drawn) {
			// A menu in the top layer is painted over the cards.
			if (el.closest(":popover-open")) continue;
			for (const rect of rects) {
				const a = visible(el, rect);
				const over = cards.find(
					([, b, leaves]) =>
						!(leaves && el.closest("[data-corner-scroll]")) &&
						Math.min(a.right, b.right) - Math.max(a.left, b.left) > SLACK &&
						Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > SLACK,
				);
				if (over)
					add({
						rule: "under-notice",
						selector: name(el),
						source: source(el),
						detail: `covered by the notice ${name(over[0])}`,
					});
			}
		}
	}
}

/**
 * The window's own buttons are drawn over every screen: the traffic lights on the left on macOS, and on Windows and most
 * of Linux what `WindowControls` draws on the right. Nothing of a screen that takes the whole window is under them: a
 * press meant for its Close or Skip closed the window (#1591). Judged for both systems, whatever this one is.
 */
function underWindowButtons(add: (f: LayoutFinding) => void) {
	const full = (r: DOMRect) =>
		r.left <= SLACK && r.top <= SLACK && r.right >= innerWidth - SLACK && r.bottom >= innerHeight - SLACK;
	const covers = [...document.querySelectorAll("[data-native-cover]")].filter(
		(el) => shown(el) && full(el.getBoundingClientRect()),
	);
	if (!covers.length) return;
	const root = document.documentElement;
	const was = root.className;
	const band = document.createElement("div");
	document.body.append(band);
	for (const [system, side, width] of [
		["macOS", "left", "var(--lights-inset, 70px)"],
		["Windows", "right", "var(--caption-controls, 138px)"],
	] as const) {
		// The classes app.html gives the page there.
		root.classList.toggle("opaque-window", system === "Windows");
		root.classList.toggle("custom-chrome", system === "Windows");
		band.style.cssText = `position:fixed;visibility:hidden;top:0;${side}:0;width:${width};height:calc(var(--title-pad, 8px) + var(--title-row, 40px))`;
		const b = band.getBoundingClientRect();
		const under = (r: DOMRect) =>
			Math.min(r.right, b.right) - Math.max(r.left, b.left) > SLACK &&
			Math.min(r.bottom, b.bottom) - Math.max(r.top, b.top) > SLACK;
		for (const cover of covers) {
			const drawn: [Element, DOMRect[]][] = [];
			for (const node of texts(cover)) drawn.push([node.parentElement!, textRects(node)]);
			// A backdrop that takes a press anywhere is not a button somebody aims at.
			for (const el of cover.querySelectorAll(CONTROLS))
				if (!full(el.getBoundingClientRect())) drawn.push([el, [el.getBoundingClientRect()]]);
			for (const [el, rects] of drawn)
				if (shown(el) && rects.some(under))
					add({
						rule: "under-window-buttons",
						selector: name(el),
						source: source(el),
						detail: `under the window's own buttons on ${system}: hard to read, and a press closes the window`,
					});
		}
	}
	band.remove();
	root.className = was;
}

/** Two buttons that touch (Start and its arrow) are one thing to the eye: the same top and the same bottom. */
function uneven(add: (f: LayoutFinding) => void) {
	const press = "button, a[href], [role=button]";
	for (const el of document.body.querySelectorAll(press)) {
		const next = el.nextElementSibling;
		const other = next?.matches(press) ? next : next?.querySelector(press);
		if (!other || !shown(el) || !shown(other)) continue;
		const [a, b] = [el.getBoundingClientRect(), other.getBoundingClientRect()];
		if (Math.abs(b.left - a.right) > 2 || Math.min(a.bottom, b.bottom) <= Math.max(a.top, b.top)) continue;
		if (!edged(getComputedStyle(el)) || !edged(getComputedStyle(other))) continue;
		if (Math.abs(a.top - b.top) > 0.5 || Math.abs(a.bottom - b.bottom) > 0.5)
			add({
				rule: "uneven-pair",
				selector: name(other),
				source: source(other),
				detail: `${b.height.toFixed(1)} px tall beside ${name(el)}, which is ${a.height.toFixed(1)}: use the kit's ButtonGroup with two of the same button`,
			});
	}
}

export function layout(): LayoutFinding[] {
	const found = new Map<string, LayoutFinding>();
	const add = (f: LayoutFinding) => void found.set(`${f.rule}|${f.selector}|${f.source}`, f);
	for (const rule of [
		escaped,
		offscreen,
		cutMenu,
		overlapping,
		offLine,
		layers,
		underNotice,
		underWindowButtons,
		uneven,
	])
		rule(add);
	return [...found.values()];
}
