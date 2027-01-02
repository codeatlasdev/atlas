<!--
  What the terminal host keeps running (`running_list`, also `atlas machine sessions`): each terminal and chat engine
  with its project, state, memory, processor and age, and what can be done with it.
-->
<script lang="ts">
	import { Button, toast } from "@codeatlasdev/ui";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { SquareTerminal } from "@lucide/svelte";
	import { errText } from "#lib/api.ts";
	import { agentStateLabel } from "#lib/agentState.ts";
	import { usePoll } from "#lib/clock.svelte.ts";
	import { host, hostCall } from "#lib/host.ts";
	import { formatNumber, relativeTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import { showChat } from "#lib/projectChat/chats.svelte.ts";
	import { chats } from "#lib/sessions/chats.svelte.ts";
	import { askEndTerminal, endChat } from "#lib/sessions/end.ts";
	import { keepPeopleRoom, peopleRoom } from "#lib/place/peopleRoom.ts";
	import { requestClose } from "#lib/shell/closeTab.ts";
	import type { AgentState } from "#lib/stores/agents.svelte.ts";
	import { showTab } from "#lib/stores/openAgents.ts";
	import { endDetached, reattach } from "#lib/stores/closedTabs.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { bytes } from "./machine.ts";
	import { machine } from "./machine.svelte.ts";

	interface Running {
		kind: "terminal" | "chat";
		id: string;
		cwd: string;
		project: string;
		agent?: string;
		title?: string | null;
		argv?: string[];
		state: AgentState | "running";
		mem?: number;
		cpu?: number;
		started_ms?: number;
		can_suspend: boolean;
	}

	/** `null`: not read yet, or a hostd that cannot say (an older one): the section is not there. */
	let rows = $state.raw<Running[] | null>(null);

	async function read() {
		rows = await hostCall<{ running: Running[] }>("running_list", {}).then(
			(r) => r?.running ?? null,
			() => null,
		);
	}
	usePoll(
		3000,
		() => machine.open,
		() => void read(),
	);

	const base = (path: string) => path.split(/[\\/]/).findLast(Boolean) ?? path;
	const name = (r: Running) => r.title || r.agent || base(r.argv?.[0] ?? "");
	const about = (r: Running) =>
		[
			base(r.project),
			r.state === "running" ? m.sidebar_kept_running() : agentStateLabel(r.state),
			r.cpu === undefined ? "" : m.panel_running_cpu({ percent: formatNumber(Math.round(r.cpu)) }),
			r.started_ms ? relativeTime(r.started_ms) : "",
		]
			.filter(Boolean)
			.join(" · ");

	const tabOf = (r: Running) =>
		ws.doc.tabs.find((t) => (r.kind === "chat" ? t.conversation === r.id : t.pty === r.id));
	const keptOf = (r: Running) => ws.doc.detached.find((t) => t.pty === r.id);

	async function open(r: Running) {
		const tab = tabOf(r);
		const kept = keptOf(r);
		if (tab) showTab(tab);
		else if (kept) {
			const back = reattach(kept.id);
			if (back) showTab(back);
		} else if (r.kind === "chat") {
			const at = ws.doc.worktrees.find((w) => !w.hostId && w.path === r.cwd) ?? ws.selected;
			if (!at) return;
			ws.select(at.id);
			showChat(at.id, r.agent ?? "", r.id);
		} else {
			const p = (await host.ptyList()).find((p) => p.pty === r.id);
			if (p) ws.watchPty(p, name(r));
		}
		machine.open = false;
	}

	async function end(r: Running) {
		try {
			const tab = tabOf(r);
			const kept = keptOf(r);
			if (r.kind === "chat") {
				await endChat({ conversation: r.id, agent: r.agent ?? "", cwd: r.cwd }, name(r));
			} else if (tab && !tab.watch) await requestClose([tab.id]);
			else {
				// No tab to close: what ending it would lose is asked here.
				const stand = kept ?? {
					id: r.id,
					pty: r.id,
					label: name(r),
					kind: "terminal" as const,
					worktreeId: "",
					groupId: "",
					createdAt: 0,
				};
				if (!(await askEndTerminal(stand, name(r)))) return;
				if (kept) endDetached(kept.id);
				else await host.ptyKill(r.id);
			}
		} catch (e) {
			toast.error(errText(e));
		}
		await read();
	}

	async function suspend(ids: string[]) {
		try {
			for (const conversation of ids) await hostCall("chat_suspend", { conversation });
		} catch (e) {
			toast.error(errText(e));
		}
		await Promise.all([read(), chats.load()]);
	}

	/** The list arrives after the drawer: its room of last time is held, so nothing under it moves. */
	const ROOM = "running";
	let height = $state(0);
	$effect(() => {
		if (rows && height) keepPeopleRoom(ROOM, height);
	});

	const resting = $derived((rows ?? []).filter((r) => r.can_suspend).map((r) => r.id));
</script>

{#if !rows}
	<div style:height="{peopleRoom(ROOM)}px"></div>
{:else}
	<section aria-label={m.panel_running_title()} bind:clientHeight={height}>
		<header>
			<h3>{m.panel_running_title()}</h3>
			{#if resting.length > 1}
				<Button size="sm" variant="ghost" onclick={() => void suspend(resting)}>
					{m.panel_running_suspend_resting()}
				</Button>
			{/if}
		</header>
		{#if !rows.length}
			<p class="quiet">{m.panel_running_none()}</p>
		{/if}
		<ul>
			{#each rows as r (r.kind + r.id)}
				<li>
					{#if r.agent}<AgentLogo agent={r.agent} size={14} />{:else}<SquareTerminal size={14} />{/if}
					<div class="who">
						<div class="line">
							<span class="name">{name(r)}</span>
							{#if r.mem !== undefined}<span class="mem">{bytes(r.mem)}</span>{/if}
						</div>
						<span class="about">{about(r)}</span>
						<div class="act">
							<Button size="sm" onclick={() => void open(r)}>{m.common_action_open()}</Button>
							{#if r.can_suspend}
								<Button size="sm" variant="ghost" onclick={() => void suspend([r.id])}>
									{m.panel_running_suspend()}
								</Button>
							{/if}
							<span class="end">
								<Button size="sm" variant="ghost" tone="danger" onclick={() => void end(r)}>
									{m.sidebar_end()}
								</Button>
							</span>
						</div>
					</div>
				</li>
			{/each}
		</ul>
	</section>
{/if}

<style>
	section {
		padding: 4px 6px 8px;
	}
	header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		min-height: 28px;
	}
	h3 {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
	}
	ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		gap: 10px;
		padding: 6px 0;
	}
	li > :global(svg),
	li > :global(img) {
		flex: none;
		margin-top: 2px;
	}
	.who {
		display: flex;
		flex: 1;
		min-width: 0;
		flex-direction: column;
		gap: 2px;
	}
	.line {
		display: flex;
		justify-content: space-between;
		gap: 8px;
		font-size: 13px;
	}
	.name,
	.about {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.name {
		min-width: 0;
		font-weight: 550;
	}
	.mem {
		flex: none;
		font-variant-numeric: tabular-nums;
	}
	.about,
	.quiet {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.quiet {
		margin: 4px 0 0;
	}
	.act {
		display: flex;
		gap: 4px;
	}
	.end {
		margin-left: auto;
	}
</style>
