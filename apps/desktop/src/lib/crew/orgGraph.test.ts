// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract: the organization view (#698, Scenario H) is a join of the REAL payloads hostd wrote
// (`apps/desktop/src/__fixtures__/crew_org.json`, `crewmate_tasks.json`): groups, teams, the crewmates placed by who they
// report to, what each does now, and the delegations in flight. Nothing is hidden because it does not resolve.
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../testdata/crew/crew_org.json" with { type: "json" };
import tasks from "../../../../../testdata/crew/crewmate_tasks.json" with { type: "json" };
import { crewmateKey } from "./crewmateKey.ts";
import { parseGroups } from "./groups.ts";
import { buildOrg, CARD, chainOf, edgePath, geometry, neighbour, outlineOf, SIZE } from "./orgGraph.ts";
import { normalizeCrewmate } from "./wire.ts";

const H = "ssh:one";
const crewmates = fixture.crewmate_list.crewmates.map(normalizeCrewmate);
const entries = crewmates.map((crewmate) => ({ hostKey: H, crewmate }));
const servers = [{ key: H, name: "box one", groups: parseGroups(fixture.group_list) }];
const hostName = () => "box one";
const k = (id: string) => crewmateKey(H, id);
const nodes = (view) => view.lanes.flatMap((l) => l.columns.flatMap((c) => c.nodes));

describe("the real fixture as one view", () => {
	const view = buildOrg(entries, servers, hostName);

	test("one lane per group, then the default group; every crewmate is in exactly one place", () => {
		expect(view.lanes.map((l) => l.name)).toEqual(["Atlas", null]);
		const ids = nodes(view)
			.map((n) => n.id)
			.sort();
		expect(ids).toEqual(crewmates.map((c) => c.id).sort());
		expect(view.lanes[0].mission).toBe("Keep Atlas shipping.");
	});

	test("columns are the teams, then the crewmates of no team; cards sit by depth", () => {
		const [atlas] = view.lanes;
		expect(atlas.columns.map((c) => c.name)).toEqual(["Builders", null]);
		const builders = atlas.columns[0];
		expect(builders.policy).toEqual({ rules: 1, budget: true });
		expect(builders.nodes.map((n) => [n.id, n.depth])).toEqual([
			["crewmate-aria", 1],
			["crewmate-bo", 2],
		]);
		const boss = atlas.columns[1].nodes[0];
		expect([boss.id, boss.depth, boss.reports]).toEqual(["crewmate-boss", 0, 1]);
		expect(atlas.height).toBe(3);
		// Two columns of one slot: no two cards on one slot.
		const slots = nodes(view)
			.filter((n) => n.hostKey === H && view.lanes[0].columns.some((c) => c.nodes.includes(n)))
			.map((n) => `${n.x},${n.y}`);
		expect(new Set(slots).size).toBe(slots.length);
	});

	test("reporting edges point from the report to its manager", () => {
		expect(view.edges.filter((e) => e.kind === "reports")).toEqual([
			{ from: k("crewmate-aria"), to: k("crewmate-boss"), kind: "reports" },
			{ from: k("crewmate-bo"), to: k("crewmate-aria"), kind: "reports" },
		]);
	});

	test("a crewmate of the default group is a lane of its own with no name", () => {
		expect(view.lanes[1].name).toBeNull();
		expect(view.lanes[1].columns).toHaveLength(1);
		expect(view.lanes[1].columns[0].nodes.map((n) => n.id)).toEqual(["crewmate-lone"]);
	});
});

