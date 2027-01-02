/** What the runner asks the page: which controls and fields there are, where they come from, and what each frame held. */
import { layout, LAYERS } from "./layout.ts";
import { source } from "./source.ts";
import type { Frame } from "./states.ts";

const CONTROLS =
	'button, a[href], summary, input[type="checkbox"], input[type="radio"], [role="button"], [role="switch"], [role="checkbox"], [role="tab"], [role="radio"]';
const FIELDS =
	'input:not([type]):not([role="combobox"]), input[type="text"]:not([role="combobox"]), textarea';
const ANCHORS = 'h1, h2, h3, h4, button, label, [role="tab"], nav, [role="toolbar"]';
const DIALOGS = '[role="dialog"], [role="alertdialog"]';
/** Hover and focus marks: they change without the control doing anything. */
const NOISE = / (data-(ca-focus|highlighted|hovered|pressed|focus-visible|focused))="[^"]*"/g;

const visible = (el: Element) => {
	const r = el.getBoundingClientRect();
	// Under something that covers it on purpose: out of reach of the pointer and the keys.
	if (r.width < 2 || r.height < 2 || el.closest("[inert]")) return false;
	return el.checkVisibility({ checkOpacity: false, checkVisibilityCSS: true });
};
/** Toasts are the window's, not the scene's. */
const all = (selector: string) =>
	[...document.querySelectorAll<HTMLElement>(selector)].filter(
		(e) => !e.closest('#atlas-corner [role="status"], #atlas-corner [role="alert"]') && visible(e),
	);

/** Nobody sees a move inside something still fading in. */
const faded = (el: Element | null) => {
	let opacity = 1;
	for (; el && opacity >= 0.5; el = el.parentElement) opacity *= Number(getComputedStyle(el).opacity);
	return opacity < 0.5;
};

/** What the toasts say (the corner also holds cards, which are not one). */
export const toasts = () =>
	[...document.querySelectorAll<HTMLElement>('#atlas-corner [role="status"], #atlas-corner [role="alert"]')]
		.map((e) => e.innerText)
		.join("\n");

/** The layers showing: a new one is what a press, a focus or a right click opened. */
export const layers = () => [...document.querySelectorAll(LAYERS)].filter(visible).length;

/** No motion while boxes are measured: a layer half way through its entrance is nowhere. */
export function still() {
	const style = document.createElement("style");
	style.textContent =
		"*, *::before, *::after, ::backdrop { animation-duration: 0s !important; animation-delay: 0s !important; transition: none !important; }";
	document.head.append(style);
}

/** Behind an open modal dialog nothing is to be pressed: only what is in it, or in a popover over it. */
export const controls = () => {
	const modal = [...document.querySelectorAll("dialog:modal")].at(-1);
	return all(CONTROLS).filter(
		(e) =>
			(!modal || modal.contains(e) || !!e.closest(":popover-open")) &&
			!e.parentElement?.closest("button, a[href]"),
	);
};
export const fields = () => all(FIELDS).filter((e) => !(e as HTMLInputElement).readOnly);
export const dialogs = () => all(DIALOGS).length;

const nameOf = (el: Element): string => {
	const h = el as HTMLInputElement;
	const label = el.getAttribute("aria-label") ?? h.labels?.[0]?.textContent ?? el.getAttribute("title");
	return (label || el.textContent || el.getAttribute("placeholder") || "")
		.replace(/\s+/g, " ")
		.trim()
		.slice(0, 60);
};

export { source, layout, LAYERS };

export interface Target {
	selector: string;
	name: string;
	source: string;
	disabled: boolean;
	chosen: boolean;
	check: boolean;
}

export function describe(el: Element): Target {
	const role = el.getAttribute("role");
	return {
		selector: `${el.tagName.toLowerCase()}${role ? `[role=${role}]` : ""} "${nameOf(el)}"`,
		name: nameOf(el),
		source: source(el),
		disabled: el.matches(":disabled, [aria-disabled='true']"),
		/** Pressing the chosen one of a group again rightly does nothing. */
		chosen:
			el.matches('[aria-selected="true"], [aria-pressed="true"], input[type="radio"]:checked') ||
			el.matches('[role="radio"][aria-checked="true"], [aria-current]:not([aria-current="false"])'),
		check: el.matches('input[type="checkbox"], [role="checkbox"]'),
	};
}

