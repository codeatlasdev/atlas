/**
 * Owns: the chats, agents and terminals a person can go to from ⌘K, of every project: the open tabs, and the chats
 * that have no tab. What waits for the person comes first, then what is working. Loaded with the first ⌘K
 * (`JumpPalette.svelte`), with the rest of that palette.
 */
import { agentStateLabel } from "#lib/agentState.ts";
import { builtinAgent } from "#lib/agentRegistry.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import type { PaletteItem } from "#lib/components/Palette.svelte";
import { m } from "#lib/i18n/m.ts";
import { computers } from "#lib/computers/computers.svelte.ts";
import { crewWaiting } from "#lib/stores/crewWaiting.svelte.ts";
import { showChat, type ChatSummary } from "#lib/projectChat/chats.svelte.ts";
import { chatWords } from "#lib/projectChat/folderFacts.svelte.ts";
import { hostCall } from "#lib/host.ts";
import { goTab, goWorktree, recentWorktrees, wtLabel } from "#lib/shell/navigate.ts";
import { commandItems } from "#lib/shell/palettes.svelte.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { worktrees } from "#lib/stores/worktrees.svelte.ts";
import { openAgents } from "#lib/stores/openAgents.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { tabLabel } from "#lib/stores/tabLabel.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/** Every chat hostd keeps, whatever its folder; read again each time ⌘K opens. */
let kept = $state.raw<ChatSummary[]>([]);

export async function refresh(): Promise<void> {
	const r = await hostCall<{ chats?: ChatSummary[] }>("chat_list", {}).catch(() => null);
	if (r) kept = dedupeBy(r.chats ?? [], (c) => c.conversation);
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
	const recent = recentWorktrees().flatMap((w) => ws.doc.recentTabs[w.id] ?? []);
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
					label: a?.name ?? ((tab.pty && ws.titles[tab.pty]) || tabLabel(tab)),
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

	const shown = new Set(ws.doc.tabs.map((t) => t.conversation));
	const worktreeAt = new Map(ws.doc.worktrees.map((w) => [w.path, w]));
	const closed = kept.flatMap((c): PaletteItem[] => {
		const w = c.cwd ? worktreeAt.get(c.cwd) : undefined;
		// A chat nothing was said in has no title to find it by.
		const words =
			!c.unreadable &&
			!shown.has(c.conversation) &&
			(c.title ?? chatWords(c.conversation, engineOf(c.agent)));
		if (!w || !words) return [];
		return [
			{
				id: c.conversation,
				rank: c.running ? 1 : 2,
				group: c.running ? m.crew_chat_header_working() : m.shell_commands_group_recent_chats(),
				project: w.repoId,
				label: words,
				description: line(projectOf(w.repoId), w.branch, engineOf(c.agent)),
				run: () => {
					goWorktree(w.id);
					showChat(w.id, c.agent, c.conversation);
				},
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

/** Jump palette: recent terminals and worktrees, every worktree by repo, then the commands. */
export function jumpItems(): PaletteItem[] {
	const items: PaletteItem[] = [];
	items.push(...goItems());
	for (const w of recentWorktrees().slice(0, 6))
		items.push({
			id: w.id,
			group: m.shell_commands_group_recent_worktrees(),
			project: w.repoId,
			label: wtLabel(w.id),
			description: w.path,
			run: () => goWorktree(w.id),
		});
	for (const r of store.sorted.filter((p) => !p.parent))
		for (const p of [r, ...store.projects.filter((x) => x.parent === r.id)])
			items.push({
				id: p.id,
				group: r.name,
				project: r.id,
				label: p.parent ? (ws.worktree(p.id)?.name ?? p.root) : "main",
				// A copy of the project on another computer says which.
				description: [p.branch ?? p.root, computers.elsewhere(p.computer)?.name].filter(Boolean).join(" · "),
				run: () => goWorktree(p.id),
			});
	items.push(...commandItems());
	return items;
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
