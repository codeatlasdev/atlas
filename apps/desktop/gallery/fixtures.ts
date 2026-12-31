/**
 * The test of the layout rules, in the engine that judges the scenes: one deliberate fault per rule and its clean twin.
 * `run.ts` asks each pair before any scene, so a rule that went blind, or cries wolf, fails the check.
 */
import type { LayoutRule } from "./layout.ts";

export interface Fixture {
	rule: LayoutRule;
	fault: string;
	clean: string;
	/** A dialog opened as a modal once the fault (or its twin) is already on the page. */
	then?: string;
}

const ICON = '<svg width="16" height="16"><rect width="16" height="16"/></svg>';
const box = (style: string) =>
	`<div style="width:200px;border:1px solid;font:13px/20px sans-serif;${style}"><p>${"words that need a line break ".repeat(3)}</p></div>`;
const row = (shift: number) =>
	`<div style="display:flex;align-items:center;gap:4px;font:13px/20px sans-serif"><span style="display:flex;position:relative;top:${shift}px">${ICON}</span><span>Label</span></div>`;
const twoLines = `<div style="display:flex;align-items:center;gap:4px;font:13px/20px sans-serif"><span style="display:flex">${ICON}</span><span style="display:flex;flex-direction:column"><b>Name</b><small>where</small></span></div>`;
const two = (margin: number) =>
	`<div style="display:flex;font:13px/20px sans-serif"><button style="width:40px;flex:none;position:relative;left:${margin}px">one</button><button>two</button></div>`;
const layer = (left: number) =>
	`<div class="ca-floating" data-state="open" style="position:fixed;top:10px;left:${left}px;width:200px;height:20px"></div>`;
const menu = (height: number) =>
	`<div class="ca-floating" role="menu" data-state="open" style="position:fixed;top:10px;left:10px;width:200px;height:${height}px;overflow-y:auto"><div role="menuitem" style="height:100px"></div></div>`;
const TOAST = '<p role="status" style="position:fixed;bottom:8px;left:8px">saved</p>';
/** Arrives once the dialog is open, in `into`. */
const later = (into: "body" | "dialog") => `<template data-into="${into}">${TOAST}</template>`;
const card = (again: boolean) =>
	`<div popover="manual" ${again ? "data-raise" : ""} style="inset:auto 8px 8px auto">update ready</div>`;

/** A place that keeps clear of the corner, with its button `bottom` px up and a card in the corner. */
const room = (bottom: number) =>
	`<div data-corner-room style="position:fixed;inset:0"><button style="position:absolute;right:20px;bottom:${bottom}px">send</button></div><div data-corner-card style="position:fixed;right:8px;bottom:8px;width:200px"><div style="height:60px">note</div></div>`;

/** Code with a copy button over its corner: beside its words, and not their icon. */
const copy = (position: "relative" | "absolute") =>
	`<div style="position:relative;display:flex;align-items:flex-start;width:fit-content;height:40px;font:13px/20px sans-serif;padding-right:${position === "absolute" ? 24 : 0}px"><span>total(Item)</span><button aria-label="Copy" style="position:${position};${position === "absolute" ? "right:2px" : "left:6px"};top:9px;display:flex;padding:0;border:0">${ICON}</button></div>`;

/** A screen over the whole window, with something of its own in a corner. */
const cover = (corner: string) =>
	`<div data-native-cover style="position:fixed;inset:0;font:13px/20px sans-serif">${corner}</div>`;
const closeAt = (right: number) =>
	cover(`<button style="position:absolute;top:8px;right:${right}px">close</button>`);
const captionAt = (left: number) =>
	cover(`<p style="position:absolute;top:8px;left:${left}px;margin:0">caption</p>`);

const pair = (height: number) =>
	`<div style="display:flex;align-items:center;font:13px/20px sans-serif"><button style="height:28px;margin:0;border:0;background:#36c">Start</button><button aria-label="More" style="height:${height}px;width:24px;margin:0;border:0;background:#36c"></button></div>`;

export const FIXTURES: Fixture[] = [
	{ rule: "spill", fault: box("white-space:nowrap"), clean: box("") },
	{ rule: "offscreen", fault: layer(-50), clean: layer(10) },
	{ rule: "overlap", fault: two(30), clean: two(0) },
	{
		rule: "cut",
		fault: box("white-space:nowrap;overflow:hidden"),
		clean: box("white-space:nowrap;overflow:auto"),
	},
	// A menu whose last lines are hidden though the window has room for all of them.
	{ rule: "cut", fault: menu(80), clean: menu(100) },
	{ rule: "off-line", fault: row(1.5), clean: row(0) },
	// Beside a name over a second line, the icon is on the middle of the two.
	{ rule: "off-line", fault: row(8.5), clean: twoLines },
	// Within half a pixel on the Retina grid, a whole one on the grid of a 1x screen (CI's Mac).
	{ rule: "off-line", fault: row(1.5), clean: row(-0.6) },
	// A button that floats over the corner of a code block (copy) has its own place, whatever word of the code ends near it.
	{ rule: "off-line", fault: copy("relative"), clean: copy("absolute") },
	// Raised while the dialog is open: beside it is the fault, inside it the twin.
	{
		rule: "under-scrim",
		fault: `<dialog>question</dialog>${later("body")}`,
		clean: `<dialog>question</dialog>${later("dialog")}`,
	},
	// On screen before the dialog: put back into the top layer it covers the dialog; left alone it stays under it.
	{
		rule: "over-modal",
		fault: card(true),
		clean: card(false),
		then: "<dialog>settings</dialog>",
	},
	{ rule: "under-notice", fault: room(20), clean: room(100) },
	// Windows and Linux draw their buttons on the right, macOS on the left.
	{ rule: "under-window-buttons", fault: closeAt(8), clean: closeAt(150) },
	{ rule: "under-window-buttons", fault: captionAt(8), clean: captionAt(90) },
	{ rule: "uneven-pair", fault: pair(32), clean: pair(28) },
];