describe("work and delegations in flight", () => {
	// The real task records of a delegation (`crewmate_tasks.json`), given this fixture's crewmates.
	const delegated = (parent: string, over = {}) => ({
		...tasks.tasks[4],
		run: { ...tasks.tasks[4].run, parent: { crewmate: parent, task: "t-parent" } },
		...over,
	});
	const running = { ...tasks.tasks[4], source: "chat", state: "running", title: "Port the settings screen" };

	test("a running task names the work and a delegation that is not over is an edge", () => {
		const map = new Map([
			[k("crewmate-bo"), [delegated("crewmate-aria")]],
			[k("crewmate-aria"), [running]],
		]);
		const view = buildOrg(entries, servers, hostName, map);
		expect(nodes(view).find((n) => n.id === "crewmate-aria").work).toBe("Port the settings screen");
		const edge = view.edges.find((e) => e.kind === "delegation");
		expect([edge.from, edge.to]).toEqual([k("crewmate-aria"), k("crewmate-bo")]);
		expect(edge.label.length).toBeGreaterThan(0);
	});

	test("a delegation that is over, or a task another trigger started, is no edge", () => {
		const map = new Map([
			[
				k("crewmate-bo"),
				[delegated("crewmate-aria", { state: "done" }), delegated("crewmate-aria", { source: "trigger" })],
			],
		]);
		expect(buildOrg(entries, servers, hostName, map).edges.filter((e) => e.kind === "delegation")).toEqual(
			[],
		);
	});

	test("a delegation from a crewmate this view does not have is not drawn", () => {
		const map = new Map([[k("crewmate-bo"), [delegated("crewmate-ghost")]]]);
		expect(buildOrg(entries, servers, hostName, map).edges.filter((e) => e.kind === "delegation")).toEqual(
			[],
		);
	});
});

describe("what does not resolve is shown, never hidden", () => {
	const aria = crewmates.find((c) => c.id === "crewmate-aria");
	const bo = crewmates.find((c) => c.id === "crewmate-bo");

	test("a team the list did not carry puts the card in the column of no team", () => {
		const stray = [{ hostKey: H, crewmate: { ...bo, org: { ...bo.org, team: "team-from-elsewhere" } } }];
		const view = buildOrg(stray, servers, hostName);
		expect(view.lanes[0].columns.map((c) => c.name)).toEqual(["Builders", null]);
		expect(view.lanes[0].columns[1].nodes.map((n) => n.id)).toEqual(["crewmate-bo"]);
	});

	test("a manager outside the group is named on the card and no edge is drawn", () => {
		const view = buildOrg([{ hostKey: H, crewmate: bo }], servers, hostName);
		const n = nodes(view)[0];
		expect([n.managerKey, n.managerId, n.depth]).toEqual([undefined, "crewmate-aria", 0]);
		expect(view.edges).toEqual([]);
	});

	test("a cycle on a list hostd did not validate still shows every card, and the walk ends", () => {
		const loop = [
			{ hostKey: H, crewmate: { ...aria, org: { ...aria.org, reports_to: "crewmate-bo" } } },
			{ hostKey: H, crewmate: { ...bo, org: { ...bo.org, reports_to: "crewmate-aria" } } },
		];
		const view = buildOrg(loop, servers, hostName);
		expect(
			nodes(view)
				.map((n) => n.id)
				.sort(),
		).toEqual(["crewmate-aria", "crewmate-bo"]);
		expect(
			chainOf(
				"a",
				new Map([
					["a", "b"],
					["b", "a"],
				]),
			),
		).toEqual(["b"]);
		const col = view.lanes[0].columns[0];
		expect(
			outlineOf(col, () => undefined)
				.map((r) => r.node.id)
				.sort(),
		).toEqual(["crewmate-aria", "crewmate-bo"]);
	});

	test("a server with no groups is one lane with every crewmate, as the list always showed", () => {
		const view = buildOrg(entries, [{ key: H, name: "box one", groups: [] }], hostName);
		expect(view.lanes).toHaveLength(1);
		expect(view.lanes[0].name).toBeNull();
		expect(nodes(view)).toHaveLength(crewmates.length);
	});

	test("a crewmate whose group the list did not carry stays in the default group", () => {
		const view = buildOrg(entries, [{ key: H, name: "box one", groups: [] }], hostName);
		expect(nodes(view).find((n) => n.id === "crewmate-aria")).toBeDefined();
	});
});

