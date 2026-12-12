/**
 * The organization as one view (#698, Scenario H): groups, their teams, the crewmates in them placed by who they report
 * to, what each is doing now, and the delegations in flight. A visualization, not the model (RFC 17.5): everything here
 * is a join of what hostd already said (`group_list`, `crewmate_list`, a task's `run.parent`), computed in a pure
 * function the contract tests feed the real fixture.
 *
 * Nothing is hidden because it does not resolve. A crewmate whose team is not one of its group's, or whose manager is
 * not in the group (an older list, a file edited by hand), is placed in the "no team" column or as a root.
 */
import type { Crewmate, CrewmateState, CrewmateStatus, CrewmateTask } from "#lib/crew.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import type { CrewGroup } from "#lib/crew/groups.ts";
import type { Charter, TeamPolicy } from "#lib/crew/org.ts";

/** The longest chain of managers hostd allows; the walk up stops there even on a list it did not validate. */
const MAX_CHAIN = 8;

export type OrgNode = {
	/** `crewmateKey(hostKey, id)`. */
	key: string;
	hostKey: string;
	id: string;
	name: string;
	role: string;
	state: CrewmateState;
	status: CrewmateStatus | undefined;
	/** What its running task is called (the agent's title, else the start of the prompt); absent when it runs nothing. */
	work?: string;
	queued: number;
	/** Something waits for the owner: a held call, a card. */
	needsYou: boolean;
	/** Managers above it in this group. */
	depth: number;
	/** The key of the manager it reports to, when that crewmate is in the same group. */
	managerKey?: string;
	/** The manager is named by the list but is not in this group: shown, not drawn. */
	managerId?: string;
	/** Reports it has in this group. */
	reports: number;
	charter?: Charter;
	/** Where the card sits: a slot in the lane's grid (x across the lane, y by depth). */
	x: number;
	y: number;
};

export type OrgColumn = {
	/** `null` for the crewmates of no team. */
	teamId: string | null;
	name: string | null;
	mission?: string;
	policy?: TeamPolicy;
	nodes: OrgNode[];
	/** First slot and number of slots in the lane's grid. */
	x: number;
	width: number;
};

export type OrgLane = {
	hostKey: string;
	hostName: string;
	/** `null` for the default group. */
	groupId: string | null;
	name: string | null;
	mission?: string;
	paused: boolean;
	columns: OrgColumn[];
	/** Slots across and rows down. */
	width: number;
	height: number;
};

export type OrgEdge = {
	from: string;
	to: string;
	/** `reports`: `from` reports to `to`. `delegation`: `from` handed `to` work that is not over. */
	kind: "reports" | "delegation";
	label?: string;
};

export type OrgView = { lanes: OrgLane[]; edges: OrgEdge[] };

export type OrgServer = { key: string; name: string; groups?: CrewGroup[] };
export type OrgEntry = { hostKey: string; crewmate: Crewmate };

const INFLIGHT: Record<string, true> = { queued: true, running: true, waiting_action: true };

/** The first line of a prompt, cut: a card's name for work that has no title. */
function headline(task: CrewmateTask): string {
	const line = (task.title ?? task.prompt).split("\n")[0].trim();
	return line.length > 80 ? `${line.slice(0, 79)}\u2026` : line;
}

/** The managers above `id` through `managers` (id to manager id), nearest first, never longer than [`MAX_CHAIN`], cycle-safe. */
export function chainOf(id: string, managers: Map<string, string>): string[] {
	const chain: string[] = [];
	let at = id;
	for (;;) {
		const next = managers.get(at);
		if (next === undefined || next === id || chain.includes(next) || chain.length >= MAX_CHAIN) return chain;
		chain.push(next);
		at = next;
	}
}

type Home = { groupId: string | null; hostKey: string };

