<script lang="ts">
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { here } from "#lib/shell/here.svelte.ts";
	import { docks } from "#lib/stores/docks.svelte.ts";
	import { liveShortcut } from "#lib/keymap.svelte.ts";
	import { pushZones } from "#lib/shell/nativeSwipe.ts";
	import { edgesOf } from "#lib/shell/scrollable.ts";
	import ProjectIcon from "#lib/shell/ProjectIcon.svelte";
	import HeldSign from "#lib/shell/side/HeldSign.svelte";
	import { heldBy } from "#lib/shell/side/held.ts";
	import ServerFace from "#lib/shell/side/ServerFace.svelte";
	import AddTile from "#lib/shell/side/AddTile.svelte";
	import PointerMenu, { type PointerMenuItem } from "#lib/components/PointerMenu.svelte";
	import { DropdownMenu, DropdownMenuItem } from "@codeatlasdev/ui";
	import { ChevronDown, ChevronLeft, ChevronRight } from "@lucide/svelte";
	import { onMount, tick, untrack } from "svelte";
	import { EDGE, revealAt } from "./dock.ts";
	import { projectMenuItems } from "./projectMenu.ts";
	import { addProject, showDiscover } from "#lib/components/sidebar/projects.ts";
	import { m } from "#lib/i18n/m.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";

	/**
	 * Arc's space strip: one icon per project in use (`shell.spaces`) at the bottom of the sidebar, then, after a hairline,
	 * one per crew server (`side/servers.svelte.ts`; it opens the server's page and takes no number and no swipe), on one
	 * line that scrolls sideways, with the open one kept in view. The line above it is its heading and folds the
	 * strip away (remembered); folded, it names what is open. A tile's tooltip has its full name. Click to switch; ⌃1…⌃9
	 * and ⌥⌘←/→ do the same. Right-click opens the project's menu (icon, pin, reveal, remove): the
	 * strip stays reachable with the sidebar collapsed, so Remove from Atlas lives here too (#98).
	 *
	 * Each icon says what happens in its project (`Signs.svelte`, after the app opened): the ring is its agents, the dot its
	 * services, and its tooltip has it in words. The pinned ones come first; a drag, ⌥⇧←/→ or the menu puts an icon elsewhere (`arrange.ts`).
	 *
	 * The "New" tile offers "Add project…" and "Find projects": it ends the line, outside the scroller, so it never has to
	 * be scrolled to; folded, its small form stays beside that line.
	 *
	 * A side with more has a soft edge and a small arrow over it (press: one page), wherever the icons happen to fall.
	 *
	 * A sideways swipe that starts on the strip is the strip's while it has something to scroll, also at its ends
	 * (`data-gesture="own"`): overshooting the line never switches project.
	 */
	let menuItems = $state<PointerMenuItem[]>([]);
	let pointerMenu: PointerMenu | undefined = $state();

	async function openMenu(items: PointerMenuItem[], x: number, y: number) {
		menuItems = items;
		await tick();
		pointerMenu?.openAt(x, y);
	}

	/** The tab the arrows are on; the only one in the Tab order. */
	let roving = $state<string | null>(null);
	const open = $derived(!docks.spacesCollapsed);
	const loadServers = () => import("./side/servers.svelte.ts");
	/** The signs over the icons and the servers, loaded once the strip stands and has one: the app opens without them. */
	let live = $state.raw<typeof import("./Signs.svelte")>();
	let remote = $state.raw<typeof import("./side/servers.svelte.ts")>();
	onMount(() => void loadServers().then((s) => (remote = s)));
	const known = $derived(remote?.serversKnown() ? remote.serverTiles() : undefined);
	const servers = $derived<import("./side/servers.svelte.ts").ServerTile[]>(
		known ??
			docks.stripServers.map((s) => ({
				...s,
				away: false,
				paused: false,
				doing: { waiting: 0, working: 0, unread: false, services: "off" },
				words: [],
			})),
	);
	$effect(() => {
		if (!known) return;
		const keep = known.map(({ key, name }) => ({ key, name }));
		untrack(() => {
			if (JSON.stringify(keep) !== JSON.stringify(docks.stripServers)) docks.stripServers = keep;
		});
	});
	/** The one tile marked is the place the person is in (`here.place`): none on a view of everything. */
	const onServer = $derived(here.place.kind === "server" ? here.place.key : null);
	const onProject = $derived(here.place.kind === "project" ? shell.activeId : null);
	/** What the folded line names, no tile being there to do it: the server or project the person is in. */
	const server = $derived(servers.find((s) => s.key === onServer));
	const named = $derived(onProject ? (shell.active ?? undefined) : undefined);
	const keysOf = (id: string) => {
		const i = shell.spaceIds.indexOf(id);
		return i >= 0 && i < 9 ? liveShortcut(`shell::Space${i + 1}`) : undefined;
	};
	const empty = $derived(!shell.spaces.length && !servers.length);
	$effect(() => {
		if (!empty) void import("./Signs.svelte").then((s) => (live = s));
	});
	/** What happens in a project, in words. */
	const doing = (id: string) => live?.wordsOf(id) ?? [];
	/** A project on another computer is never named as if it were here. */
	const called = (s: { name: string; computer?: string }) =>
		[s.name, computers.elsewhere(s.computer)?.name].filter(Boolean).join(" · ");
	const title = $derived(
		open || (!server && !named)
			? m.shell_chrome_space_dots_projects()
			: server
				? [server.name, ...server.words].join(" · ")
				: [called(named!), ...doing(named!.id)].join(" · "),
	);
	/** Folded, the strip keeps the other projects and servers out of sight: what waits or works there is still said. */
	const hidden = $derived.by(() => {
		if (open || !live) return undefined;
		const elsewhere = [
			...shell.spaceIds.filter((id) => id !== named?.id).map((id) => live!.doingIn(id)),
			...servers.filter((s) => s !== server).map((s) => s.doing),
		];
		return heldBy(elsewhere.map((d) => ({ mark: d?.waiting ? "waiting" : d?.working ? "working" : null })));
	});
	const titleKeys = $derived(!open && named ? keysOf(named.id) : undefined);
	/** A tile's tooltip: its full name, what happens there and its keys. */
	const tip = (words: string[], keys?: string) => [words.join(" · "), keys].filter(Boolean).join(" ");
	const inTabOrder = $derived.by(() => {
		const all = [...shell.spaceIds, ...servers.map((s) => s.key)];
		return [roving, onServer, shell.activeId].find((id) => id && all.includes(id)) ?? all[0];
	});

	/** The room at each end of the line, as `.spaces` has it. */
	const PAD = 4;
	let scroller: HTMLElement | undefined = $state();
	let more = $state({ left: false, right: false });
	let overflows = $state(false);

	function measure(el: HTMLElement) {
		const { scrollLeft, clientWidth } = el;
		const last = el.lastElementChild as HTMLElement | null;
		// Where the icons are laid out: one that is held is drawn elsewhere, and `scrollWidth` counts it there.
		const scrollWidth = last ? last.offsetLeft + last.offsetWidth + PAD : 0;
		more = edgesOf({ scrollLeft, scrollWidth, clientWidth, overflowX: "auto", own: false });
		const next = scrollWidth - clientWidth > 1;
		if (next === overflows) return;
		overflows = next;
		// The native engine reads what scrolls by itself from the zones it was last told.
		pushZones(true);
	}

	function reveal(el: HTMLElement, tab: HTMLElement | null, behavior: ScrollBehavior = "auto") {
		if (tab) el.scrollTo({ left: revealAt(el, tab), behavior });
		measure(el);
	}

	const activeTab = (el: HTMLElement) => el.querySelector<HTMLElement>("[aria-selected='true']");

	$effect(() => {
		void [shell.activeId, shell.spaces, onServer, servers.length];
		if (scroller) reveal(scroller, activeTab(scroller));
	});

	function strip(el: HTMLElement) {
		scroller = el;
		reveal(el, activeTab(el), "instant");
		// Also fires when a hidden sidebar is shown and the strip gets its width.
		const sized = new ResizeObserver(() => reveal(el, activeTab(el), "instant"));
		sized.observe(el);
		// The line, not the scroller: the arrows over its edges scroll and swipe like the icons under them.
		const line = el.parentElement!;
		const wheel = (e: WheelEvent) => {
			if (!overflows || e.ctrlKey) return;
			// Sideways scrolls natively; the sidebar's swipe between projects must not see it.
			if (Math.abs(e.deltaX) > Math.abs(e.deltaY)) return e.stopPropagation();
			e.preventDefault(); // a mouse wheel only goes up and down: it walks the line
			el.scrollBy({ left: e.deltaY, behavior: "instant" });
		};
		line.addEventListener("wheel", wheel, { passive: false });
		return {
			destroy() {
				sized.disconnect();
				line.removeEventListener("wheel", wheel);
				scroller = undefined;
				overflows = false;
				pushZones(true);
			},
		};
	}

	const page = (dir: 1 | -1) => scroller?.scrollBy({ left: dir * (scroller.clientWidth - 2 * EDGE) });

	/** Loaded with the first pointer over the strip, so a drag begins at once. */
	const arrange = () => import("./arrange.ts");

	function onpointerdown(e: PointerEvent, id: string) {
		if (e.button !== 0 || !scroller) return;
		const [tab, line, shown] = [e.currentTarget as HTMLElement, scroller, shell.spaces];
		void arrange().then((a) => a.dragTab(e, tab, line, (to) => void a.moveProject(shown, id, to)));
	}

	function onkeydown(e: KeyboardEvent) {
		if (e.metaKey || e.ctrlKey || e.altKey !== e.shiftKey) return;
		const el = e.currentTarget as HTMLElement;
		const tabs = [...el.querySelectorAll<HTMLElement>("[role=tab]")];
		const i = tabs.indexOf(e.target as HTMLElement);
		const to = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: tabs.length - 1 }[e.key];
		if (i < 0 || to === undefined) return;
		e.preventDefault();
		if (e.altKey) {
			// Only projects change places; they come first, so their index is the same.
			if (i < shell.spaces.length) void arrange().then((a) => a.moveByKey(el, i, to));
			return;
		}
		const tab = tabs[Math.max(0, Math.min(tabs.length - 1, to))]!;
		tab.focus({ preventScroll: true });
		reveal(el, tab);
	}
