<script lang="ts">
	import { computers } from "#lib/computers/computers.svelte.ts";
	import {
		X,
		SquareTerminal,
		LayoutGrid,
		ScrollText,
		FileCode2,
		Bot,
		Zap,
		FileText,
		FileDiff,
		GitBranch,
		GitPullRequest,
		Globe,
	} from "@lucide/svelte";
	import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
	import { pinned } from "#lib/stores/tabs.ts";
	import { hasTermView, reloadTermView } from "#lib/stores/termViews.ts";
	import { errText } from "#lib/api.ts";
	import { toast } from "@codeatlasdev/ui";
	import { docs } from "#lib/editor/docs.svelte.ts";
	import { closeGroup, requestClose } from "#lib/shell/closeTab.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import AgentGlyph from "#lib/components/AgentGlyph.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { host } from "#lib/host.ts";
	import { quick } from "#lib/stores/quick.svelte.ts";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import { fileIcon } from "#lib/icons.ts";
	import { tabSwipe } from "#lib/shell/gestures.ts";
	import { pushZones } from "#lib/shell/nativeSwipe.ts";
	import { useSpace } from "#lib/shell/spaceCtx.ts";
	import { fillStep, mountedTabs } from "./tabMount.ts";
	import Contain from "#lib/errors/Contain.svelte";
	import CrashProbe from "#lib/errors/CrashProbe.svelte";
	import NewTabMenu from "./NewTabMenu.svelte";
	import PointerMenu, { type PointerMenuItem } from "#lib/components/PointerMenu.svelte";
	import { tick } from "svelte";
	import TabStrip from "./TabStrip.svelte";
	import PaneNotice from "./PaneNotice.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { shortBranch } from "#lib/components/sidebar/work.ts";
	import { tabName } from "#lib/stores/tabName.ts";
	import { takeFocus } from "#lib/dom/node.ts";

	let { groupId }: { groupId: string } = $props();
	const space = useSpace();
	let g = $derived(ws.group(groupId));
	let tabs = $derived((g?.order ?? []).map((id) => ws.tab(id)).filter((t): t is Tab => !!t));
	let active = $derived(ws.tab(g?.activeTab));
	// Focus and native views belong to the live space: a mounted neighbour (or a space mid-swipe) never steals them.
	// Under Agents, the Dashboard or a loose file the panes stay mounted but hidden: none of them is focused then.
	let focused = $derived(
		!!g && space.live && ws.view === "worktree" && ws.doc.focusedGroup[g.worktreeId] === groupId,
	);
	/** Tabs mounted at least once stay mounted (`tabMount.ts`): leaving a space unmounts nothing, returning mounts nothing. */
	let seen = $state<Record<string, true>>({});
	$effect(() => {
		const id = g?.activeTab;
		if (id && !seen[id]) seen[id] = true;
	});
	// The native swipe zone of this group says which neighbours exist, i.e. where the active tab is in `order` (`can`
	// reads them inside closures, which the `use:swipe` argument does not track): tell the engine again when it moves.
	$effect(() => {
		void [g?.order.length, g?.order.indexOf(g.activeTab ?? "")];
		pushZones();
	});
	// A space that became current fills in its other tabs one per timer tick: they are hidden, so
	// nothing visible changes, and a 19-editor space never costs a frame. Each filled tab joins `seen`, so it
	// stays mounted for good and a later visit has nothing left to fill.
	let mounted = $derived(
		mountedTabs({
			tabs: tabs.map((t) => t.id),
			active: g?.activeTab,
			seen: new Set(Object.keys(seen)),
		}),
	);
	$effect(() => {
		if (!fillStep({ tabs: tabs.map((t) => t.id), mounted, current: space.current })) return;
		const h = setTimeout(() => {
			const next = tabs.find((t) => !mounted.has(t.id));
			if (next) seen[next.id] = true;
		}, 40);
		return () => clearTimeout(h);
	});
	/** The copy of the project the tab in front runs in; the Panel is of the one looked at. */
	let w = $derived(
		ws.worktree(active && !pinned(active) ? active.worktreeId : (space.worktree?.id ?? g?.worktreeId)),
	);
	// A linked worktree is its own project (its path, its services, its ports), as the header has it.
	const projectAt = (worktreeId: string | undefined) => {
		const at = ws.worktree(worktreeId);
		return store.projects.find((p) => p.id === at?.id) ?? store.projects.find((p) => p.id === at?.repoId);
	};
	let panelLast: string | undefined;
	/** What the Panel shows changes only while it is in front: hidden, it is not built again for every copy visited. */
	let panelOf = $derived.by(() => {
		if (pinned(active) || !panelLast) panelLast = w?.id;
		return projectAt(panelLast);
	});
	/** The branch of a tab that runs in a linked worktree: two files with one name are told apart. */
	const branchOf = (t: Tab) => {
		const at = ws.worktree(t.worktreeId);
		return at && !at.isMain && !pinned(t) ? at.branch || at.name : undefined;
	};
	/** Another tab here has this name: the branch is said in words, as in the sidebar. */
	const twin = (t: Tab) => tabs.some((o) => o.id !== t.id && label(o) === label(t));
	const computerOf = (t: Tab) => ws.worktree(t.worktreeId)?.computer;
	let dropZone = $state<"right" | "bottom" | "center" | null>(null);
	let renaming = $state<string | null>(null);
	let groupEl = $state<HTMLElement | null>(null);

	const ICONS = {
		terminal: SquareTerminal,
		services: LayoutGrid,
		logs: ScrollText,
		config: FileCode2,
		editor: FileText,
		diff: FileDiff,
		pr: GitPullRequest,
		browser: Globe,
	} as const;

	const label = tabName;
	const closeKey = $derived(shortcutFor("pane::CloseActiveItem"));

	/** Right-click on a tab: the actions of its ✕, double click and of the tab menu, on that tab. */
	let menuFor = $state("");
	let pointerMenu: PointerMenu | undefined = $state();

	async function openMenu(e: MouseEvent, id: string) {
		e.preventDefault();
		menuFor = id;
		await tick();
		pointerMenu?.openAt(e.clientX, e.clientY);
	}

	let menuItems = $derived.by((): PointerMenuItem[] => {
		const t = tabs.find((x) => x.id === menuFor);
		if (!t) return [];
		const items: PointerMenuItem[] = [];
		if (!pinned(t))
			items.push(
				{ label: m.common_action_close(), group: 0, run: () => void requestClose([t.id]) },
				{
					label: m.workbench_new_tab_menu_close_others(),
					group: 0,
					run: () => void closeGroup(groupId, t.id),
				},
				{ label: m.workbench_new_tab_menu_close_all(), group: 0, run: () => void closeGroup(groupId) },
				{ label: m.workbench_new_tab_menu_rename_tab(), group: 1, run: () => (renaming = t.id) },
			);
		items.push(
			{ label: m.workbench_new_tab_menu_split_right(), group: 2, run: () => ws.split(groupId, "h", t.id) },
			{ label: m.workbench_new_tab_menu_split_down(), group: 2, run: () => ws.split(groupId, "v", t.id) },
		);
		if (hasTermView(t.id))
			items.push({
				label: m.workbench_new_tab_menu_reload_terminal(),
				group: 3,
				run: () => void reloadTermView(t.id).catch((e) => toast.error(errText(e))),
			});
		return items;
	});

	function onDragOver(e: DragEvent) {
		if (!e.dataTransfer?.types.includes("atlas/tab")) {
			if (active?.pty && e.dataTransfer?.types.includes("text/plain")) e.preventDefault();
			return;
		}
		e.preventDefault();
		const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
		dropZone = e.clientX > r.right - 24 ? "right" : e.clientY > r.bottom - 24 ? "bottom" : "center";
	}

	function onDrop(e: DragEvent) {
		const file = e.dataTransfer?.getData("text/plain");
		if (file && !e.dataTransfer?.types.includes("atlas/tab") && active?.pty) {
			e.preventDefault();
			void host.ptyWrite(active.pty, `'${file.replace(/'/g, "'\\''")}' `);
			return;
		}
		const id = e.dataTransfer?.getData("atlas/tab");
		const zone = dropZone;
		dropZone = null;
		if (!id) return;
		e.preventDefault();
		if (zone === "right") ws.split(groupId, "h", id);
		else if (zone === "bottom") ws.split(groupId, "v", id);
		else ws.moveTab(id, groupId);
	}
