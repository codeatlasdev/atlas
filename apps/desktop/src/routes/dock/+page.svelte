<script lang="ts">
	import { colorScheme, Select } from "@codeatlasdev/ui";
	import { invoke } from "@tauri-apps/api/core";
	import { listen } from "@tauri-apps/api/event";
	import { getCurrentWindow } from "@tauri-apps/api/window";
	import { ArrowUpRight, Bot, CornerDownLeft, EyeOff, Paperclip, TriangleAlert, X } from "@lucide/svelte";
	import { onMount, tick, untrack } from "svelte";
	import { errText } from "#lib/api.ts";
	import {
		EMPTY_DOCK_SNAPSHOT,
		agentLabel,
		initialState,
		reduce,
		replyOf,
		resolveTarget,
		windowSize,
		type DockAttachment,
		type DockEvent,
		type DockEffect,
		type DockPrefs,
		type DockSnapshot,
		type DockState,
	} from "#lib/dock.ts";
	import { kbd } from "#lib/keys.ts";
	import { m } from "#lib/i18n/m.ts";
	import { STATE_LABEL } from "#lib/shell/rightPanel.ts";

	let snap = $state<DockSnapshot>(EMPTY_DOCK_SNAPSHOT);
	let prefs = $state<DockPrefs>({ enabled: true, summon: "ctrl-alt-space", toggle: "ctrl-alt-d" });
	let st = $state<DockState>(initialState());
	let root = $state<HTMLDivElement>();
	let input = $state<HTMLTextAreaElement>();

	let agents = $derived(snap.agents);
	let target = $derived(resolveTarget({ text: st.text, chip: st.chip, sticky: st.sticky, agents }));
	let current = $derived(
		agents.find(
			(a) => a.tabId === (target.kind === "target" || target.kind === "empty" ? target.tabId : undefined),
		),
	);
	let replying = $derived(agents.find((a) => a.tabId === st.replyTab));
	let asking = $derived(agents.find((a) => a.tabId === st.needs));
	let busyAgents = $derived(agents.filter((a) => a.state === "working").length);
	let reply = $derived(replying ? replyOf(replying) : { lines: [], busy: false });

	function dispatch(ev: DockEvent) {
		const r = reduce(st, ev);
		st = r.state;
		for (const e of r.effects) void run(e);
	}

	async function run(e: DockEffect) {
		switch (e.type) {
			case "focusComposer":
				await invoke("dock_keys", { on: true });
				await tick();
				input?.focus();
				break;
			case "deliver":
				try {
					await invoke("dock_send", { tab: e.tabId, text: e.text });
					dispatch({ type: "sendOk", now: Date.now() });
				} catch (err) {
					dispatch({ type: "sendErr", message: errText(err) });
				}
				break;
			case "openInAtlas":
				await invoke("dock_open", { tab: e.tabId });
				break;
		}
	}

	/** Theme follows the choice made in the main window (shared localStorage), like the tray popover. */
	function syncTheme() {
		const pref = JSON.parse(localStorage.getItem("ca-scheme") ?? '"system"');
		colorScheme.setPreference(pref);
		void getCurrentWindow()
			.setTheme(pref === "system" ? null : pref)
			.catch(() => {});
	}

	function onKey(e: KeyboardEvent) {
		if (e.key === "Escape") return dispatch({ type: "esc" });
		if (st.mode === "composer" && (e.metaKey || e.ctrlKey) && e.key === "Enter") {
			e.preventDefault();
			return dispatch({ type: "send", agents });
		}
		if (st.mode === "composer" && e.key === "Enter" && !e.shiftKey && !e.isComposing) {
			e.preventDefault();
			return dispatch({ type: "send", agents });
		}
		if (st.mode === "ask" && /^[1-9]$/.test(e.key)) {
			const c = st.candidates[Number(e.key) - 1];
			if (c) dispatch({ type: "choose", tabId: c.tabId });
		}
	}

	/** Captures sent from the quick card wait in Rust until the page asks (it may not have been listening yet). */
	async function takeAttachments() {
		try {
			for (const a of await invoke<DockAttachment[]>("dock_take_attachments")) {
				dispatch({ type: "attach", path: a.path, kind: a.kind });
			}
		} catch (err) {
			dispatch({ type: "sendErr", message: errText(err) });
		}
	}

	onMount(() => {
		const offs: Array<() => void> = [];
		const keep = (p: Promise<() => void>) => void p.then((f) => offs.push(f));
		keep(
			listen<DockSnapshot>("dock://snapshot", (e) => {
				snap = e.payload;
			}),
		);
		keep(listen<DockPrefs>("dock://prefs", (e) => (prefs = e.payload)));
		keep(listen("dock://summon", () => dispatch({ type: "summon" })));
		keep(listen("dock://attach", () => void takeAttachments()));
		void invoke<DockSnapshot | null>("dock_snapshot").then((s) => {
			if (s) snap = s;
		});
		void invoke<DockPrefs>("dock_prefs").then((p) => (prefs = p));
		void takeAttachments();
		syncTheme();
		window.addEventListener("keydown", onKey);
		// The page is painted: the pill may appear (Rust shows it only for the user's app, and only when enabled).
		void tick().then(() => invoke("dock_ready"));
		// another webview (the dock window) with its own page and no clock
		// ast-grep-ignore: raw-set-interval
		const clock = window.setInterval(
			() => dispatch({ type: "tick", now: Date.now(), agents: snap.agents }),
			1000,
		);
		return () => {
			offs.forEach((f) => f());
			window.removeEventListener("keydown", onKey);
			window.clearInterval(clock);
		};
	});

	// Agents moved: the card, the badge and the reply follow them.
	$effect(() => {
		const now = agents;
		untrack(() => dispatch({ type: "agents", agents: now }));
	});

	// The composer owns the keyboard only while it is open; closed, the pill never takes it from the app you are in.
	$effect(() => {
		const typing = st.mode === "composer" || st.mode === "ask" || st.mode === "error";
		if (!typing) void invoke("dock_keys", { on: false });
	});

	// One window, sized per mode and grown to its content.
	$effect(() => {
		void [
			st.mode,
			st.text,
			st.error,
			st.candidates.length,
			reply.lines.length,
			st.needs,
			st.attachments.length,
		];
		void fit();
	});

	async function fit() {
		await tick();
		const base = windowSize(st.mode);
		const content = root?.scrollHeight ?? 0;
		void invoke("dock_resize", { width: base.width, height: Math.max(base.height, Math.ceil(content)) });
	}

	const hint = $derived(kbd(prefs.summon || "ctrl-alt-space"));

	/** Hide the pill and remember it; the hide hotkey, the tray menu and Settings bring it back. */
	function hideDock() {
		void invoke("dock_toggle").catch(() => {});
	}

	/** The native right-click menu (a webview menu would need the panel to become key). */
	function onPillMenu(e: MouseEvent) {
		e.preventDefault();
		void invoke("dock_menu").catch(() => {});
	}