function laneOf(
	home: Home,
	hostName: string,
	group: CrewGroup | undefined,
	people: OrgEntry[],
	tasks: Map<string, CrewmateTask[]>,
): OrgLane {
	const ids = new Set(people.map((p) => p.crewmate.id));
	// A manager counts only inside the group: an edge that leaves it is not drawn, and the card says who it names.
	const managers = new Map<string, string>();
	for (const p of people) {
		const m = p.crewmate.org?.reports_to;
		if (m !== undefined && ids.has(m)) managers.set(p.crewmate.id, m);
	}
	const reportCount = new Map<string, number>();
	for (const m of managers.values()) reportCount.set(m, (reportCount.get(m) ?? 0) + 1);

	const nodes = new Map<string, OrgNode>();
	for (const { hostKey, crewmate: c } of people) {
		const own = tasks.get(crewmateKey(hostKey, c.id)) ?? [];
		const running = own.find((t) => t.state === "running");
		const manager = managers.get(c.id);
		nodes.set(c.id, {
			key: crewmateKey(hostKey, c.id),
			hostKey,
			id: c.id,
			name: c.name,
			role: c.role,
			state: c.state,
			status: c.status,
			...(running ? { work: headline(running) } : {}),
			queued: c.queued,
			needsYou: c.state === "needs_you" || c.pending_approval != null,
			depth: chainOf(c.id, managers).length,
			...(manager !== undefined ? { managerKey: crewmateKey(hostKey, manager) } : {}),
			...(manager === undefined && c.org?.reports_to !== undefined ? { managerId: c.org.reports_to } : {}),
			reports: reportCount.get(c.id) ?? 0,
			...(c.org?.charter ? { charter: c.org.charter } : {}),
			x: 0,
			y: 0,
		});
	}

	const teams = group?.teams ?? [];
	const known = new Set(teams.map((t) => t.id));
	const placed = (teamId: string | null) =>
		[...nodes.values()]
			.filter((n) => {
				const t = people.find((p) => p.crewmate.id === n.id)?.crewmate.org?.team;
				return teamId === null ? t === undefined || !known.has(t) : t === teamId;
			})
			.sort((a, b) => a.depth - b.depth || a.name.localeCompare(b.name) || a.id.localeCompare(b.id));

	const columns: OrgColumn[] = [];
	let x = 0;
	const add = (teamId: string | null) => {
		const t = teams.find((x) => x.id === teamId);
		const members = placed(teamId);
		// Slots across: the most cards on one row of the column.
		const perRow = new Map<number, number>();
		for (const n of members) {
			const k = perRow.get(n.depth) ?? 0;
			n.x = x + k;
			n.y = n.depth;
			perRow.set(n.depth, k + 1);
		}
		const width = Math.max(1, ...perRow.values());
		columns.push({
			teamId,
			name: t?.name ?? null,
			...(t?.mission ? { mission: t.mission } : {}),
			...(t ? { policy: t.policy } : {}),
			nodes: members,
			x,
			width,
		});
		x += width;
	};
	for (const t of teams) add(t.id);
	// The crewmates of no team: always there when anyone is in none, and the only column of a group with no teams.
	if (teams.length === 0 || placed(null).length > 0) add(null);

	return {
		hostKey: home.hostKey,
		hostName,
		groupId: home.groupId,
		name: group?.name ?? null,
		...(group?.mission ? { mission: group.mission } : {}),
		paused: group?.status === "paused",
		columns,
		width: x,
		height: Math.max(1, ...[...nodes.values()].map((n) => n.depth + 1)),
	};
}

/**
 * The organization of every crew server: one lane per group (the groups of a server in its order, then the crewmates of
 * its default group), the cards placed by team and depth, the reporting edges, and the delegations in flight.
 * `tasks` is what the board has loaded, by `crewmateKey`; without it cards show no work and no delegation is drawn.
 */
