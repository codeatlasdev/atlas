<script lang="ts">
	/**
	 * The agent dock: a bar of faces on a screen edge, and beside it one thing at a time (an agent's popover, the list
	 * behind "+N", the project of a new chat, a name or a question). Rust sizes the window to exactly that
	 * (`dock_layout`) and says where each part goes inside it.
	 */
	import { colorScheme } from "@codeatlasdev/ui";
	import { invoke } from "@tauri-apps/api/core";
	import { listen } from "@tauri-apps/api/event";
	import { getCurrentWindow } from "@tauri-apps/api/window";
	import { ArrowUpRight, Ellipsis, Plus, X } from "@lucide/svelte";
	import { onMount, tick, untrack } from "svelte";
	import { errText } from "#lib/api.ts";
	import {
		DEFAULT_DOCK_PREFS,
		EMPTY_DOCK_SNAPSHOT,
		FACE_PX,
		listed,
		split,
		startedWaiting,
		waitingKeys,
		type DockAgent,
		type DockAttachment,
		type DockPrefs,
		type DockProject,
		type DockSnapshot,
	} from "#lib/dock.ts";
	import { hostCall } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { questionsOf, type Ask } from "#lib/projectChat/thread.ts";
	import { accentOf, onAccent } from "#lib/shell/space.ts";
	import DockBox from "./DockBox.svelte";
	import DockChat from "./DockChat.svelte";
	import DockFace from "./DockFace.svelte";

	interface Rect {
		x: number;
		y: number;
		w: number;
		h: number;
	}
	interface Layout {
		window: Rect;
		bar: Rect;
		panel: Rect | null;
	}

	const LAST = "atlas.dock.last";
	const BUBBLE_MS = 5_000;
	const TUCK_MS = 700;
	/** A press that moved less than this is a press, not a drag. */
	const DRAG_PX = 5;

	let snap = $state.raw<DockSnapshot>(EMPTY_DOCK_SNAPSHOT);
	let prefs = $state.raw<DockPrefs>(DEFAULT_DOCK_PREFS);
	/** The agent whose popover is open, or was the last one: its view stays mounted while closed. */
	let current = $state.raw<DockAgent>();
	let open = $state<"agent" | "rest" | "new">();
	let hover = $state.raw<{ key: string; along: number }>();
	let bubble = $state.raw<{ key: string; along: number }>();
	let over = $state(false);
	let focus = $state(0);
	let files = $state.raw<string[]>([]);
	let error = $state<string>();
	let layout = $state.raw<Layout>();
	let bar = $state<HTMLElement>();
	let label = $state<HTMLElement>();
	/** The bar's size when it is not tucked away. */
	let length = { w: 0, h: 0 };

	const all = $derived(listed(snap.agents, prefs));
	const parts = $derived(split(all));
	const vertical = $derived(prefs.edge !== "bottom");
	const size = $derived(FACE_PX[prefs.size]);
	const agent = $derived(current && (snap.agents.find((a) => a.key === current!.key) ?? current));
	const noted = $derived(all.find((a) => a.key === (bubble ?? hover)?.key));
	const tucked = $derived(prefs.autoHide && !open && !over && !bubble);
	/** What was looked at here since it last changed: its "done" dot is gone. */
	let seen = $state<Record<string, number>>({});

	const dot = (a: DockAgent) =>
		a.state === "waiting" || a.state === "working"
			? a.state
			: a.unseen && seen[a.key] !== a.updatedAt
				? "done"
				: undefined;
	const saidBy = (a: DockAgent) =>
		a.state !== "waiting"
			? a.name
			: a.asks === "approval"
				? m.tray_dock_page_asks_approval({ agent: a.name })
				: m.tray_dock_page_asks_question({ agent: a.name });

	function show(a: DockAgent) {
		current = a;
		open = "agent";
		hover = bubble = undefined;
		localStorage.setItem(LAST, a.key);
		focus++;
	}
	const close = () => (open = undefined);
	const last = () => {
		const key = localStorage.getItem(LAST);
		return all.find((a) => a.key === key) ?? all[0];
	};
	function summon() {
		if (open) return close();
		const a = last();
		if (a) show(a);
		else newChat();
	}

	/** With one project there is nothing to pick: its box opens. */
	function newChat() {
		const [only, more] = snap.projects;
		if (only && !more && snap.engine) void start(only);
		else open = "new";
	}

	/** A new chat in `project`: its tab opens behind in Atlas, its popover here. */
	async function start(project: DockProject) {
		const engine = snap.engine;
		if (!engine) return;
		error = undefined;
		try {
			const { conversation } = await hostCall<{ conversation: string }>("chat_open", {
				agent: engine,
				cwd: project.path,
			});
			await invoke("dock_open", {
				action: { kind: "chat", worktreeId: project.id, agent: engine, conversation },
				front: false,
			});
			show({
				key: `chat:${conversation}`,
				kind: "chat",
				name: project.name,
				agent: engine,
				project: project.name,
				state: "idle",
				asks: null,
				unseen: false,
				lastMessage: null,
				updatedAt: Date.now(),
				conversation,
				worktreeId: project.id,
				cwd: project.path,
			});
		} catch (e) {
			error = errText(e);
		}
	}

	function openInAtlas(a: DockAgent) {
		void invoke("dock_open", {
			action:
				a.kind === "crewmate"
					? { kind: "crewmate", hostKey: a.hostKey, id: a.crewmateId }
					: { kind: "agents", tab: a.tabId ?? null },
			front: true,
		});
		close();
	}

	/** The native right-click menu (a webview menu would need the panel to be key). */
	function menu(e: MouseEvent, a?: DockAgent) {
		e.preventDefault();
		e.stopPropagation();
		void invoke("dock_menu", a ? { key: a.key, name: a.name } : {}).catch(() => {});
	}

	// What is open is being looked at.
	$effect(() => {
		if (open === "agent" && agent) seen[agent.key] = agent.updatedAt;
	});

	/** Where the middle of `el` is along the bar. */
	function along(el: Element): number {
		const r = el.getBoundingClientRect();
		const b = bar!.getBoundingClientRect();
		return vertical ? r.top - b.top + r.height / 2 : r.left - b.left + r.width / 2;
	}

	let turn = 0;
	async function place() {
		const mine = ++turn;
		await tick();
		if (!bar || mine !== turn) return;
		if (!tucked) length = { w: bar.offsetWidth, h: bar.offsetHeight };
		const sliver = vertical ? [6, length.h || bar.offsetHeight] : [length.w || bar.offsetWidth, 6];
		const panel =
			open === "agent"
				? { w: 380, h: 560 }
				: open
					? { w: 260, h: Math.min(360, 52 + 36 * (open === "rest" ? parts.rest : snap.projects).length) }
					: label && noted
						? { w: label.offsetWidth, h: label.offsetHeight, along: (bubble ?? hover)!.along }
						: undefined;
		const next = await invoke<Layout | null>("dock_layout", {
			ask: { bar: tucked ? sliver : [length.w, length.h], panel: panel ?? null, tucked },
		});
		if (next && mine === turn) layout = next;
	}
	$effect(() => {
		void [open, tucked, noted, detail, parts.faces.length, parts.rest.length, snap.projects.length];
		void [prefs.edge, prefs.at, prefs.size];
		untrack(() => void place());
	});

	// The popover owns the keyboard only while it is open; the bar never takes it from the app you are in.
	$effect(() => void invoke("dock_keys", { on: !!open }));

	// Who started to wait says what for beside its face, a few seconds, and nothing else happens.
	let waited: Set<string> | undefined;
	$effect(() => {
		const now = all;
		untrack(() => {
			const [first] = waited ? startedWaiting(waited, now, prefs.muted) : [];
			waited = waitingKeys(now);
			if (!first || open) return;
			const at = parts.faces.findIndex((a) => a.key === first.key);
			if (at < 0) return;
			void tick().then(() => {
				const face = bar?.querySelectorAll(".agent")[at];
				if (face) bubble = { key: first.key, along: along(face) };
			});
		});
	});
	$effect(() => {
		if (!bubble) return;
		const t = setTimeout(() => (bubble = undefined), BUBBLE_MS);
		return () => clearTimeout(t);
	});

	/** What the chat in the bubble asks, read when it shows: the published row does not carry it. */
	let asked = $state.raw<{ key: string; text: string }>();
	$effect(() => {
		const key = bubble?.key;
		const conversation = untrack(() => all.find((a) => a.key === key)?.conversation);
		if (!key || !conversation) return;
		void hostCall<{ asks: Ask[] }>("chat_open", { conversation, peek: true }).then(
			({ asks: [ask] }) => {
				const text = ask && (questionsOf(ask)[0]?.question ?? ask.title ?? ask.tool);
				if (text) asked = { key, text };
			},
			() => {},
		);
	});
	const detail = $derived(
		bubble && noted ? (asked?.key === noted.key ? asked.text : noted.lastMessage) : undefined,
	);

	let tuck: ReturnType<typeof setTimeout> | undefined;
	function entered() {
		clearTimeout(tuck);
		over = true;
	}
	function left() {
		hover = undefined;
		clearTimeout(tuck);
		tuck = setTimeout(() => (over = false), TUCK_MS);
	}

	let from: { x: number; y: number } | undefined;
	let dragged = false;
	let frame = 0;
	function down(e: PointerEvent) {
		if (e.button !== 0) return;
		from = { x: e.screenX, y: e.screenY };
		dragged = false;
	}
	function move(e: PointerEvent) {
		if (!from || (!dragged && Math.hypot(e.screenX - from.x, e.screenY - from.y) < DRAG_PX)) return;
		if (!dragged) {
			dragged = true;
			hover = bubble = undefined;
			close();
			bar?.setPointerCapture(e.pointerId);
		}
		frame ||= requestAnimationFrame(() => {
			frame = 0;
			if (from) void invoke("dock_drag");
		});
	}
	function up() {
		from = undefined;
		cancelAnimationFrame(frame);
		frame = 0;
		if (dragged) void invoke("dock_drop").then(place);
	}
	/** The click that ends a drag opens nothing. */
	function swallow(e: MouseEvent) {
		if (!dragged) return;
		dragged = false;
		e.stopPropagation();
		e.preventDefault();
	}

	/** The theme the main window applies (the first paint came from the boot script's copy of it). */
	let dark = $state(true);
	let applied = "";
	$effect(() => {
		const t = snap.theme;
		if (!t) return;
		const key = JSON.stringify(t);
		if (key === applied) return;
		applied = key;
		const root = document.documentElement;
		for (const [k, v] of Object.entries(t.vars)) root.style.setProperty(k, v);
		root.dataset.atlasTheme = t.name;
		dark = t.dark;
		colorScheme.setPreference(t.scheme);
		void getCurrentWindow()
			.setTheme(t.scheme === "system" ? null : t.scheme)
			.catch(() => {});
		// After the kit's own class change, which follows the preference and not the theme.
		void tick().then(() => {
			root.classList.toggle("dark", t.dark);
			root.style.colorScheme = t.dark ? "dark" : "light";
		});
	});

	/** Captures sent from the quick card wait in Rust until the page asks (it may not have been listening yet). */
	async function takeAttachments() {
		const taken = await invoke<DockAttachment[]>("dock_take_attachments");
		if (!taken.length) return;
		const a = agent ?? last();
		if (!a) newChat();
		else if (open !== "agent") show(a);
		files = [...files, ...taken.map((t) => t.path)];
	}

	function onKey(e: KeyboardEvent) {
		// A menu or a dialog of the chat took it first.
		if (e.key === "Escape" && !e.defaultPrevented) close();
	}

	onMount(() => {
		const offs: Array<() => void> = [];
		const keep = (p: Promise<() => void>) => void p.then((f) => offs.push(f));
		keep(listen<DockSnapshot>("dock://snapshot", (e) => (snap = e.payload)));
		keep(listen<DockPrefs>("dock://prefs", (e) => (prefs = e.payload)));
		keep(listen("dock://summon", summon));
		keep(listen("dock://outside", close));
		keep(
			listen<string>("dock://open", (e) => {
				const a = snap.agents.find((x) => x.key === e.payload);
				if (a) show(a);
			}),
		);
		keep(listen("dock://attach", () => void takeAttachments()));
		void Promise.all([invoke<DockSnapshot | null>("dock_snapshot"), invoke<DockPrefs>("dock_prefs")]).then(
			async ([s, p]) => {
				prefs = p;
				if (s) snap = s;
				await takeAttachments();
				await place();
				// The page is painted: the bar may appear (Rust shows it only for the user's app, and only when enabled).
				await invoke("dock_ready");
			},
		);
		window.addEventListener("keydown", onKey);
		return () => {
			offs.forEach((f) => f());
			clearTimeout(tuck);
			window.removeEventListener("keydown", onKey);
		};
	});

	/** The bar is held by the side of the window that is on the screen edge, so it does not move while it grows. */
	const barAt = $derived.by(() => {
		if (!layout) return "";
		const { window: w, bar: b } = layout;
		const cross = prefs.edge === "bottom" ? `left:${b.x}px` : `top:${b.y}px`;
		const side =
			prefs.edge === "right"
				? `right:${w.w - b.x - b.w}px`
				: prefs.edge === "left"
					? `left:${b.x}px`
					: `bottom:${w.h - b.y - b.h}px`;
		return `${cross};${side}`;
	});
	const panelAt = $derived(
		layout?.panel
			? `left:${layout.panel.x}px;top:${layout.panel.y}px;width:${layout.panel.w}px;height:${layout.panel.h}px`
			: "visibility:hidden",
	);
