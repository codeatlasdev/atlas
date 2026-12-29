/**
 * Every scene of the desktop: the `subject` tells the state on its own (it is the whole small mark), the `world` is
 * what the larger sizes add around it. Two situations never share a subject (`scenes.test.ts`).
 */
import {
	accent,
	alert,
	bell,
	box,
	check,
	circle,
	cross,
	faint,
	fill,
	folder,
	funnel,
	ghost,
	head,
	line,
	magnifier,
	parcel,
	plus,
	question,
	quay,
	rack,
	routeIn,
	routeOn,
	sea,
	sheet,
	stars,
	tone,
	trunk,
	windowFrame,
	type Shape,
} from "./parts.ts";

export type Tone = "accent" | "success" | "warning" | "error";

export interface Scene {
	tone?: Tone;
	subject: Shape[];
	world: Shape[];
}

export const SCENES = {
	/* Projects */
	"no-project": {
		subject: [
			fill(circle(30, 30, 24)),
			line("M6 30h48M30 6c-18 14-18 34 0 48M30 6c18 14 18 34 0 48"),
			...plus,
		],
		world: [...sea, stars],
	},
	"pick-worktree": {
		subject: [
			line("M8 56V40c0-8 6-10 12-12l20-8M8 40V8M8 48c10 0 16-2 32 2"),
			fill(circle(8, 8, 5)),
			fill(circle(45, 18, 5)),
			fill(circle(45, 50, 5)),
			["badge", "M36 28l22 9-9.5 3.5L45 50z"],
		],
		world: [...sea, ...routeOn],
	},
	"folder-missing": {
		tone: "warning",
		subject: [folder(ghost), ...question],
		world: [...sea, ...routeIn],
	},
	"not-repo": {
		subject: [folder(fill), ghost("M22 44V28m0 8c8 0 12-2 14-8"), fill(circle(22, 44, 3.5)), ...plus],
		world: [...sea],
	},
	"config-broken": {
		tone: "error",
		subject: [...sheet, line("M22 24h14M22 46h16"), tone("M11 32l10 5 8-7 9 8 8-6 7 4"), ...alert],
		world: [...sea, ...routeIn],
	},
	"no-services": {
		subject: [ghost(box(6, 6, 52, 14)), ghost(box(6, 25, 52, 14)), ghost(box(6, 44, 30, 14)), ...plus],
		world: [...quay, ...sea],
	},

	"empty-config": {
		subject: [...sheet, ghost("M22 24h20M22 34h20M22 44h12"), ...plus],
		world: [...sea],
	},
	"unknown-folder": {
		subject: [folder(fill), line("M27 30a5 5 0 1 1 7 4.6c-1.6.7-2 1.6-2 3.2m0 5v.2")],
		world: [...sea],
	},

	/* Agents and crew */
	"no-agents": {
		subject: [...head(ghost), ghost("M25 33v3M39 33v3M27 43h10"), ...plus],
		world: [...quay, ...sea],
	},
	"nothing-needs-you": {
		tone: "success",
		subject: [...head(fill), line("M22 35q3.5-4 7 0M35 35q3.5-4 7 0M27 42q5 4 10 0"), ...check],
		world: [...sea, faint(circle(136, 24, 9))],
	},
	"empty-board": {
		subject: [
			line("M4 10h16M24 10h16M44 10h16"),
			ghost(box(4, 17, 16, 40, 3)),
			ghost(box(24, 17, 16, 40, 3)),
			ghost(box(44, 17, 16, 40, 3)),
		],
		world: [...sea],
	},
	"no-server": {
		subject: [...rack(ghost), ...plus],
		world: [...sea, ...routeIn],
	},
	"server-unreachable": {
		tone: "error",
		subject: [
			fill(box(1, 18, 22, 18, 3)),
			line("M1 42h22"),
			...rack(tone, 41, 9, 22),
			faint("M25 30h3M37 30h3"),
			tone("M28.5 26l7 8m0-8l-7 8"),
		],
		world: [...sea],
	},
	"server-unread": {
		tone: "warning",
		subject: [...rack(fill, 8), ...question],
		world: [...sea],
	},
	"server-old": {
		subject: [...rack(fill, 8), ["badge", circle(50, 50, 11)], ["cut", "M50 56V45m-5 5l5-5 5 5"]],
		world: [...sea, ...routeIn],
	},
	"server-gone": {
		tone: "warning",
		subject: [...rack(ghost, 8), ["badge", circle(50, 50, 11)], ["cut", "M44.5 50h11"]],
		world: [...sea],
	},
	"no-phone": {
		subject: [
			fill(box(20, 4, 26, 52, 6)),
			line("M29 10h8"),
			accent("M3 20a16 16 0 0 0 0 20M10 25a9 9 0 0 0 0 10"),
			...plus,
		],
		world: [...sea],
	},

	/* Notifications, search, lists */
	"inbox-empty": {
		subject: [...bell],
		world: [...sea, faint(circle(130, 26, 9)), stars],
	},
	"search-idle": {
		subject: [...magnifier, accent("M18 22h20M18 29h14M18 36h18")],
		world: [...sea, ...routeIn],
	},
	"search-none": {
		subject: [...magnifier, ghost(circle(28, 28, 10)), line("M10 58h12M28 58h6")],
		world: [...sea],
	},
	filtered: {
		subject: [...funnel, ghost(circle(50, 48, 9))],
		world: [...sea],
	},
	"no-activity": {
		subject: [ghost(circle(32, 32, 24)), line("M32 18v14l10 7"), faint("M2 32h6M56 32h6")],
		world: [...sea],
	},

	/* Work: source control, pull request, logs, ports, actions */
	"tree-clean": {
		tone: "success",
		subject: [...trunk, fill(circle(20, 32, 4)), ...check],
		world: [...sea, ...routeOn],
	},
	"no-pr": {
		subject: [
			...trunk,
			line("M20 46c0-10 18-8 18-18"),
			fill(circle(38, 24, 4)),
			ghost("M38 20c0-8-8-6-18-10"),
			...plus,
		],
		world: [...sea],
	},
	"default-branch": {
		subject: [line("M18 58V6"), fill(circle(18, 50, 4)), ["badge", "M22 8h30l-8 9 8 9H22z"]],
		world: [...sea],
	},
	"no-commits": {
		subject: [
			ghost("M32 58V6"),
			ghost(circle(32, 14, 6)),
			ghost(circle(32, 34, 6)),
			accent(circle(32, 52, 6)),
		],
		world: [...sea],
	},
	"not-pushed": {
		subject: [
			fill("M18 34a10 10 0 0 1 1-20 15 15 0 0 1 28 3 9 9 0 0 1-1 17z"),
			accent("M32 60V28m-9 9l9-9 9 9"),
		],
		world: [...sea],
	},
	"no-remote": {
		tone: "warning",
		subject: [
			ghost("M18 30a10 10 0 0 1 1-20 15 15 0 0 1 28 3 9 9 0 0 1-1 17z"),
			line("M32 58V48"),
			fill(circle(32, 58, 3.5)),
			tone("M27 36l10 8m0-8l-10 8"),
		],
		world: [...sea],
	},
	"gh-missing": {
		subject: [fill(box(8, 28, 48, 28, 5)), line("M20 42h24"), accent("M32 4v18m-8-8l8 8 8-8")],
		world: [...sea],
	},
	"signed-out": {
		subject: [
			line("M20 28v-8a12 12 0 0 1 24 0v8"),
			fill(box(12, 28, 40, 30, 6)),
			accent("M32 40v8"),
			fill(circle(32, 39, 3)),
		],
		world: [...sea, ...routeIn],
	},
	"repo-unreadable": {
		tone: "error",
		subject: [folder(fill), line("M23 26v22"), fill(circle(23, 31, 3)), fill(circle(23, 43, 3)), ...cross],
		world: [...sea],
	},
	"remote-other": {
		subject: [
			fill("M18 34a10 10 0 0 1 1-20 15 15 0 0 1 28 3 9 9 0 0 1-1 17z"),
			line("M32 34v14"),
			fill(box(22, 48, 20, 12, 3)),
			...question,
		],
		world: [...sea],
	},
	"gh-error": {
		tone: "error",
		subject: [...windowFrame, line("M12 30h24M12 39h12"), ...alert],
		world: [...sea],
	},
	"logs-stopped": {
		subject: [...windowFrame, ["badge", box(25, 31, 14, 14, 2)]],
		world: [...sea],
	},
	"logs-waiting": {
		subject: [...windowFrame, line("M12 29l6 5-6 5"), accent("M26 39h.1M34 39h.1M42 39h.1")],
		world: [...sea, ...routeIn],
	},
	"no-output": {
		subject: [...windowFrame, ["badge", "M27 29l14 9-14 9z"]],
		world: [...sea],
	},
	"no-ports": {
		subject: [
			fill(box(36, 14, 24, 36, 6)),
			line("M44 26v4m8-4v4M44 38h8"),
			fill(box(8, 24, 14, 16, 4)),
			line("M22 28h7m-7 8h7M8 32H1"),
		],
		world: [...sea],
	},

	/* Browser and crashes */
	"page-waiting": {
		subject: [...windowFrame, accent("M20 39h.1M32 39h.1M44 39h.1")],
		world: [...sea, ...routeIn],
	},
	"browser-down": {
		tone: "error",
		subject: [...windowFrame, tone("M10 38h10l4-7 5 14 3-7h4"), ghost("M40 38h14"), ...cross],
		world: [...sea, ...routeIn],
	},
	"tab-crashed": {
		tone: "error",
		subject: [
			fill("M5 16a6 6 0 0 1 6-6h19l-5 14 8 10-7 9 3 11H11a6 6 0 0 1-6-6z"),
			fill("M37 8h16a6 6 0 0 1 6 6v34a6 6 0 0 1-6 6H36l-3-11 7-9-8-10z"),
			tone("M50 22h.1"),
			...alert,
		],
		world: [...sea],
	},

	"no-preview": {
		tone: "warning",
		subject: [...sheet, ghost("M22 26h20M22 36h14"), ...question],
		world: [...sea],
	},

	/* The machine and updates */
	"machine-unavailable": {
		tone: "warning",
		subject: [
			fill("M6 48a26 26 0 1 1 52 0z"),
			line("M14 40l4 2M32 22v5M50 40l-4 2"),
			ghost("M32 48L22 32"),
			...question,
		],
		world: [...sea],
	},
	updating: {
		subject: [...parcel, ["badge", circle(50, 50, 11)], ["cut", "M44.5 50h10m-4-4.5l4.5 4.5-4.5 4.5"]],
		world: [...sea, ...routeIn],
	},
	"update-done": {
		tone: "success",
		subject: [...parcel, ...check],
		world: [...quay, ...sea],
	},
	"update-failed": {
		tone: "error",
		subject: [...parcel, ...cross],
		world: [...sea, ...routeIn, tone("M30 62l8 8m0-8l-8 8")],
	},
} satisfies Record<string, Scene>;

export type SceneName = keyof typeof SCENES;
