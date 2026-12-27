/**
 * What the Machine drawer draws from `machine_why` and `machine_report` (#1528): one colour per kind of owner, names
 * a person knows, memory as one whole and the program to act on. Pure.
 */
import { m } from "#lib/i18n/m.ts";
import type { MachineRunHistory } from "./machine.ts";
import type { OwnerKind, OwnerUse, WhyReport } from "./pressure.ts";

/** One colour per kind, the same in the memory bar, the legend and the rows. */
export const KIND_COLOR: Record<OwnerKind | "system", string> = {
	agent: "oklch(0.66 0.17 300)",
	service: "oklch(0.7 0.12 185)",
	atlas: "oklch(0.66 0.15 255)",
	app: "oklch(0.72 0.13 65)",
	system: "oklch(0.6 0.03 260)",
};

export const kindLabel = (kind: OwnerKind | "system"): string =>
	({
		agent: m.panel_owner_kind_agent,
		service: m.panel_owner_kind_service,
		atlas: m.panel_owner_kind_atlas,
		app: m.panel_owner_kind_app,
		system: m.panel_owner_kind_system,
	})[kind]();

const SHELL = /^(sh|bash|zsh|fish|pwsh|powershell|cmd|login)$/;

/** The name a person knows: never a bundle id or a daemon's. */
export function ownerName(o: Pick<OwnerUse, "name" | "kind" | "stop">): string {
	const name = o.name.replace(/\.exe$/i, "");
	// The fold of every small program (`why::fold`).
	if (name === "other" && o.kind === "app") return m.panel_owner_others();
	if (o.kind === "agent" && SHELL.test(name)) return m.panel_owner_terminal();
	if (/^com\.apple\.WebKit\./.test(name)) return m.panel_owner_web_pages();
	if (name === "WindowServer") return m.panel_owner_screen();
	if (name === "kernel_task" || name === "launchd") return m.panel_owner_kind_system();
	if (/^(mds|mds_stores|mdworker|mdworker_shared)$/.test(name)) return "Spotlight";
	// Any other reverse-DNS id: its last word.
	const id = /^(?:com|org|io|net|br)\.[\w-]+\.(?:[\w-]+\.)*([\w-]+)$/.exec(name);
	return id ? id[1]! : name;
}

export type OwnerIcon =
	"agent" | "terminal" | "service" | "atlas" | "browser" | "chat" | "media" | "code" | "containers" | "app";

const APP_ICONS: [OwnerIcon, RegExp][] = [
	["browser", /chrome|chromium|safari|firefox|edge|brave|arc|opera|webkit/i],
	["chat", /whatsapp|slack|discord|telegram|teams|zoom|signal|messages/i],
	["media", /spotify|youtube|music|vlc|tv/i],
	["containers", /orbstack|docker|colima|qemu|virtual/i],
	["code", /code|cursor|zed|xcode|studio|idea|webstorm|rustc|cargo|node|bun|git/i],
	["terminal", /ghostty|terminal|iterm|warp|kitty|alacritty/i],
];

export function ownerIcon(o: Pick<OwnerUse, "name" | "kind">): OwnerIcon {
	if (o.kind === "atlas") return "atlas";
	if (o.kind === "service") return "service";
	if (o.kind === "agent") return SHELL.test(o.name) ? "terminal" : "agent";
	return APP_ICONS.find(([, re]) => re.test(o.name))?.[0] ?? "app";
}

export interface Segment {
	kind: OwnerKind | "system" | "free";
	/** Percent of the bar. */
	width: number;
	/** What the owners of the kind hold, or what is free. Can add up to more than the computer has: compressed and swapped memory counts. */
	bytes: number;
}

export interface Memory {
	segments: Segment[];
	/** Null when the system does not say. */
	total: number | null;
	free: number | null;
	/** The owners hold more than the memory in use: part of it is compressed or on disk. */
	swapped: boolean;
}

const ORDER = ["agent", "service", "atlas", "app"] as const;

/** Memory as one whole: who holds each part of what is in use, and what is free. */
export function memoryParts(owners: OwnerUse[], total: number | null, freePct: number | null): Memory {
	const by = { agent: 0, service: 0, atlas: 0, app: 0 };
	for (const o of owners) by[o.kind] += o.mem;
	const held = owners.reduce((a, o) => a + o.mem, 0);
	const free = total != null && freePct != null ? (total * freePct) / 100 : null;
	const used = free != null ? total! - free : null;
	const whole = used != null ? Math.max(held, used) : held;
	const share = used != null ? (used / total!) * 100 : 100;
	const width = (n: number) => (whole > 0 ? (n / whole) * share : 0);
	const segments: Segment[] = ORDER.filter((k) => by[k] > 0).map((kind) => ({
		kind,
		width: width(by[kind]),
		bytes: by[kind],
	}));
	if (used != null && used > held)
		segments.push({ kind: "system", width: width(used - held), bytes: used - held });
	if (free != null) segments.push({ kind: "free", width: 100 - share, bytes: free });
	return { segments, total, free, swapped: used != null && held > used };
}

/** The program to act on while the computer is short: the heaviest of what is short, never Atlas itself. */
export function culprit(why: WhyReport): OwnerUse | null {
	if (!why.short) return null;
	const weight = (o: OwnerUse) => (why.short === "load" ? o.cpu : o.mem);
	let best: OwnerUse | null = null;
	for (const o of why.owners) {
		if (o.kind === "atlas" || (o.kind === "app" && o.name === "other")) continue;
		if (!best || weight(o) > weight(best)) best = o;
	}
	return best;
}

/** A label that is only a number (`atlas run --heavy --label 128`) names nothing. */
export const namesSomething = (label: string): boolean => !/^\s*#?\d+\s*$/.test(label);

/** The history worth reading: labels that name something, the longest first. */
export function pastRuns(history: MachineRunHistory[], keep = 8): MachineRunHistory[] {
	return history
		.filter((h) => namesSomething(h.label))
		.toSorted((a, b) => b.avg_s - a.avg_s)
		.slice(0, keep);
}