</script>

<svelte:head><title>{m.tray_dock_page_atlas_dock()}</title></svelte:head>

<!-- A press on the empty part of the window is a press outside the popover. -->
<div
	class="stage"
	data-edge={prefs.edge}
	role="presentation"
	onpointerdown={(e) => e.target === e.currentTarget && close()}
>
	<div
		bind:this={bar}
		class="bar glass"
		class:tucked
		style="{barAt};--face:{size}px"
		role="toolbar"
		tabindex="-1"
		aria-label={m.tray_dock_page_atlas_dock()}
		aria-orientation={vertical ? "vertical" : "horizontal"}
		onpointerenter={entered}
		onpointerleave={left}
		onpointerdown={down}
		onpointermove={move}
		onpointerup={up}
		onpointercancel={up}
		onclickcapture={swallow}
		oncontextmenu={menu}
	>
		{#each parts.faces as a (a.key)}
			<button
				class="agent"
				class:on={open === "agent" && current?.key === a.key}
				data-state={dot(a)}
				aria-label={saidBy(a)}
				aria-expanded={open === "agent" && current?.key === a.key}
				onclick={() => (open === "agent" && current?.key === a.key ? close() : show(a))}
				oncontextmenu={(e) => menu(e, a)}
				onpointerenter={(e) => !open && (hover = { key: a.key, along: along(e.currentTarget) })}
				onpointerleave={() => (hover = undefined)}
			>
				<DockFace agent={a} {size} />
				{#if dot(a)}<span class="dot" aria-hidden="true"></span>{/if}
			</button>
		{/each}
		{#if parts.rest.length}
			<button
				class="more"
				aria-label={m.tray_dock_page_more_agents({ count: parts.rest.length })}
				aria-expanded={open === "rest"}
				onclick={() => (open = open === "rest" ? undefined : "rest")}
			>
				+{parts.rest.length}
			</button>
		{/if}
		<button
			class="more"
			aria-label={m.project_chat_new()}
			title={m.project_chat_new()}
			aria-expanded={open === "new"}
			onclick={() => (open === "new" ? close() : newChat())}
		>
			<Plus size={Math.round(size * 0.45)} />
		</button>
	</div>

	{#if agent}
		<section class="panel glass popover" style={panelAt} hidden={open !== "agent"} aria-label={agent.name}>
			<header>
				<DockFace {agent} size={30} />
				<span class="who">
					<strong>{agent.name}</strong>
					{#if agent.project && agent.project !== agent.name}<small>{agent.project}</small>{/if}
				</span>
				<button
					onclick={() => openInAtlas(agent)}
					aria-label={m.tray_dock_page_open_in_atlas()}
					title={m.tray_dock_page_open_in_atlas()}
				>
					<ArrowUpRight size={16} />
				</button>
				<button onclick={(e) => menu(e, agent)} aria-label={m.tray_dock_page_more_actions()}>
					<Ellipsis size={16} />
				</button>
				<button onclick={close} aria-label={m.common_action_close()}>
					<X size={16} />
				</button>
			</header>
			{#key agent.key}
				{#if agent.conversation}
					<DockChat
						{agent}
						{focus}
						{files}
						ontaken={() => (files = [])}
						onopen={() => openInAtlas(agent)}
						onclose={close}
					/>
				{:else}
					<DockBox {agent} {focus} {files} ontaken={() => (files = [])} />
				{/if}
			{/key}
		</section>
	{/if}
	{#if open === "rest" || open === "new"}
		<section class="panel glass list" style={panelAt}>
			<h2>
				{open === "new" ? m.project_chat_new() : m.tray_dock_page_more_agents({ count: parts.rest.length })}
			</h2>
			{#if error}<p role="alert">{error}</p>{/if}
			{#if open === "rest"}
				{#each parts.rest as a (a.key)}
					<button onclick={() => show(a)} oncontextmenu={(e) => menu(e, a)}>
						<DockFace agent={a} size={26} /><span>{a.name}</span>
					</button>
				{/each}
			{:else if !snap.engine}
				<p>{m.tray_dock_page_no_engine()}</p>
			{:else}
				{#each snap.projects as p (p.id)}
					<button onclick={() => void start(p)}>
						<span
							class="tile"
							style:--c={accentOf(p.id, dark, p.hue)}
							style:--on={onAccent(dark, p.hue ?? 0)}
							aria-hidden="true"
						>
							{#if p.icon?.kind === "image"}<img src={p.icon.src} alt="" />{:else}{p.icon?.text}{/if}
						</span>
						<span>{p.name}</span>
					</button>
				{:else}
					<p>{m.tray_dock_page_no_project()}</p>
				{/each}
			{/if}
		</section>
	{/if}
	<!-- Measured before the window grows for it, so it is drawn unseen until then. -->
	{#if noted && !open}
		<div
			bind:this={label}
			class="note glass"
			class:bubble={!!bubble}
			style={layout?.panel ? `left:${layout.panel.x}px;top:${layout.panel.y}px` : "visibility:hidden"}
			role="status"
		>
			<strong>{saidBy(noted)}</strong>
			{#if detail}<span>{detail}</span>{/if}
		</div>
	{/if}
</div>

<style>
	:global(html),
	:global(body) {
		background: transparent !important;
		overflow: hidden;
	}
	.stage {
		position: fixed;
		inset: 0;
		color: var(--ca-text-primary);
		font-size: 13px;
		user-select: none;
		--line: color-mix(in oklab, var(--ca-text-primary) 10%, transparent);
	}
	.glass {
		position: absolute;
		box-sizing: border-box;
		border: 1px solid var(--line);
		background: color-mix(in oklab, var(--ca-surface-raised) 96%, transparent);
		box-shadow:
			inset 0 1px 0 color-mix(in oklab, white 14%, transparent),
			0 4px 14px color-mix(in oklab, black 24%, transparent);
	}
	.bar {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 6px;
		width: max-content;
		padding: 7px;
		border-radius: 999px;
		touch-action: none;
	}
	[data-edge="bottom"] .bar {
		flex-direction: row;
	}
	.bar.tucked {
		overflow: hidden;
		width: 6px;
		padding: 0;
		border: 0;
		border-radius: 3px;
		background: color-mix(in oklab, var(--ca-text-primary) 45%, transparent);
	}
	[data-edge="bottom"] .bar.tucked {
		width: max-content;
		height: 6px;
	}
	.bar.tucked > * {
		visibility: hidden;
	}
	button {
		padding: 0;
		border: 0;
		color: inherit;
		background: transparent;
		font: inherit;
		cursor: pointer;
	}
	.agent {
		position: relative;
		display: grid;
		border-radius: 50%;
	}
	.agent.on {
		outline: 2px solid var(--ca-text-primary);
		outline-offset: 1px;
	}
	.dot {
		position: absolute;
		right: -1px;
		bottom: -1px;
		width: 10px;
		height: 10px;
		border: 2px solid var(--ca-surface-raised);
		border-radius: 50%;
		background: var(--ca-semantic-success);
	}
	[data-state="done"] .dot {
		background: var(--ca-brand-main);
	}
	/* Waiting for the person is the one thing that must be seen from the corner of the eye. */
	[data-state="waiting"] .dot {
		top: -2px;
		bottom: auto;
		width: 13px;
		height: 13px;
		background: var(--ca-semantic-warning);
	}
	.more {
		display: grid;
		place-items: center;
		width: var(--face);
		height: var(--face);
		border-radius: 50%;
		color: var(--ca-text-secondary);
	}
	.more:hover,
	.more[aria-expanded="true"] {
		color: var(--ca-text-primary);
		background: color-mix(in oklab, var(--ca-text-primary) 8%, transparent);
	}
	.panel {
		display: flex;
		flex-direction: column;
		overflow: hidden;
		border-radius: 18px;
		animation: in 150ms ease-out;
		--from: 8px 0;
	}
	.panel[hidden] {
		display: none;
	}
	[data-edge="left"] .panel {
		--from: -8px 0;
	}
	[data-edge="bottom"] .panel {
		--from: 0 8px;
	}
	@keyframes in {
		from {
			opacity: 0;
			translate: var(--from);
		}
	}
	.popover {
		user-select: text;
		background: var(--ca-surface-base);
	}
	header {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 10px 10px 6px 12px;
		user-select: none;
	}
	.who {
		display: flex;
		flex: 1;
		flex-direction: column;
		min-width: 0;
		line-height: 1.25;
	}
	.who strong,
	.who small,
	.list span {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.note strong,
	.note span {
		display: -webkit-box;
		overflow: hidden;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 2;
		line-clamp: 2;
	}
	.who small,
	.note span,
	h2,
	.list p {
		color: var(--ca-text-secondary);
	}
	header button {
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		border-radius: 8px;
		color: var(--ca-text-secondary);
	}
	header button:hover,
	.list button:hover {
		color: var(--ca-text-primary);
		background: color-mix(in oklab, var(--ca-text-primary) 8%, transparent);
	}
	.list {
		padding: 8px;
		overflow: auto;
	}
	h2 {
		margin: 4px 8px 8px;
		font-size: 12px;
		font-weight: 600;
	}
	.list p {
		margin: 0;
		padding: 4px 8px;
	}
	.list button {
		display: flex;
		flex: none;
		align-items: center;
		gap: 8px;
		height: 36px;
		padding: 0 8px;
		border-radius: 10px;
		text-align: left;
	}
	.list .tile {
		display: grid;
		flex: none;
		place-items: center;
		width: 22px;
		height: 22px;
		border-radius: 6px;
		color: var(--on);
		background: var(--c);
		font-size: 10px;
		font-weight: 700;
	}
	.tile img {
		width: 100%;
		height: 100%;
		border-radius: inherit;
		object-fit: cover;
	}
	.note {
		display: flex;
		flex-direction: column;
		justify-content: center;
		width: max-content;
		max-width: 280px;
		padding: 6px 12px;
		border-radius: 12px;
		animation: in 150ms ease-out;
		--from: 0 0;
	}
	.note.bubble {
		border-color: var(--ca-semantic-warning);
	}
	@media (prefers-reduced-motion: reduce) {
		.panel,
		.note {
			animation: none;
		}
	}
</style>