/** The words of two or more that a person reads on screen. */
export function phrases(): string[] {
	const out = new Set<string>();
	const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
	for (let node = walker.nextNode(); node; node = walker.nextNode()) {
		const text = (node.textContent ?? "").replace(/\s+/g, " ").trim();
		if (/\p{L}{2,}\s+\P{L}*\p{L}{2,}/u.test(text) && node.parentElement && visible(node.parentElement))
			out.add(text);
	}
	return [...out];
}

/** The texts of the questions and dialogs showing. */
export const dialogText = () =>
	all(DIALOGS)
		.map((d) => d.innerText)
		.join("\n");

/** Is this control one row's own, in a list whose rows are ticked? Returns how many boxes that list has. */
export function rowAction(el: Element): boolean {
	const boxes = 'input[type="checkbox"], [role="checkbox"]';
	const dialog = el.closest(DIALOGS);
	if (!dialog || el.matches(boxes)) return false;
	for (let row = el.parentElement; row && row !== dialog; row = row.parentElement) {
		const own = row.querySelectorAll(boxes).length;
		if (own) return own === 1 && dialog.querySelectorAll(boxes).length > 1;
	}
	return false;
}

/**
 * What an animation writes by itself: the attributes of what is inside a drawing that says it is animated
 * (`data-animated`, a crewmate's face). Those never settle and are not a change a press made. What it gains or loses,
 * its own attributes and every other drawing still count. The one rule of the two below: at rest, and changed.
 */
const DRAWN = "[data-animated] *";
const animating = (r: MutationRecord) => r.type === "attributes" && (r.target as Element).matches(DRAWN);

/** The page's markup without what animations write. */
function markup(): string {
	const copy = document.body.cloneNode(true) as HTMLElement;
	for (const el of copy.querySelectorAll(DRAWN))
		for (const name of el.getAttributeNames()) el.removeAttribute(name);
	return copy.innerHTML;
}

/** All that a person could see change. */
export function signature() {
	const values = [...document.querySelectorAll<HTMLInputElement>("input, textarea, select")].map(
		(e) => `${e.value}|${e.checked}`,
	);
	const scrolls = [...document.querySelectorAll("*")]
		.filter((e) => e.scrollTop || e.scrollLeft)
		.map((e) => e.scrollTop);
	const field = document.activeElement?.matches("input, textarea") ? nameOf(document.activeElement) : "";
	return markup().replace(NOISE, "") + values.join() + scrolls.join() + field;
}

let mutated = performance.now();
new MutationObserver((records) => {
	if (!records.every(animating)) mutated = performance.now();
}).observe(document, {
	subtree: true,
	childList: true,
	attributes: true,
	characterData: true,
});

/** Resolves once the page has been still for `quiet` ms with no answer due, or after `max` ms. */
export async function settle(pending: () => number, quiet = 150, max = 4000) {
	const start = performance.now();
	mutated = start;
	for (;;) {
		const tick = Promise.withResolvers<void>();
		setTimeout(tick.resolve, 30);
		await tick.promise;
		const now = performance.now();
		// A fade changes nothing in the DOM. Only a short one is a change of screen: a spinner or a pulse is not waited for.
		const fading = document
			.getAnimations()
			.some((a) => a.playState === "running" && Number(a.effect?.getComputedTiming().endTime) <= 1000);
		if ((now - mutated >= quiet && !pending() && !fading) || now - start >= max) return;
	}
}

export const frames: Frame[] = [];
let framesRead = false;
/** The page as a person with "Reduce motion" on has it: the app's own rules for them apply, and scripts are told. */
export function reduceMotion() {
	const query = /\(\s*prefers-reduced-motion\s*(?::\s*(reduce|no-preference)\s*)?\)/g;
	const answer = (text: string) =>
		text.replace(query, (_, want) => (want === "no-preference" ? "(width < 0px)" : "(width >= 0px)"));
	const apply = (rules: CSSRuleList) => {
		for (const rule of rules) {
			if (rule instanceof CSSMediaRule && query.test(rule.media.mediaText))
				rule.media.mediaText = answer(rule.media.mediaText);
			query.lastIndex = 0;
			if ("cssRules" in rule) apply(rule.cssRules as CSSRuleList);
		}
	};
	for (const sheet of document.styleSheets) apply(sheet.cssRules);
	const asked = window.matchMedia.bind(window);
	window.matchMedia = (text) => asked(answer(text));
}