export function buildOrg(
	all: OrgEntry[],
	servers: OrgServer[],
	hostName: (hostKey: string) => string,
	tasks: Map<string, CrewmateTask[]> = new Map(),
): OrgView {
	const lanes: OrgLane[] = [];
	for (const s of servers) {
		const here = all.filter((e) => e.hostKey === s.key);
		const groups = s.groups ?? [];
		const known = new Set(groups.map((g) => g.id));
		for (const g of groups) {
			lanes.push(
				laneOf(
					{ groupId: g.id, hostKey: s.key },
					hostName(s.key),
					g,
					here.filter((e) => e.crewmate.group === g.id),
					tasks,
				),
			);
		}
		// A crewmate whose group the list did not carry stays with the default group, so it is never hidden.
		const rest = here.filter((e) => e.crewmate.group === undefined || !known.has(e.crewmate.group));
		if (rest.length > 0) {
			lanes.push(laneOf({ groupId: null, hostKey: s.key }, hostName(s.key), undefined, rest, tasks));
		}
	}

	const edges: OrgEdge[] = [];
	const byKey = new Set(lanes.flatMap((l) => l.columns.flatMap((c) => c.nodes.map((n) => n.key))));
	for (const lane of lanes) {
		for (const col of lane.columns) {
			for (const n of col.nodes) {
				if (n.managerKey !== undefined) edges.push({ from: n.key, to: n.managerKey, kind: "reports" });
			}
		}
	}
	for (const [key, list] of tasks) {
		for (const t of list) {
			const parent = t.run?.parent;
			if (t.source !== "delegation" || !parent || !(t.state in INFLIGHT)) continue;
			const hostKey = key.split("\u0000")[0];
			const from = crewmateKey(hostKey, parent.crewmate);
			if (byKey.has(from) && byKey.has(key))
				edges.push({ from, to: key, kind: "delegation", label: headline(t) });
		}
	}
	return { lanes, edges };
}

export type OutlineRow = {
	node: OrgNode;
	/** How far in: 0 for a crewmate that reports to nobody in this team. */
	indent: number;
	/** Whom it reports to when that crewmate is in another team or none: the outline cannot show it by indentation. */
	reportsTo?: string;
};

/**
 * One column as an outline (the list mode, and what a screen reader reads): the roots first, each followed by the
 * crewmates that report to it in this column, indented. Every card of the column is in it exactly once.
 */
export function outlineOf(col: OrgColumn, nameOf: (key: string) => string | undefined): OutlineRow[] {
	const inColumn = new Set(col.nodes.map((n) => n.key));
	const children = new Map<string, OrgNode[]>();
	const roots: OrgNode[] = [];
	for (const n of col.nodes) {
		if (n.managerKey !== undefined && inColumn.has(n.managerKey)) {
			children.set(n.managerKey, [...(children.get(n.managerKey) ?? []), n]);
		} else roots.push(n);
	}
	const rows: OutlineRow[] = [];
	const seen = new Set<string>();
	const walk = (n: OrgNode, indent: number) => {
		if (seen.has(n.key)) return;
		seen.add(n.key);
		const outside =
			n.managerKey !== undefined && !inColumn.has(n.managerKey) ? nameOf(n.managerKey) : undefined;
		rows.push({ node: n, indent, ...(outside !== undefined ? { reportsTo: outside } : {}) });
		for (const c of children.get(n.key) ?? []) walk(c, indent + 1);
	};
	for (const r of roots) walk(r, 0);
	// A cycle on a list hostd did not validate has no root: its cards are still shown.
	for (const n of col.nodes) walk(n, 0);
	return rows;
}

/**
 * What a card holds, top to bottom (name, role, state, work), in px: the card's height is these lines plus its
 * padding and gaps, never a number picked by eye (a fixed 78 px squeezed the role and work lines to 9 px and cut them).
 * OrgView sets the same values as CSS lines, so the box and its content cannot drift apart.
 */
export const CARD = { lines: [18, 15, 14, 15], pad: 8, gap: 2, border: 0.5 } as const;
const cardHeight = Math.ceil(
	CARD.lines.reduce((a, b) => a + b, 0) + CARD.gap * (CARD.lines.length - 1) + CARD.pad * 2 + CARD.border * 2,
);