describe("the outline is the same graph as text", () => {
	const view = buildOrg(entries, servers, hostName);
	const names = new Map(crewmates.map((c) => [k(c.id), c.name]));

	test("indented by who reports to whom inside the team, and naming a manager that sits elsewhere", () => {
		const rows = outlineOf(view.lanes[0].columns[0], (key) => names.get(key));
		expect(rows.map((r) => [r.node.name, r.indent, r.reportsTo])).toEqual([
			["Aria", 0, "Boss"],
			["Bo", 1, undefined],
		]);
	});

	test("every card of a column is in it exactly once", () => {
		for (const lane of view.lanes) {
			for (const col of lane.columns) {
				expect(
					outlineOf(col, () => undefined)
						.map((r) => r.node.id)
						.sort(),
				).toEqual(col.nodes.map((n) => n.id).sort());
			}
		}
	});
});

describe("the picture", () => {
	const view = buildOrg(entries, servers, hostName);
	const geo = geometry(view);

	test("every card has a box, no two overlap, and each lies inside its lane", () => {
		expect(geo.cards.size).toBe(crewmates.length);
		const boxes = [...geo.cards.values()];
		for (const [i, a] of boxes.entries()) {
			for (const b of boxes.slice(i + 1)) {
				const apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
				expect(apart).toBe(true);
			}
		}
		for (const [lane, g] of view.lanes.map((l, i) => [l, geo.lanes[i]])) {
			for (const n of lane.columns.flatMap((c) => c.nodes)) {
				const b = geo.cards.get(n.key);
				expect(b.y).toBeGreaterThanOrEqual(g.box.y);
				expect(b.y + b.h).toBeLessThanOrEqual(g.box.y + g.box.h);
				expect(b.x + b.w).toBeLessThanOrEqual(g.box.w);
			}
		}
		expect(geo.height).toBeGreaterThan(0);
	});

	test("a manager is above its report, in the same lane", () => {
		const aria = geo.cards.get(k("crewmate-aria"));
		const boss = geo.cards.get(k("crewmate-boss"));
		const bo = geo.cards.get(k("crewmate-bo"));
		expect(boss.y).toBeLessThan(aria.y);
		expect(aria.y).toBeLessThan(bo.y);
		expect(edgePath(aria, boss)).toMatch(/^M /);
	});

	test("the arrow keys follow the edges and stay put where there is nothing", () => {
		expect(neighbour(view, k("crewmate-bo"), "up")).toBe(k("crewmate-aria"));
		expect(neighbour(view, k("crewmate-aria"), "up")).toBe(k("crewmate-boss"));
		expect(neighbour(view, k("crewmate-boss"), "down")).toBe(k("crewmate-aria"));
		expect(neighbour(view, k("crewmate-boss"), "up")).toBeUndefined();
		expect(neighbour(view, k("crewmate-bo"), "down")).toBeUndefined();
		expect(neighbour(view, k("crewmate-bo"), "left")).toBeUndefined();
		expect(neighbour(view, k("nobody"), "up")).toBeUndefined();
	});

	test("two cards of one row are walked left to right", () => {
		const aria = crewmates.find((c) => c.id === "crewmate-aria");
		const bo = crewmates.find((c) => c.id === "crewmate-bo");
		const flat = [
			{ hostKey: H, crewmate: { ...aria, org: { ...aria.org, reports_to: undefined } } },
			{ hostKey: H, crewmate: { ...bo, org: { ...bo.org, reports_to: undefined } } },
		];
		const row = buildOrg(flat, servers, hostName);
		expect(neighbour(row, k("crewmate-aria"), "right")).toBe(k("crewmate-bo"));
		expect(neighbour(row, k("crewmate-bo"), "left")).toBe(k("crewmate-aria"));
	});
});

test("a card is tall enough for the four lines it holds (name, role, state, work), padding and gaps included", () => {
	const content = CARD.lines.reduce((a, b) => a + b, 0) + CARD.gap * (CARD.lines.length - 1) + CARD.pad * 2;
	// 78 px (the old fixed height) is 7 px short of this: the role and work lines were squeezed to 9 px and cut
	expect(SIZE.cardH).toBeGreaterThanOrEqual(content);
	expect(SIZE.cardH).toBeGreaterThan(78);
});