</script>

{#if g}
	<div
		class="group"
		bind:this={groupEl}
		class:focused
		role="group"
		onpointerdown={() => ws.focusGroup(groupId)}
		ondragover={onDragOver}
		ondragleave={() => (dropZone = null)}
		ondrop={onDrop}
	>
		<TabStrip
			activeTab={g.activeTab ?? undefined}
			count={tabs.length}
			swipeOptions={tabSwipe(
				groupId,
				() => groupEl,
				() => g?.order ?? [],
				() => g?.activeTab ?? undefined,
			)}
		>
			{#snippet tabList()}
				{#each tabs as t (t.id)}
					{@const Icon = ICONS[t.kind as keyof typeof ICONS] ?? SquareTerminal}
					{@const branch = branchOf(t)}
					<div
						class="tab"
						data-tab-id={t.id}
						class:on={t.id === g.activeTab}
						class:pinned={pinned(t)}
						role="tab"
						tabindex="0"
						aria-selected={t.id === g.activeTab}
						aria-label={pinned(t) ? m.workbench_tab_always_open({ label: label(t) }) : undefined}
						title={pinned(t)
							? m.workbench_tab_always_open({ label: label(t) })
							: branch && `${label(t)} · ${branch}`}
						draggable={!pinned(t)}
						ondragstart={(e) => e.dataTransfer?.setData("atlas/tab", t.id)}
						onclick={() => ws.activate(t.id)}
						oncontextmenu={(e) => openMenu(e, t.id)}
						onkeydown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), ws.activate(t.id))}
						onauxclick={(e) => e.button === 1 && void requestClose([t.id])}
						ondblclick={() => !pinned(t) && (renaming = t.id)}
					>
						{#if t.agent}<AgentLogo agent={t.agent} size={13} /><AgentGlyph
								state={agents.status[t.id]?.state ?? "idle"}
							/>{:else if t.kind === "editor" && t.path}<span class="ico" data-contrast-decorative>
								{@html fileIcon(t.path.split("/").pop() ?? t.label)}
							</span>{:else}<Icon size={13} />{/if}
						{#if renaming === t.id}
							<input
								class="atlas-field rename"
								{@attach takeFocus}
								value={label(t)}
								onblur={() => (renaming = null)}
								onkeydown={(e) => {
									if (e.key === "Enter") {
										const v = (e.currentTarget as HTMLInputElement).value.trim();
										if (v) {
											t.label = v;
											t.customLabel = true;
										}
										renaming = null;
									} else if (e.key === "Escape") renaming = null;
								}}
							/>
						{:else if !pinned(t)}
							<span class="label">{label(t)}</span>
							{#if branch && twin(t)}<small class="at">{shortBranch(branch)}</small>
							{:else if branch}<GitBranch size={10} class="copy" aria-label={branch} />{/if}
							{@const mark = docs.get(t.id)?.mark}
							{#if mark}<span class="mark" role="img" aria-label={mark} title={mark}></span>{/if}
							{#if (t.agent || t.pty) && computers.elsewhere(computerOf(t))}<Lazy
									load={() => import("#lib/computers/ComputerTag.svelte")}
									props={{ id: computerOf(t) }}
								/>{/if}
						{/if}
						{#if !pinned(t)}
							<button
								class="x"
								aria-label={m.workbench_tab_close()}
								title={closeKey ? m.workbench_tab_close_key({ key: closeKey }) : m.workbench_tab_close()}
								onclick={(e) => (e.stopPropagation(), void requestClose([t.id]))}
							>
								<X size={12} />
							</button>
						{/if}
					</div>
				{/each}
			{/snippet}
			{#snippet actions()}
				<NewTabMenu {groupId} worktreeId={w?.id} />
				{#each quick.for(w?.repoId) as q (q.id)}
					<button class="quick" title={q.command} onclick={() => w && quick.run(q, w.id, groupId)}>
						{#if q.kind === "prompt"}<Bot size={12} />{:else}<Zap size={12} />{/if}
						{q.label}
					</button>
				{/each}
			{/snippet}
		</TabStrip>
		<PointerMenu bind:this={pointerMenu} items={menuItems} />
		{#if computers.elsewhere(w?.computer)}<Lazy
				load={() => import("#lib/computers/AwayNotice.svelte")}
				props={{ id: w?.computer }}
			/>{/if}
		<div class="body">
			{#each tabs as t (t.id)}
				{#if mounted.has(t.id)}
					<div class="pane" data-tab={t.id} class:hidden={t.id !== g.activeTab}>
						<Contain
							where="Tab"
							kind={t.kind}
							file={t.path?.split("/").pop()}
							title={m.workbench_tab_error_title({ label: label(t) })}
							hint={m.workbench_tab_error_hint()}
							close={pinned(t) ? undefined : () => void requestClose([t.id])}
						>
							<CrashProbe id={t.id} />
							{#if t.agent && t.kind !== "chat"}
								<Lazy load={() => import("./AgentWhere.svelte")} props={{ tab: t }}>
									<!-- The line's height, so the terminal under it is not resized when it arrives. -->
									{#snippet pending()}<div style="height: 24px; flex: none"></div>{/snippet}
								</Lazy>
							{/if}
							{#if t.kind === "chat"}
								<Lazy
									load={() => import("#lib/components/ChatTab.svelte")}
									props={{ tab: t, focused: focused && t.id === g.activeTab }}
								/>
							{:else if t.kind === "terminal" && t.pty}
								<Lazy
									load={() => import("./TerminalPane.svelte")}
									props={{ t, pty: t.pty, active: t.id === g.activeTab && space.live, focused }}
								/>
							{:else if t.kind === "editor" && t.path}
								<!-- A renamed file is a new component over the same session (`sessionCache.svelte.ts`). -->
								{#key t.path}
									<Lazy
										load={() => import("#lib/components/Editor.svelte")}
										props={{
											tabId: t.id,
											worktreeId: t.worktreeId,
											path: t.path,
											focused: focused && t.id === g.activeTab,
											visible: t.id === g.activeTab && space.live,
										}}
									/>
								{/key}
							{:else if t.kind === "diff"}
								<Lazy
									load={() => import("#lib/components/DiffView.svelte")}
									props={{ worktreeId: t.worktreeId, focused: focused && t.id === g.activeTab }}
								/>
							{:else if t.kind === "browser"}
								<Lazy
									load={() => import("#lib/components/BrowserTab.svelte")}
									props={{ tab: t, visible: t.id === g.activeTab && space.live }}
								/>
							{:else if t.kind === "pr"}
								<Lazy
									load={() => import("#lib/components/PrTab.svelte")}
									props={{ worktreeId: t.worktreeId, focused: focused && t.id === g.activeTab }}
								/>
							{:else if panelOf && t.kind === "services"}
								{#key panelOf.id}
									<Lazy
										load={() => import("#lib/panel/Panel.svelte")}
										props={{ project: panelOf, visible: t.id === g.activeTab && space.live }}
									/>
								{/key}
							{:else if projectAt(t.worktreeId) && t.kind === "logs"}
								<Lazy
									load={() => import("#lib/components/Logs.svelte")}
									props={{ project: projectAt(t.worktreeId)!, worktreeId: t.worktreeId }}
								/>
							{:else if projectAt(t.worktreeId) && t.kind === "config"}
								<Lazy
									load={() => import("#lib/components/Config.svelte")}
									props={{ project: projectAt(t.worktreeId)!, tabId: t.id }}
								/>
							{:else}
								<PaneNotice>{m.workbench_nothing_to_show()}</PaneNotice>
							{/if}
						</Contain>
					</div>
				{/if}
			{/each}
			<!-- No tab in front: what the person wants to work on. The bottom dock is a place for terminals. -->
			{#if !active && w && ws.doc.bottomGroup[g.worktreeId] !== groupId}
				<Lazy load={() => import("#lib/components/Welcome.svelte")} props={{ worktreeId: w.id, focused }} />
			{/if}
			{#if dropZone}<div class="drop {dropZone}"></div>{/if}
		</div>
	</div>
{/if}

<style>
	.at {
		flex: 0 8 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 10.5px;
		color: var(--ca-text-secondary);
	}
	.tab :global(.copy) {
		flex: none;
		color: var(--ca-text-secondary);
	}
	.mark {
		width: 7px;
		height: 7px;
		flex: none;
		border-radius: 50%;
		background: var(--ca-semantic-warning);
	}
	.group {
		flex: 1;
		display: flex;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
	}
	.ico {
		display: inline-flex;
		flex-shrink: 0;
		width: 16px;
		height: 16px;
	}
	.ico :global(svg) {
		width: 16px;
		height: 16px;
	}
	.tab {
		transition:
			background 120ms ease-out,
			color 120ms ease-out;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		height: 24px;
		max-width: 220px;
		padding: 0 4px 0 8px;
		border-radius: 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		flex-shrink: 0;
	}
	.tab.pinned {
		width: 28px;
		padding: 0;
		justify-content: center;
	}
	.tab:hover {
		background: var(--ca-action-hover);
	}
	.tab.on {
		color: var(--ca-text-primary);
		background: var(--ca-action-selected, var(--ca-action-hover));
	}
	.group:not(.focused) .tab.on {
		background: var(--ca-action-hover);
	}
	/* Zed `active_pane_modifiers`: set from settings (`--atlas-pane-*`). */
	.group:not(.focused) {
		opacity: var(--atlas-pane-inactive-opacity, 1);
	}
	.group.focused {
		box-shadow: inset 0 0 0 var(--atlas-pane-active-border, 0) var(--ca-brand-main);
	}
	.label {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.rename {
		border-radius: var(--ca-radius-sm);
		width: 120px;
		height: 20px;
		padding: 0 4px;
	}
	.x {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 18px;
		height: 18px;
		border: 0;
		border-radius: 4px;
		background: none;
		color: inherit;
		transition:
			opacity 120ms ease-out,
			background 120ms ease-out;
	}
	.tab:not(:hover):not(.on):not(:focus-within) .x {
		opacity: 0;
	}
	.x:hover {
		opacity: 1;
		background: var(--ca-action-hover);
	}
	.quick {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		height: 22px;
		padding: 0 8px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		flex-shrink: 0;
	}
	.quick:hover {
		color: var(--ca-text-primary);
		background: var(--ca-action-hover);
	}
	.body {
		position: relative;
		flex: 1;
		display: flex;
		min-height: 0;
	}
	/* A page sliding in a tab swipe is cut at the pane's edge: unclipped, it was drawn over the file sidebar. */
	.body:has(> :global([data-swiping])) {
		overflow: clip;
	}
	.pane {
		flex: 1;
		display: flex;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
	}
	/* A hidden tab stays laid out (so CodeMirror and the terminal slot keep their size and showing one
	   needs no layout pass), just invisible, out of the tab order and out of the way. */
	.pane.hidden {
		position: absolute;
		inset: 0;
		visibility: hidden;
		pointer-events: none;
		contain: strict;
	}
	.drop {
		position: absolute;
		pointer-events: none;
		background: color-mix(in oklab, var(--ca-brand-main) 18%, transparent);
		border: 1px solid var(--ca-brand-main);
		border-radius: 6px;
	}
	.drop.center {
		inset: 4px;
	}
	.drop.right {
		top: 4px;
		bottom: 4px;
		right: 4px;
		width: 50%;
	}
	.drop.bottom {
		left: 4px;
		right: 4px;
		bottom: 4px;
		height: 50%;
	}
</style>