</script>

<svelte:head><title>{m.tray_dock_page_atlas_dock()}</title></svelte:head>

<div
	class="dock"
	bind:this={root}
	data-mode={st.mode}
	data-tauri-drag-region={st.mode === "pill" ? "" : undefined}
>
	{#if st.mode === "pill" || st.mode === "sending"}
		<div class="pillrow" oncontextmenu={onPillMenu} role="presentation">
			<button
				class="pill"
				onclick={() => dispatch({ type: "summon" })}
				aria-label={m.tray_dock_page_message_an_agent()}
			>
				<span class="dot" data-state={busyAgents > 0 ? "working" : "idle"} aria-hidden="true"></span>
				<span class="who">
					{#if st.mode === "sending"}{m.tray_dock_page_sending()}{:else if current}{agentLabel(
							current,
						)}{:else}{m.tray_dock_page_no_agent_running()}{/if}
				</span>
				{#if st.mode === "pill"}<kbd>{hint}</kbd>{/if}
				{#if st.attention > 0}<span
						class="badge"
						aria-label={m.tray_dock_page_attention_badge({ attention: st.attention })}
					>
						{st.attention}
					</span>{/if}
			</button>
			<button
				class="hide"
				onclick={hideDock}
				aria-label={m.tray_dock_page_hide_the_dock()}
				title={prefs.toggle
					? m.tray_dock_page_hide_with_key({ key: kbd(prefs.toggle) })
					: m.tray_dock_page_hide_with_menu()}
			>
				<EyeOff size={13} aria-hidden="true" />
			</button>
		</div>
	{:else if st.mode === "composer" || st.mode === "ask" || st.mode === "error"}
		<div class="card">
			<div class="to">
				<Bot size={14} aria-hidden="true" />
				<span class="to-label" aria-hidden="true">{m.tray_dock_page_to()}</span>
				<Select
					class="to-pick"
					size="sm"
					hideLabel
					label={m.tray_dock_page_to()}
					value={st.chip ?? ""}
					disabled={agents.length === 0}
					options={[
						{
							value: "",
							label: current
								? m.tray_dock_page_auto_agent({ agent: agentLabel(current) })
								: m.tray_dock_page_no_agent_running(),
						},
						...agents.map((a) => ({ value: a.tabId, label: agentLabel(a) })),
					]}
					onchange={(tabId) => dispatch({ type: "pin", tabId: tabId || null })}
				/>
				<button class="x" onclick={() => dispatch({ type: "esc" })} aria-label={m.common_action_close()}>
					<X size={14} />
				</button>
			</div>
			<textarea
				bind:this={input}
				rows="3"
				placeholder={m.tray_dock_page_composer_hint()}
				value={st.text}
				oninput={(e) => dispatch({ type: "edit", text: e.currentTarget.value })}></textarea>
			{#if st.attachments.length > 0}
				<ul class="chips" aria-label={m.tray_dock_page_attached_captures()}>
					{#each st.attachments as a (a.path)}
						<li>
							<Paperclip size={12} aria-hidden="true" />
							<span title={a.path}>{a.path.split("/").pop()}</span>
							<button
								onclick={() => dispatch({ type: "detach", path: a.path })}
								aria-label={m.tray_dock_page_remove_capture({ name: a.path.split("/").pop() ?? a.path })}
							>
								<X size={12} />
							</button>
						</li>
					{/each}
				</ul>
			{/if}
			{#if st.mode === "ask"}
				<div class="ask" role="group" aria-label={m.tray_dock_page_which_agent()}>
					<span>{m.tray_dock_page_ask_hint()}</span>
					{#each st.candidates as c, i (c.tabId)}
						<button onclick={() => dispatch({ type: "choose", tabId: c.tabId })}>
							<kbd>{i + 1}</kbd>
							{agentLabel(c)}
						</button>
					{/each}
				</div>
			{/if}
			{#if st.mode === "error" && st.error}
				<p class="err" role="alert"><TriangleAlert size={13} aria-hidden="true" /> {st.error}</p>
			{/if}
			<div class="foot">
				<span>{m.tray_dock_page_esc_closes({ key: kbd("escape") })}</span>
				<button
					class="send"
					disabled={st.text.trim() === "" && st.attachments.length === 0}
					onclick={() => dispatch({ type: "send", agents })}
				>
					{m.tray_dock_page_send()}
					<CornerDownLeft size={13} aria-hidden="true" />
				</button>
				{#if agents.length === 0}
					<button class="link" onclick={() => dispatch({ type: "openInAtlas" })}>
						{m.tray_dock_page_open_atlas()}
					</button>
				{/if}
			</div>
		</div>
	{:else if st.mode === "replying"}
		<div class="card">
			<div class="to">
				<span class="dot" data-state={reply.busy ? "working" : "idle"} aria-hidden="true"></span>
				<strong>{replying ? agentLabel(replying) : m.tray_dock_page_agent()}</strong>
				<span class="state">{replying ? STATE_LABEL[reply.busy ? "working" : replying.state] : ""}</span>
				<button class="link" onclick={() => dispatch({ type: "openInAtlas" })}>
					{m.tray_dock_page_open_in_atlas()}
					<ArrowUpRight size={12} aria-hidden="true" />
				</button>
			</div>
			<div class="lines" aria-live="polite">
				{#each reply.lines as l, i (i)}<p>{l}</p>{:else}<p class="dim">
						{m.tray_dock_page_waiting_for_the_agent()}
					</p>{/each}
			</div>
		</div>
	{:else if st.mode === "needsInput"}
		<div class="card need">
			<div class="to">
				<TriangleAlert size={14} aria-hidden="true" />
				<strong>
					{asking
						? m.tray_dock_page_needs_you({ agent: agentLabel(asking) })
						: m.tray_dock_page_an_agent_needs_you()}
				</strong>
				<button class="x" onclick={() => dispatch({ type: "esc" })} aria-label={m.tray_dock_page_dismiss()}>
					<X size={14} />
				</button>
			</div>
			<div class="lines">
				{#each replyOf(asking ?? { lastMessage: null, state: "waiting" }).lines as l, i (i)}<p>{l}</p>{/each}
			</div>
			<div class="foot">
				<span></span>
				<button class="send" onclick={() => dispatch({ type: "openInAtlas" })}>
					{m.tray_dock_page_open_in_atlas()}
					<ArrowUpRight size={13} aria-hidden="true" />
				</button>
			</div>
		</div>
	{/if}
</div>

<style>
	:global(html),
	:global(body) {
		background: transparent !important;
	}
	.dock {
		box-sizing: border-box;
		width: 100vw;
		color: var(--ca-text-primary);
		font-size: 12.5px;
		--line: color-mix(in oklab, var(--ca-text-primary) 12%, transparent);
	}
	.pill,
	.card {
		box-sizing: border-box;
		width: 100%;
		border: 0;
		color: inherit;
		background: var(--ca-surface-raised);
		box-shadow:
			inset 0 0 0 1px var(--line),
			0 6px 24px color-mix(in oklab, black 28%, transparent);
	}
	.pillrow {
		position: relative;
	}
	/* Inside the pill's right edge, invisible until the pointer is over the pill (or it has focus): the idle pill
	   stays quiet and the window needs no spare room around it. */
	.hide {
		position: absolute;
		top: 50%;
		right: 8px;
		display: grid;
		place-items: center;
		width: 22px;
		height: 22px;
		padding: 0;
		border: 0;
		border-radius: 50%;
		color: var(--ca-text-secondary);
		background: var(--ca-surface-raised);
		box-shadow: inset 0 0 0 1px var(--line);
		cursor: pointer;
		opacity: 0;
		transform: translateY(-50%);
	}
	.pillrow:hover .hide,
	.hide:focus-visible {
		opacity: 1;
	}
	.hide:hover {
		color: var(--ca-text-primary);
	}
	.pill {
		display: flex;
		align-items: center;
		gap: 8px;
		height: 36px;
		padding: 0 14px;
		border-radius: 18px;
		cursor: pointer;
		font: inherit;
	}
	.who {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-align: left;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	kbd {
		padding: 1px 6px;
		border-radius: 5px;
		font: inherit;
		font-size: 11px;
		color: var(--ca-text-secondary);
		box-shadow: inset 0 0 0 1px var(--line);
	}
	.dot {
		width: 8px;
		height: 8px;
		border-radius: 50%;
		background: var(--ca-text-tertiary, var(--line));
	}
	.dot[data-state="working"] {
		background: var(--ca-semantic-success);
	}
	.badge {
		min-width: 18px;
		padding: 0 5px;
		border-radius: 9px;
		text-align: center;
		font-size: 11px;
		color: var(--ca-surface-sunken);
		background: var(--ca-semantic-warning);
	}
	.card {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 12px;
		border-radius: 14px;
	}
	.card.need {
		box-shadow:
			inset 0 0 0 1px var(--ca-semantic-warning),
			0 6px 24px color-mix(in oklab, black 28%, transparent);
	}
	.to,
	.foot,
	.ask {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.to :global(.to-pick) {
		flex: 1;
		min-width: 0;
	}
	.to .x,
	.link,
	.ask button {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		color: var(--ca-text-secondary);
		font: inherit;
		background: transparent;
		border: 0;
		cursor: pointer;
	}
	.to strong {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.state {
		color: var(--ca-text-secondary);
	}
	textarea {
		box-sizing: border-box;
		width: 100%;
		resize: none;
		padding: 8px 10px;
		color: inherit;
		font: inherit;
		background: var(--ca-surface-sunken);
		border: 0;
		border-radius: 8px;
		box-shadow: inset 0 0 0 1px var(--line);
		outline: none;
	}
	textarea:focus-visible {
		box-shadow: inset 0 0 0 1px var(--ca-brand-main);
	}
	.ask {
		flex-wrap: wrap;
	}
	.err {
		display: flex;
		align-items: center;
		gap: 6px;
		margin: 0;
		color: var(--ca-semantic-error);
	}
	.foot {
		justify-content: space-between;
		color: var(--ca-text-secondary);
	}
	.send {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 4px 10px;
		color: var(--ca-surface-sunken);
		font: inherit;
		background: var(--ca-brand-main);
		border: 0;
		border-radius: 7px;
		cursor: pointer;
	}
	.send:disabled {
		opacity: 0.4;
		cursor: default;
	}
	.lines {
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-height: 120px;
		overflow: hidden;
	}
	.lines p {
		margin: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.dim {
		color: var(--ca-text-secondary);
	}
</style>
