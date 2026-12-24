import { m } from "#lib/i18n/m.ts";
import { kbd } from "#lib/keys.ts";
import { shortcutFor } from "#lib/keymap.svelte.ts";

/** Guided tour: step list and pure sequencing (anchors are `[data-tour="<anchor>"]`). */

export interface TourStep {
	id: string;
	/** `data-tour` value of the element to spotlight. */
	anchor: string;
	/** The copy is read when the card is drawn (a getter), so a language switch shows at once. */
	readonly title: string;
	readonly body: string;
	/** Command whose key the card offers. */
	command?: string;
	/** Preferred card side relative to the anchor. */
	side: "right" | "left" | "bottom" | "top";
}

const step = (
	id: string,
	anchor: string,
	side: TourStep["side"],
	title: () => string,
	body: () => string,
	command?: string,
): TourStep => ({
	id,
	anchor,
	side,
	command,
	get title() {
		return title();
	},
	get body() {
		return body();
	},
});

/** What a person gets stuck on, in the order they meet it: at most six short steps. */
export const TOUR_STEPS: TourStep[] = [
	step(
		"sidebar",
		"sidebar",
		"right",
		() => m.onboarding_tour_sidebar_title(),
		() => m.onboarding_tour_sidebar_body(),
	),
	step(
		"left",
		"left-tabs",
		"right",
		() => m.onboarding_tour_left_title(),
		() => m.onboarding_tour_left_body(),
		"workspace::ToggleLeftDock",
	),
	step(
		"new-tab",
		"new-tab",
		"bottom",
		() => m.onboarding_tour_new_tab_title(),
		() => m.onboarding_tour_new_tab_body(),
		"workspace::NewTerminal",
	),
	step(
		"back",
		"sidebar-toggle",
		"bottom",
		() => m.onboarding_tour_back_title(),
		// Without a key for it, zoom is named by its command.
		() =>
			m.onboarding_tour_back_body({
				zoom: shortcutFor("workspace::ToggleZoom") ?? m.shell_commands_toggle_pane_zoom(),
			}),
		"shell::ToggleSidebar",
	),
	step(
		"palette",
		"palette",
		"bottom",
		() => m.onboarding_tour_palette_title(),
		() => m.onboarding_tour_palette_body(),
		"atlas::Jump",
	),
];

/** ⌘K is the terminal's clear: the key that jumps from a terminal instead, when ⌘K still is one of Jump's. */
export function terminalJump(jumpKeys: string[], mac?: boolean): { clear: string; jump: string } | undefined {
	const clear = kbd("cmd-k", mac);
	const jump = jumpKeys.find((k) => k !== clear);
	if (jump && jumpKeys.includes(clear)) return { clear, jump };
}

/** Steps whose anchor is currently on screen, in tour order. */
export function visibleSteps(steps: TourStep[], has: (anchor: string) => boolean): TourStep[] {
	return steps.filter((s) => has(s.anchor));
}

/** Index after `i`, or `null` past the last step (= finish). */
export function nextIndex(i: number, length: number): number | null {
	return i + 1 < length ? i + 1 : null;
}

/** Index before `i`; stays on the first step. */
export function prevIndex(i: number): number {
	return Math.max(0, i - 1);
}

/**
 * Keep the user on the same step when the visible list changes (resize, a dock
 * opening): index of `currentId` in `steps`, else the closest valid index.
 */
export function reanchor(steps: TourStep[], currentId: string | undefined, fallback: number): number {
	const i = currentId ? steps.findIndex((s) => s.id === currentId) : -1;
	return i >= 0 ? i : Math.min(Math.max(0, fallback), Math.max(0, steps.length - 1));
}

export interface Box {
	x: number;
	y: number;
	w: number;
	h: number;
}

/**
 * Card position next to `target`, flipped to the opposite side when the preferred
 * one does not fit, then clamped inside the viewport.
 */
export function placeCard(
	target: Box,
	card: { w: number; h: number },
	view: { w: number; h: number },
	side: TourStep["side"],
	gap = 14,
	margin = 12,
): { x: number; y: number; side: TourStep["side"] } {
	const room = {
		right: view.w - (target.x + target.w) - gap - margin,
		left: target.x - gap - margin,
		bottom: view.h - (target.y + target.h) - gap - margin,
		top: target.y - gap - margin,
	};
	const need = side === "left" || side === "right" ? card.w : card.h;
	const opposite = { right: "left", left: "right", bottom: "top", top: "bottom" } as const;
	let s = side;
	if (room[s] < need && room[opposite[s]] >= need) s = opposite[s];
	let x: number;
	let y: number;
	if (s === "right" || s === "left") {
		x = s === "right" ? target.x + target.w + gap : target.x - gap - card.w;
		y = target.y + target.h / 2 - card.h / 2;
	} else {
		y = s === "bottom" ? target.y + target.h + gap : target.y - gap - card.h;
		x = target.x + target.w / 2 - card.w / 2;
	}
	x = Math.min(Math.max(margin, x), Math.max(margin, view.w - card.w - margin));
	y = Math.min(Math.max(margin, y), Math.max(margin, view.h - card.h - margin));
	return { x, y, side: s };
}
