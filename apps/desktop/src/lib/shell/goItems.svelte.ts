/**
 * Owns: the chats, agents and terminals a person can go to from ⌘K, of every project: the open tabs, and the sessions
 * that have no tab, of every engine. What waits for the person comes first, then what is working. Loaded with the first ⌘K
 * (`JumpPalette.svelte`), with the rest of that palette.
 */
import type { ProjectView } from "#lib/api.ts";
import { agentStateLabel } from "#lib/agentState.ts";
import { builtinAgent } from "#lib/agentRegistry.ts";
import type { PaletteItem } from "#lib/components/Palette.svelte";
import { m } from "#lib/i18n/m.ts";
import { computers } from "#lib/computers/computers.svelte.ts";
import { crewWaiting } from "#lib/stores/crewWaiting.svelte.ts";
import { goSession, keyOf, listSessions, usable, type Session } from "#lib/projectChat/sessions.ts";
import { goTab, goWorktree, recentWorktrees } from "#lib/shell/navigate.ts";
import { commandItems } from "#lib/shell/palettes.svelte.ts";
import { shell } from "#lib/shell/shell.svelte.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { worktrees } from "#lib/stores/worktrees.svelte.ts";
import { openAgents } from "#lib/stores/openAgents.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { tabName } from "#lib/stores/tabName.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/** The sessions of this computer, whatever their folder; read again each time ⌘K opens. */
let kept = $state.raw<Session[]>([]);
const LIMIT = 300;

export async function refresh(): Promise<void> {
	const r = await listSessions({ cwds: [], limit: LIMIT }).catch(() => null);
	if (r) kept = r.sessions;
}

const projectOf = (repoId: string) => store.projects.find((p) => p.id === repoId)?.name ?? "";
const engineOf = (agent: string) => builtinAgent(agent)?.label ?? agent;
const line = (...parts: (string | null | undefined)[]) => parts.filter(Boolean).join(" · ");

/** What waits is oldest first, as on every list of it; the rest keeps its own order. */
const waitingFirst = (a: PaletteItem, b: PaletteItem) =>
	a.rank! - b.rank! || (a.rank === 0 ? (a.since ?? Infinity) - (b.since ?? Infinity) || 0 : 0);

export function goItems(): PaletteItem[] {
	const agentsByTab = new Map(openAgents().map((a) => [a.tab.id, a]));
	// The tab looked at last comes first among equals.
	const recent = [...new Set(recentWorktrees().map((w) => ws.home(w.id)))].flatMap((id) => ws.mru(id));
	const age = (id: string) => {
		const i = recent.indexOf(id);
		return i < 0 ? recent.length : i;
	};
	const open = ws.doc.tabs
		.filter((t) => t.kind === "chat" || t.kind === "terminal")
		.sort((a, b) => age(a.id) - age(b.id))
		.flatMap((tab): PaletteItem[] => {
			const a = agentsByTab.get(tab.id);
			const w = ws.worktree(a?.at ?? tab.worktreeId);
			if (!w) return [];
			const rank = a?.state === "waiting" || a?.state === "blocked" ? 0 : a?.state === "working" ? 1 : 2;
			return [
				{
					id: tab.id,
					rank,
					since: a?.since,
					group: [
						m.crew_chat_header_needs_you(),
						m.crew_chat_header_working(),
						m.shell_commands_group_recent_chats(),
					][rank]!,
					project: w.repoId,
					label: tabName(tab),
					description: line(
						projectOf(w.repoId),
						a?.branch ?? w.branch,
						a && engineOf(a.agent),
						a && a.state !== "idle" ? agentStateLabel(a.state) : undefined,
					),
					run: (split) => goTab(tab.id, split),
				},
			];
		});

	const shown = new Set(ws.doc.tabs.flatMap((t) => [t.conversation, t.id]));
	const worktreeAt = new Map(ws.doc.worktrees.map((w) => [w.path, w]));
	const closed = kept.flatMap((c): PaletteItem[] => {
		const w = worktreeAt.get(c.cwd);
		// A tab without a conversation is no tab of a session that is no chat yet.
		const here = [c.conversation, c.open?.pane].some((id) => id && shown.has(id));
		if (!w || !c.title || !usable(c) || here) return [];
		const working = c.open?.state === "working";
		return [
			{
				id: keyOf(c),
				rank: working ? 1 : 2,
				group: working ? m.crew_chat_header_working() : m.shell_commands_group_recent_chats(),
				project: w.repoId,
				label: c.title,
				description: line(projectOf(w.repoId), w.branch, engineOf(c.agent)),
				run: () => void goSession(c, { worktreeId: w.id }),
			},
		];
	});
	const mates = crewWaiting.mates.map((c): PaletteItem => ({
		id: `crewmate:${c.hostKey}:${c.id}`,
		rank: c.rank,
		since: c.since,
		group: [m.crew_chat_header_needs_you(), m.crew_chat_header_working(), m.place_group_crewmates()][c.rank]!,
		label: c.name,
		description: c.role.split("\n", 1)[0],
		face: { seed: c.id, look: c.look },
		// Loaded on the choice: the crew's navigation is not part of this list.
		run: () =>
			void import("#lib/crew/workspace/navigate.svelte.ts").then(({ crewNav }) =>
				crewNav.openChat(c.hostKey, c.id),
			),
	}));
	return [...open, ...closed, ...mates].sort(waitingFirst);
}

/**
 * Jump palette: chats and terminals, the projects, then the commands. A worktree is where one of them runs, not a place
 * to go to: it is listed only when what was typed finds it.
 */
export function jumpItems(query = ""): PaletteItem[] {
	const roots = store.sorted.filter((p) => !p.parent);
	const where = (p: ProjectView) => computers.elsewhere(p.computer)?.name ?? p.host?.replace(/^ssh:/, "");
	const projects = roots.map((p): PaletteItem => ({
		id: p.id,
		group: m.shell_chrome_space_dots_projects(),
		project: p.id,
		label: p.name,
		description: line(where(p), p.root),
		run: () => shell.switchTo(p.id),
	}));
	const copies = roots.flatMap((r) => store.projects.filter((p) => p.parent === r.id).map((p) => ({ r, p })));
	const found = copies.map(({ r, p }): PaletteItem => ({
		id: p.id,
		group: m.place_worktrees_title(),
		project: r.id,
		label: ws.worktree(p.id)?.name ?? p.name,
		description: line(r.name, p.branch, where(p)),
		run: () => goWorktree(p.id),
	}));
	return [...goItems(), ...projects, ...(query ? found : []), ...commandItems()];
}

/** Typed text offered as a new worktree name in the project of the current selection. */
export function createItems(q: string): PaletteItem[] {
	if (!q) return [];
	const repoId = store.current?.parent ?? store.current?.id;
	if (!repoId) return [];
	return [
		{
			id: "create",
			group: m.shell_commands_group_create(),
			label: m.shell_commands_create_worktree({ name: q }),
			description: store.projects.find((p) => p.id === repoId)?.name ?? "",
			run: () =>
				void import("#lib/computers/startIn.ts").then(async ({ startIn }) => {
					const there = await startIn(repoId);
					if (there) await worktrees.create({ repoId: there, name: q, agent: agents.defaultAgent });
				}),
		},
	];
}