/** Pixel sizes of the picture. One place, so the layout is the same function the tests run. */
export const SIZE = {
	cardW: 184,
	cardH: cardHeight,
	gapX: 12,
	gapY: 40,
	colPad: 12,
	colHead: 46,
	laneHead: 38,
	laneGap: 22,
} as const;

export type Box = { x: number; y: number; w: number; h: number };

export type Geometry = {
	width: number;
	height: number;
	lanes: { box: Box; columns: Box[] }[];
	/** Where each card is, by `OrgNode.key`. */
	cards: Map<string, Box>;
};

/**
 * Where everything goes, in pixels: lanes stacked, each lane's columns side by side, each card on its slot. Pure, so
 * the edges (which join cards of any lane) and the tests read the same numbers the screen draws.
 */
export function geometry(view: OrgView): Geometry {
	const { cardW, cardH, gapX, gapY, colPad, colHead, laneHead, laneGap } = SIZE;
	const cards = new Map<string, Box>();
	const lanes: Geometry["lanes"] = [];
	let top = 0;
	let widest = 0;
	for (const lane of view.lanes) {
		const rows = lane.height * (cardH + gapY) - gapY;
		const bodyH = colHead + rows + colPad;
		let left = 0;
		const columns: Box[] = [];
		for (const col of lane.columns) {
			const w = colPad * 2 + col.width * (cardW + gapX) - gapX;
			columns.push({ x: left, y: top + laneHead, w, h: bodyH });
			for (const n of col.nodes) {
				cards.set(n.key, {
					x: left + colPad + (n.x - col.x) * (cardW + gapX),
					y: top + laneHead + colHead + n.y * (cardH + gapY),
					w: cardW,
					h: cardH,
				});
			}
			left += w + gapX;
		}
		const width = Math.max(0, left - gapX);
		lanes.push({ box: { x: 0, y: top, w: width, h: laneHead + bodyH }, columns });
		widest = Math.max(widest, width);
		top += laneHead + bodyH + laneGap;
	}
	return { width: widest, height: Math.max(0, top - laneGap), lanes, cards };
}

/** The curve of an edge: from the top of `a` up to the bottom of `b` (or sideways when they are on one row). */
export function edgePath(a: Box, b: Box): string {
	const sameRow = Math.abs(a.y - b.y) < a.h / 2;
	if (sameRow) {
		const [l, r] = a.x < b.x ? [a, b] : [b, a];
		const y = l.y + l.h / 2;
		return `M ${l.x + l.w} ${y} C ${l.x + l.w + 24} ${y}, ${r.x - 24} ${y}, ${r.x} ${y}`;
	}
	const [from, to] = a.y > b.y ? [a, b] : [b, a];
	const x1 = from.x + from.w / 2;
	const y1 = from.y;
	const x2 = to.x + to.w / 2;
	const y2 = to.y + to.h;
	const mid = (y1 + y2) / 2;
	return `M ${x1} ${y1} C ${x1} ${mid}, ${x2} ${mid}, ${x2} ${y2}`;
}

export type Direction = "up" | "down" | "left" | "right";

/**
 * The card an arrow key goes to from `key`: up to its manager, down to its first report, left and right along the row
 * of its lane. `undefined` when there is none. This is how the keyboard follows the edges.
 */
export function neighbour(view: OrgView, key: string, dir: Direction): string | undefined {
	for (const lane of view.lanes) {
		const all = lane.columns.flatMap((c) => c.nodes);
		const here = all.find((n) => n.key === key);
		if (!here) continue;
		if (dir === "up") return here.managerKey;
		if (dir === "down") {
			return all
				.filter((n) => n.managerKey === key)
				.sort((a, b) => a.x - b.x || a.name.localeCompare(b.name))[0]?.key;
		}
		const row = all.filter((n) => n.y === here.y).sort((a, b) => a.x - b.x || a.name.localeCompare(b.name));
		const at = row.findIndex((n) => n.key === key);
		return row[dir === "left" ? at - 1 : at + 1]?.key;
	}
	return undefined;
}
