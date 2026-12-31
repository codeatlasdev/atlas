/**
 * Owns: which directory entries and messages belong to a project page: what a crewmate of the project and the person or
 * one of the person's agents of the project said to each other, and what the person and those agents did. Pure.
 */
import type { AgentEntry, AgentMail, AgentName } from "#lib/mail/types.ts";
import { pairs, type Pair } from "#lib/mail/view.ts";

export interface TalkMate {
	hostKey: string;
	hostName: string;
	name: string;
}

export interface TalkTab {
	id: string;
	pty?: string | undefined;
	conversation?: string | undefined;
}

const slug = (s: string) =>
	s
		.replace(/[/\\@]/g, " ")
		.replace(/\s+/g, " ")
		.trim()
		.toLocaleLowerCase();

/** The entry a message to this crewmate is addressed to. */
export function mateEntry(names: readonly AgentEntry[], mate: TalkMate): AgentEntry | undefined {
	return names.find(
		(n) =>
			n.kind === "crewmate" &&
			slug(n.name.split("@")[0]!) === slug(mate.name) &&
			(mate.hostKey ? n.computer === mate.hostName : !n.name.includes("@")),
	);
}

const has = (tab: TalkTab, id: string | undefined) =>
	!!id && (tab.pty === id || tab.conversation === id || tab.id === id);

export const tabEntry = (names: readonly AgentEntry[], tab: TalkTab): AgentEntry | undefined =>
	names.find((n) => has(tab, n.tab));

export interface TalkPair {
	pair: Pair;
	/** Set when a crewmate spoke first to one of the person's agents: the two names. */
	toMine?: { who: string; agent: string } | undefined;
}

/** Newest first. */
export function projectTalk(
	mail: readonly AgentMail[],
	names: readonly AgentEntry[],
	mates: readonly TalkMate[],
	tabs: readonly TalkTab[],
): TalkPair[] {
	const theirs = new Map<AgentName, string>();
	for (const mate of mates) {
		const entry = mateEntry(names, mate);
		if (entry) theirs.set(entry.name, mate.name);
	}
	const mine = (name: AgentName, tab: string | undefined) => {
		const id = tab ?? names.find((n) => n.name === name)?.tab;
		return tabs.some((t) => has(t, id));
	};
	const out: TalkPair[] = [];
	for (const pair of pairs(mail)) {
		const x = pair.first;
		const from = theirs.get(x.from);
		if (from !== undefined) {
			const agent = names.find((n) => n.name === x.to)?.engine ?? x.to.split("@")[0]!.split("/").pop()!;
			if (mine(x.to, x.to_tab)) out.push({ pair, toMine: { who: from, agent } });
			else if (x.to === "person") out.push({ pair });
		} else if (theirs.has(x.to)) {
			if (x.from === "person" || mine(x.from, x.from_tab)) out.push({ pair });
		} else if (
			(x.from === "person" && mine(x.to, x.to_tab)) ||
			(x.to === "person" && mine(x.from, x.from_tab))
		)
			out.push({ pair });
	}
	return out.reverse();
}