</script>

{#snippet add(small: boolean)}
	<DropdownMenu align="start">
		{#snippet triggerChild(props)}
			<AddTile
				{...props}
				{small}
				word={empty ? m.shell_home_no_project_add_project() : m.shell_chrome_space_dots_new()}
				label={m.shell_home_no_project_add_project()}
			/>
		{/snippet}
		<DropdownMenuItem onclick={() => void addProject()}
			>{m.shell_home_no_project_add_project()}</DropdownMenuItem
		>
		<DropdownMenuItem onclick={() => void showDiscover()}>
			{m.sidebar_discover_dialog_find_projects()}
		</DropdownMenuItem>
	</DropdownMenu>
{/snippet}

<div class="dock" data-tour="spaces">
	{#if empty}
		<div class="row empty">{@render add(false)}</div>
	{:else}
		<div class="bar">
			<button
				class="head"
				aria-expanded={open}
				aria-label={open ? m.shell_chrome_space_dots_hide() : m.shell_chrome_space_dots_show()}
				onclick={() => (docks.spacesCollapsed = open)}
			>
				{#if open}<ChevronDown size={12} />{:else}<ChevronRight size={12} />{/if}
				{#if !open}
					{#if server}
						<ServerFace id={server.key} size={14} />
					{:else if named}
						<ProjectIcon id={named.id} size={14} />
					{/if}
				{/if}
				<span class="title">{title}</span>
				<HeldSign held={hidden} />
				{#if titleKeys}<span class="keys">{titleKeys}</span>{/if}
			</button>
			{#if !open}{@render add(true)}{/if}
		</div>
		{#if open}
			<div class="row">
				<div class="line" data-gesture={overflows ? "own" : undefined}>
					<!-- The tabs take the focus, not the list: arrows move between them. -->
					<div
						class="spaces"
						class:more-left={more.left}
						class:more-right={more.right}
						role="tablist"
						tabindex="-1"
						aria-label={servers.length
							? m.shell_chrome_space_dots_projects_servers()
							: m.shell_chrome_space_dots_projects()}
						use:strip
						{onkeydown}
						onpointerenter={() => void arrange()}
						onscroll={(e) => measure(e.currentTarget)}
						onfocusout={(e) => {
							if (!e.currentTarget.contains(e.relatedTarget as Node | null)) roving = null;
						}}
					>
						{#each shell.spaces as s, i (s.id)}
							{@const on = s.id === onProject}
							<button
								class="space"
								class:on
								class:rest={!s.pinned && shell.spaces[i - 1]?.pinned}
								role="tab"
								tabindex={s.id === inTabOrder ? 0 : -1}
								aria-selected={on}
								aria-label={[called(s), ...doing(s.id)].join(", ")}
								title={tip([called(s), ...doing(s.id)], keysOf(s.id))}
								onclick={() => shell.switchTo(s.id)}
								onpointerdown={(e) => onpointerdown(e, s.id)}
								ondragstart={(e) => e.preventDefault()}
								oncontextmenu={(e) => {
									e.preventDefault();
									void openMenu(projectMenuItems(s, shell.spaces), e.clientX, e.clientY);
								}}
								onfocus={() => (roving = s.id)}
							>
								<span class="face" aria-hidden="true">
									<ProjectIcon id={s.id} size={22} />
									{#if live}<live.default id={s.id} size={22} all />{/if}
									{#if computers.elsewhere(s.computer)}<i class="there"></i>{/if}
								</span>
								<span class="name">{s.name}</span>
							</button>
						{/each}
						{#each servers as s, i (s.key)}
							{@const on = s.key === onServer}
							<button
								class="space"
								class:on
								class:away={s.away}
								class:rest={!i && shell.spaces.length > 0}
								role="tab"
								data-server={s.key}
								tabindex={s.key === inTabOrder ? 0 : -1}
								aria-selected={on}
								aria-label={[s.name, ...s.words].join(", ")}
								title={tip([s.name, ...s.words])}
								onclick={() => void loadServers().then((r) => r.openServer(s.key))}
								oncontextmenu={(e) => {
									e.preventDefault();
									const [x, y] = [e.clientX, e.clientY];
									void loadServers()
										.then((r) => r.serverMenu(s.key))
										.then((items) => openMenu(items, x, y));
								}}
								onfocus={() => (roving = s.key)}
							>
								<span class="face" aria-hidden="true">
									<ServerFace id={s.key} />
									{#if live && (s.doing.waiting || s.doing.working)}
										<live.default of={s.doing} size={22} all />
									{/if}
									{#if s.away}<i class="mark">!</i>{:else if s.paused}<i class="mark paused"></i>{/if}
								</span>
								<span class="name">{s.name}</span>
							</button>
						{/each}
					</div>
					{#if more.left}
						<button
							class="more left"
							data-more="left"
							tabindex="-1"
							aria-label={m.shell_chrome_space_dots_previous()}
							onclick={() => page(-1)}
						>
							<ChevronLeft size={12} />
						</button>
					{/if}
					{#if more.right}
						<button
							class="more right"
							data-more="right"
							tabindex="-1"
							aria-label={m.shell_chrome_space_dots_next()}
							onclick={() => page(1)}
						>
							<ChevronRight size={12} />
						</button>
					{/if}
				</div>
				{@render add(false)}
			</div>
		{/if}
	{/if}
</div>
<PointerMenu bind:this={pointerMenu} items={menuItems} />

<style>
	.dock {
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		padding-bottom: 2px;
	}
	.bar {
		display: flex;
		align-items: center;
		gap: 4px;
	}
	.head {
		display: flex;
		flex: 1;
		align-items: center;
		gap: 6px;
		min-width: 0;
		height: 22px;
		padding: 0 8px;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		font-size: 11px;
		text-align: left;
	}
	.head:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.head :global(svg) {
		flex: none;
	}
	.title {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.keys {
		flex: none;
		font-variant-numeric: tabular-nums;
	}
	/* The line starts at the left, under its name, whatever it holds; a full one shrinks and leaves the "+" at its end. */
	.row {
		display: flex;
		align-items: flex-start;
		min-width: 0;
	}
	/* No project yet: the "+" and its words are all there is. */
	.row.empty {
		justify-content: center;
	}
	/* Level with the tiles inside the scroller, which has this room around them. */
	.row > :global(.side-add) {
		margin-block: 3px;
	}
	.line {
		position: relative;
		flex: 0 1 auto;
		min-width: 0;
	}
	/* Over the faded edge, level with the icons: takes no room in the line. */
	.more {
		position: absolute;
		top: 6px;
		display: grid;
		place-items: center;
		width: 16px;
		height: 22px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.more:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.more.left {
		left: 0;
	}
	.more.right {
		right: 0;
	}
	.spaces {
		--fade-left: 0px;
		--fade-right: 0px;
		position: relative;
		display: flex;
		gap: 4px;
		/* Room for the hover lift and the focus ring, which a scroller would clip. */
		padding: 3px 4px;
		overflow-x: auto;
		overflow-y: hidden;
		overscroll-behavior-x: contain;
		scrollbar-width: none;
		mask-image: linear-gradient(
			to right,
			transparent calc(var(--fade-left) / 2),
			#000 var(--fade-left),
			#000 calc(100% - var(--fade-right)),
			transparent calc(100% - var(--fade-right) / 2)
		);
	}
	.spaces::-webkit-scrollbar {
		display: none;
	}
	/* The same width as `EDGE` (dock.ts): a tab brought into view stays clear of it. */
	.spaces.more-left {
		--fade-left: 28px;
	}
	.spaces.more-right {
		--fade-right: 28px;
	}
	.space {
		position: relative;
		display: grid;
		flex: none;
		justify-items: center;
		gap: 5px;
		width: 48px;
		padding: 6px 1px 3px;
		border: 0;
		border-radius: 9px;
		background: none;
		transition: transform var(--dur) var(--ease);
	}
	.name {
		max-width: 100%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 10px;
		line-height: 1.2;
		color: var(--ca-text-secondary);
	}
	/* Only the picture of a project where nothing happens steps back: its name stays readable. */
	.face {
		position: relative;
		display: grid;
		opacity: 0.62;
		transition: opacity var(--dur) var(--ease);
	}
	.space:is(:hover, :focus-visible, .on, :has(:global(.signs))) .face {
		opacity: 1;
	}
	/* Does not answer: dimmed, with a sign. */
	.space.away .face {
		opacity: 1;
	}
	.space.away .face :global(.server-face) {
		opacity: 0.45;
	}
	.mark {
		position: absolute;
		right: -4px;
		bottom: -3px;
		display: grid;
		place-items: center;
		box-sizing: border-box;
		width: 11px;
		height: 11px;
		border: 1.5px solid var(--ca-surface-base);
		border-radius: 50%;
		background: var(--ca-semantic-error);
		color: var(--ca-surface-base);
		font: 800 8px/1 var(--mono);
	}
	.mark.paused {
		background: linear-gradient(
			90deg,
			var(--ca-text-primary) 0 35%,
			var(--ca-surface-base) 35% 65%,
			var(--ca-text-primary) 65%
		);
		border-radius: 3px;
	}
	/* The open one: its own plate, so the ring is free to say what happens. */
	.space.on {
		background: var(--ca-vibrancy-fill);
	}
	.space.on .name {
		color: var(--ca-text-primary);
		font-weight: 600;
	}
	/* After the pinned ones, and the servers after the projects. */
	.space.rest {
		margin-left: 9px;
	}
	.space.rest::before {
		content: "";
		position: absolute;
		top: 9px;
		left: -7px;
		width: 1px;
		height: 20px;
		background: var(--ca-outline-subtle);
	}
	/* Moved by hand: the others make room, the one held is under the pointer. */
	.spaces:global([data-moving]) .space {
		transition: transform 160ms var(--ease);
	}
	.spaces:global([data-moving]) .space:global([data-held]) {
		z-index: 1;
		transition: none;
	}
	.space:hover:not(.on) {
		transform: translateY(-1px);
	}
	@media (prefers-reduced-motion: no-preference) {
		.spaces {
			scroll-behavior: smooth;
		}
	}
	/* A small screen on the corner: this project is on another computer. */
	.there {
		position: absolute;
		box-sizing: border-box;
		bottom: -3px;
		left: -5px;
		width: 9px;
		height: 7px;
		border: 1.5px solid var(--ca-text-primary);
		border-radius: 2px;
		background: var(--ca-surface-base);
	}
</style>