/** Once judged: reading every frame of a page that keeps drawing would keep a core busy. */
export function stopFrames() {
	framesRead = true;
}
export function recordFrames(root: HTMLElement, max = 600) {
	// Read after the paint: a frame callback runs before layout and resize observers, and would report what they are
	// about to put right (a dialog footer drawn stacked that nobody ever sees).
	const painted = new MessageChannel();
	const next = () =>
		requestAnimationFrame(() => {
			painted.port2.postMessage(null);
		});
	painted.port1.onmessage = () => {
		const anchors: Frame["anchors"] = {};
		const seen = new Set<string>();
		// What is still animating in (a dialog scaling up) is not where it is going to be: it is not read yet.
		const animating = document
			.getAnimations()
			.filter((a) => a.playState !== "finished")
			.map((a) => (a.effect as KeyframeEffect | null)?.target);
		for (const el of all(ANCHORS)) {
			if (animating.some((t) => t?.contains(el)) || faded(el)) continue;
			const key = `${el.tagName.toLowerCase()} "${nameOf(el)}" ${source(el)}`;
			// Two of a kind cannot be told apart from one frame to the next.
			if (seen.has(key)) delete anchors[key];
			else {
				seen.add(key);
				const r = el.getBoundingClientRect();
				anchors[key] = [Math.round(r.x), Math.round(r.y)];
			}
		}
		const content = !!root.innerText.trim() || !!root.querySelector("input, button, svg, img, canvas");
		frames.push({ content: content || dialogs() > 0, anchors });
		if (frames.length < max && !framesRead) next();
	};
	next();
}

/**
 * A corner card with a strip nothing is in: a row of it (title and close, body, actions) that ends further from the
 * card's right edge than the card's own padding. The close button takes its corner, never a column (#1525).
 */
/** A dialog's footer whose buttons broke their label in two lines, or are not of one height. */
export function wrappedActions(): { selector: string; source: string; detail: string }[] {
	return [...document.querySelectorAll<HTMLElement>("[data-ca-actions]")].filter(visible).flatMap((bar) => {
		const buttons = [...bar.querySelectorAll<HTMLElement>(":scope > .ca-btn")];
		const found = buttons.flatMap((b) => {
			const label = b.querySelector<HTMLElement>(".ca-btn__label") ?? b;
			const range = document.createRange();
			range.selectNodeContents(label);
			const lines = new Set([...range.getClientRects()].map((r) => Math.round((r.top + r.bottom) / 16)));
			const tall = label.offsetHeight > 1.7 * parseFloat(getComputedStyle(label).fontSize) && lines.size > 1;
			return tall ? [{ b, detail: `"${b.textContent!.trim()}" is broken into two lines` }] : [];
		});
		const heights = buttons.map((b) => b.offsetHeight);
		const tallest = Math.max(...heights);
		if (tallest - Math.min(...heights) > 1)
			found.push({
				b: buttons[heights.indexOf(tallest)]!,
				detail: `the footer's buttons are ${heights.join(", ")}px tall`,
			});
		return found.map(({ b, detail }) => ({ selector: describe(b).selector, source: source(b), detail }));
	});
}

export function cardStrips(): { selector: string; source: string; detail: string }[] {
	return [...document.querySelectorAll<HTMLElement>("[data-corner-card] .notice")].flatMap((notice) => {
		const pad = parseFloat(getComputedStyle(notice).paddingRight);
		const right = notice.getBoundingClientRect().right;
		const rows: { top: number; bottom: number; right: number }[] = [];
		const parts = [...notice.querySelectorAll<HTMLElement>(".title, .body, button")]
			.map((e) => e.getBoundingClientRect())
			.sort((a, b) => a.top - b.top);
		for (const r of parts) {
			const row = rows.find((x) => r.top < x.bottom - 4 && r.bottom > x.top + 4);
			if (!row) rows.push({ top: r.top, bottom: r.bottom, right: r.right });
			else ((row.bottom = Math.max(row.bottom, r.bottom)), (row.right = Math.max(row.right, r.right)));
		}
		return rows
			.map((row, i) => ({ i, gap: Math.round(right - row.right) }))
			.filter((row) => row.gap > pad + 1)
			.map((row) => ({
				selector: describe(notice).selector,
				source: source(notice),
				detail: `row ${row.i + 1} of the card ends ${row.gap}px from its right edge, its padding is ${pad}px`,
			}));
	});
}
