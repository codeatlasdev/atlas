// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import fixture from "#lib/__fixtures__/computers-scene.json";
import { m } from "#lib/i18n/m.ts";
import { cannotStart, runOn, type Remembered } from "./runOn.ts";
import type { Computer } from "./types.ts";
import { addFailure, BLIP_MS, otherHosts, shownLink, stateView } from "./view.ts";

const computers = fixture as Computer[];
const byId = (id: string) => computers.find((c) => c.id === id)!;
const win = byId("n-win");
const NOW = win.since! + 60_000;

const shop = { id: "shop", name: "shop", computer: "n-mac", key: "github.com/acme/shop", parent: null };
const onBuild = { ...shop, id: "shop-box", computer: "n-build" };
const onWin = { ...shop, id: "shop-win", computer: "n-win" };
const projects = [shop, onBuild, onWin];
const nothing: Remembered = { computer: {}, same: {} };
const chose = (computer: string): Remembered => ({ computer: { shop: computer }, same: {} });

test("a break shorter than five seconds says nothing", () => {
	const away = { link: "away" as const, since: 1000 };
	expect(shownLink(away, 1000 + BLIP_MS - 1)).toBe("live");
	expect(shownLink(away, 1000 + BLIP_MS)).toBe("away");
	expect(shownLink({ link: "connecting", since: 1000 }, 1000 + 10)).toBe("live");
	// A first connection has no break to hide.
	expect(shownLink({ link: "connecting" }, 0)).toBe("connecting");
});

test("each state has its own words", () => {
	expect(stateView(byId("n-build"), NOW)).toEqual({ tone: "success", label: m.computers_state_live_ssh() });
	expect(stateView(byId("n-mini"), NOW).label).toBe(m.computers_state_live_direct());
	expect(stateView(byId("n-old"), NOW).label).toBe(m.computers_state_update_needed());
	const away = stateView(win, NOW);
	expect(away.tone).toBe("error");
	expect(away.label).not.toBe(m.computers_state_away());
});

test("one computer asks nothing", () => {
	expect(runOn("shop", projects, computers.slice(0, 1), nothing, NOW).shown).toBe(false);
});

test("the choice kept for the project is used again, with that computer's copy of it", () => {
	const r = runOn("shop", projects, computers, chose("n-build"), NOW);
	expect(r.chosen?.project?.id).toBe("shop-box");
	expect(cannotStart(r)).toBeUndefined();
});

test("a chosen computer that is away stays chosen: work never moves to this one", () => {
	const r = runOn("shop", projects, computers, chose("n-win"), NOW);
	expect(r.chosen?.computer.id).toBe("n-win");
	expect(cannotStart(r)).toContain(win.name);
});

test("a chosen computer that is gone leaves the choice open, not to this computer", () => {
	const r = runOn("shop", projects, computers, chose("n-removed"), NOW);
	expect(r.chosen).toBeUndefined();
	expect(cannotStart(r)).toBe(m.computers_run_gone());
});

test("somebody looking at a copy on another computer stays there", () => {
	expect(runOn("shop-box", projects, computers, chose("n-mac"), NOW).chosen?.computer.id).toBe("n-build");
});

test("a linked worktree runs on the choice of its project", () => {
	const linked = { ...shop, id: "shop-cart", name: "shop-cart", parent: "shop" };
	const r = runOn("shop-cart", [...projects, linked], computers, chose("n-build"), NOW);
	expect(r.chosen?.project?.id).toBe("shop-box");
});

test("a folder with the same name and no origin is only a suggestion until the person says so", () => {
	const local = { ...shop, key: null };
	const there = { ...onBuild, key: null };
	const before = runOn("shop", [local, there], computers, chose("n-build"), NOW);
	expect(before.chosen?.project).toBeUndefined();
	expect(before.chosen?.suggestion?.id).toBe("shop-box");
	expect(cannotStart(before)).toBeDefined();
	const said = { computer: { shop: "n-build" }, same: { "shop|n-build": "shop-box" } };
	expect(runOn("shop", [local, there], computers, said, NOW).chosen?.project?.id).toBe("shop-box");
});

test("another repository with the same name is not the project", () => {
	const other = { ...onBuild, key: "github.com/else/shop" };
	const r = runOn("shop", [shop, other], computers, chose("n-build"), NOW);
	expect(r.chosen?.project).toBeUndefined();
	expect(r.chosen?.suggestion).toBeUndefined();
});

// Owner: one machine showed twice, as a server card and as an SSH row.
test("a saved SSH host is listed apart only while it is no computer and no server", () => {
	expect(otherHosts(["prod", "deploy@prod"], computers, [])).toEqual(["prod"]);
	const servers = ["ssh:atlas-crew@router", "iroh:abc", ""];
	expect(otherHosts(["router", "atlas-crew@router", "deploy@router", "abc"], [], servers)).toEqual([
		"deploy@router",
		"abc",
	]);
});

test("a refused add says what to do, or keeps what the shell said", () => {
	expect(addFailure({ code: "computer.bad_code" }, "x")).toBe(m.computers_why_bad_code());
	expect(addFailure("disk is full", "x")).toContain("disk is full");
});

test("the code of a crew server, typed where a computer is added, says where it goes", () => {
	for (const why of ["pair", "invite"])
		expect(addFailure({ code: "computer.bad_link", args: { why } }, "K7QF2-M9XTP")).toContain(
			"Add a crew server",
		);
	expect(addFailure({ code: "computer.bad_link", args: {} }, "x")).toBe(m.computers_why_bad_link());
});
