/**
 * The test of the layout rules, in the engine that judges the scenes: one deliberate fault per rule and its clean twin.
 * `run.ts` asks each pair before any scene, so a rule that went blind, or cries wolf, fails the check.
 */
import type { LayoutRule } from "./layout.ts";

export interface Fixture {
	rule: LayoutRule;
	fault: string;
	clean: string;
}

const ICON = '<svg width="16" height="16"><rect width="16" height="16"/></svg>';
const card = (style: string) =>
	`<div style="width:200px;border:1px solid;font:13px/20px sans-serif;${style}"><p>${"words that need a line break ".repeat(3)}</p></div>`;
const row = (shift: number) =>
	`<div style="display:flex;align-items:center;gap:4px;font:13px/20px sans-serif"><span style="display:flex;position:relative;top:${shift}px">${ICON}</span><span>Label</span></div>`;
const two = (margin: number) =>
	`<div style="display:flex;font:13px/20px sans-serif"><button style="width:40px;flex:none;position:relative;left:${margin}px">one</button><button>two</button></div>`;
const layer = (left: number) =>
	`<div class="ca-floating" data-state="open" style="position:fixed;top:10px;left:${left}px;width:200px;height:20px"></div>`;
const notice = (inside: boolean) => {
	const toast = '<p role="status" style="position:fixed;bottom:8px;left:8px">saved</p>';
	return `<dialog>${inside ? toast : "question"}</dialog>${inside ? "" : toast}`;
};

export const FIXTURES: Fixture[] = [
	{ rule: "spill", fault: card("white-space:nowrap"), clean: card("") },
	{ rule: "offscreen", fault: layer(-50), clean: layer(10) },
	{ rule: "overlap", fault: two(30), clean: two(0) },
	{
		rule: "cut",
		fault: card("white-space:nowrap;overflow:hidden"),
		clean: card("white-space:nowrap;overflow:auto"),
	},
	{ rule: "off-line", fault: row(1.5), clean: row(0) },
	// The fault's notice is beside the modal dialog, the twin's inside it.
	{ rule: "under-scrim", fault: notice(false), clean: notice(true) },
];
