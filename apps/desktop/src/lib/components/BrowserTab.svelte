<script lang="ts">
	import { said } from "#lib/shell/said.ts";
	import { onMount } from "svelte";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { kbd } from "#lib/keys.ts";
	import { invoke } from "@tauri-apps/api/core";
	import { listen } from "@tauri-apps/api/event";
	import { DropdownMenu, DropdownMenuItem, toast, TextField } from "@codeatlasdev/ui";
	import { ArrowLeft, ArrowRight, RotateCw, ExternalLink, MousePointerClick, Square } from "@lucide/svelte";
	import Art from "#lib/art/Art.svelte";
	import PortsHere from "#lib/components/PortsHere.svelte";
	import { api, errText } from "#lib/api.ts";
	import { toUrl, rememberUrl, browserPanes } from "#lib/stores/browser.svelte.ts";
	import { browserSurface } from "#lib/browserSync.ts";
	import { createWaiting, failureHint, idle, step, type LoadEvent } from "#lib/browserLoad.ts";
	import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
	import { tabName } from "#lib/stores/tabName.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { grabPrompt, type Grab } from "#lib/grab.ts";
	import { nativeRect } from "#lib/zoom.ts";
	import { watchSlot } from "#lib/native/slot.ts";
	import { m } from "#lib/i18n/m.ts";

	let { tab, visible }: { tab: Tab; visible: boolean } = $props();

	let area: HTMLDivElement | undefined = $state();
	let address = $state("");
	let editing = $state(false);
	let picking = $state(false);
	let grabbed = $state<{ grab: Grab; shot: string | null } | null>(null);
	/** Load state from the native events (`browserLoad.ts`): a failed load draws the tab's own screen. */
	let load = $state(idle);
	const failure = $derived(load.failure);
	/** Nothing drawn yet and no answer: the tab says so instead of a white page. */
	let waiting = $state(false);
	// svelte-ignore state_referenced_locally
	const wait = createWaiting(tab.id, (v) => {
		waiting = v;
		sync();
	});
	/** The page's load events drive the failure model here and the core's loading strip there. */
	function feed(e: LoadEvent) {
		load = step(load, e);
		wait.follow(load, e);
		if (e.event === "nav" || e.event === "reload") pane.loading.start();
		else if (e.event === "commit") pane.loading.progress();
		else if (e.event === "load" || e.event === "stop") pane.loading.finish();
		else if (e.event === "fail") pane.loading.fail();
		sync();
	}

	$effect(() => {
		if (!editing) address = tab.url ?? "";
	});

	/** The pane in window points (what the native child webview's frame takes; the slot itself is in CSS px). */
	function rect() {
		const r = area!.getBoundingClientRect();
		return nativeRect({ x: r.left, y: r.top, w: r.width, h: r.height });
	}

	// The native-view core (`lib/native/surface.ts`) serializes open → bounds → park per tab, measures when each call
	// runs (a stale rect can never win), carves the page transparent over the page, parks for swipes, reserves the 2 px
	// loading strip above the page and owns the stall timer; this file only says how a browser page is opened.
	// `{#each (t.id)}` keys this component by tab id: the id never changes for its lifetime.
	// svelte-ignore state_referenced_locally
	const pane = browserSurface({
		tab: tab.id,
		invoke,
		slot: () => area,
		shown: () => visible,
		// A failed or silent page is parked behind the tab's own screen, never a white rectangle.
		failed: () => !!failure || waiting,
		url: () => tab.url,
		onError: (e) => toast.error(errText(e)),
		// A load that neither finishes nor fails ends as a timeout.
		onStall: () => feed({ event: "stall", url: load.url }),
	});
	const sync = () => void pane.sync();

	$effect(() => {
		void visible;
		sync();
	});

	onMount(() => {
		const unwatch = watchSlot(area!, sync);
		const off = listen<LoadEvent | { event: "title"; title?: string; url?: string }>(
			`browser://${tab.id}`,
			(e) => {
				const p = e.payload;
				if (p.event === "title") {
					// A title arriving is the page being alive: a slow valid page is never marked stalled.
					pane.loading.progress();
					if (p.title && !tab.customLabel) tab.label = p.title.slice(0, 60);
					return;
				}
				feed(p);
				if ((p.event === "load" || p.event === "nav") && p.url) {
					tab.url = p.url;
					rememberUrl(tab.worktreeId, p.url);
				}
			},
		);
		browserPanes.set(tab.id, { focusAddress, reload: () => void nav("reload") });
		return () => {
			browserPanes.delete(tab.id);
			unwatch();
			wait.dispose();
			void off.then((u) => u());
			// Parked, not closed: the tab may only be re-parented (split/move). closeTab closes it.
			void pane.dispose();
		};
	});

	async function go() {
		editing = false;
		const url = toUrl(address);
		tab.url = url;
		rememberUrl(tab.worktreeId, url);
		if (pane.isOpen())
			await invoke("browser_navigate", { tab: tab.id, url }).catch((e) => toast.error(errText(e)));
		else sync();
	}

	/** ⌘L: the page is a native view that holds the keyboard, so the app takes it back before it focuses the field. */
	function focusAddress() {
		void invoke("browser_blur").catch(() => {});
		document.getElementById(`addr-${tab.id}`)?.focus();
	}

	const nav = (action: "back" | "forward" | "reload") => {
		// After a failed or stopped load the engine has no document to reload (`reload()` does nothing): go there again.
		const url = action === "reload" ? failure?.url || (failure && tab.url) : undefined;
		if (action === "reload") feed({ event: "reload" });
		return (
			url ? invoke("browser_navigate", { tab: tab.id, url }) : invoke("browser_nav", { tab: tab.id, action })
		).catch((e) => toast.error(errText(e)));
	};

	function stop() {
		feed({ event: "stop" });
		void invoke("browser_nav", { tab: tab.id, action: "stop" }).catch((e) => toast.error(errText(e)));
	}

	/** Screenshot of the picked element (window capture cropped to its rect). */
	async function screenshot(g: Grab): Promise<string | null> {
		const r = rect();
		const t = g.target.rectViewport;
		return invoke<string>("window_region_png", {
			x: r.x + t.x,
			y: r.y + t.y,
			w: Math.max(1, t.width),
			h: Math.max(1, t.height),
		}).catch(() => null);
	}

	async function pick() {
		if (picking) {
			picking = false;
			await invoke("browser_pick_cancel", { tab: tab.id }).catch(() => {});
			return;
		}
		picking = true;
		try {
			const grab = await invoke<Grab>("browser_pick", { tab: tab.id });
			grabbed = { grab, shot: await screenshot(grab) };
		} catch (e) {
			if (errText(e) !== "cancelled") toast.error(errText(e));
		} finally {
			picking = false;
		}
	}

	async function send(tabId: string | null) {
		if (!grabbed) return;
		const text = grabPrompt(grabbed.grab, grabbed.shot);
		// The pick is dropped only once an agent has it: a failed send or launch leaves it here to try again.
		if (tabId) {
			const sent = await agents.send(tabId, text).catch((e) => void toast.error(errText(e)));
			if (!sent) return;
		} else if (!(await agents.launch(tab.worktreeId, agents.defaultAgent, { prompt: text }))) return;
		grabbed = null;
		said(m.workbench_browser_sent_to_agent(), "sent");
	}

	function onkeydown(e: KeyboardEvent) {
		if (visible && e.key === "Escape" && picking) void pick();
	}
</script>

<svelte:window {onkeydown} />

<div class="browser">
	<div class="bar">
		<button title={m.common_action_back()} onclick={() => nav("back")}><ArrowLeft size={14} /></button>
		<button title={m.workbench_browser_forward()} onclick={() => nav("forward")}>
			<ArrowRight size={14} />
		</button>
		<button title={m.workbench_browser_reload()} onclick={() => nav("reload")}><RotateCw size={13} /></button>
		<TextField
			class="address"
			size="sm"
			id="addr-{tab.id}"
			list="hist-{tab.id}"
			bind:value={address}
			aria-label={m.workbench_browser_address_placeholder({ key: kbd("cmd-l") })}
			onfocus={(e) => {
				editing = true;
				(e.target as HTMLInputElement).select();
			}}
			onblur={() => (editing = false)}
			onkeydown={(e) => e.key === "Enter" && go()}
			placeholder={m.workbench_browser_address_placeholder({ key: kbd("cmd-l") })}
		/>
		<datalist id="hist-{tab.id}">
			{#each ws.doc.urlHistory[tab.worktreeId] ?? [] as u (u)}<option value={u}></option>{/each}
		</datalist>
		<button class:on={picking} title={m.workbench_browser_design_mode()} onclick={pick}>
			<MousePointerClick size={14} />
		</button>
		<button
			title={m.workbench_browser_open_in_system_browser()}
			onclick={() => tab.url && api.openUrl(tab.url)}
		>
			<ExternalLink size={13} />
		</button>
	</div>
	{#if grabbed}
		<div class="grabbed">
			<code>{grabbed.grab.target.selector}</code>
			{#if grabbed.shot}<span class="dim">{m.workbench_browser_with_screenshot()}</span>{/if}
			<span class="spacer"></span>
			<DropdownMenu align="end">
				{#snippet trigger()}<span class="send">{m.capture_quick_page_send_to_agent()}</span>{/snippet}
				{#each agents.tabsIn(tab.worktreeId) as t (t.id)}
					<DropdownMenuItem onclick={() => send(t.id)}>
						{tabName(t)}
					</DropdownMenuItem>
				{/each}
				<DropdownMenuItem onclick={() => send(null)}>
					{m.workbench_new_tab_menu_new_session({ label: agents.defaultAgent })}
				</DropdownMenuItem>
			</DropdownMenu>
			<button onclick={() => (grabbed = null)}>{m.capture_discard()}</button>
		</div>
	{/if}
	{#if picking}<div class="hint">{m.workbench_browser_pick_hint({ key: kbd("escape") })}</div>{/if}
	<div class="area" bind:this={area}>
		<!-- The slot's own colour; the core carves the page's hole out of it (never out of the slot). -->
		<div class="fill" data-native-fill></div>
		{#if !tab.url}
			<div class="state">
				<p class="title">{m.workbench_new_tab_menu_new_tab()}</p>
				<p class="dim">{m.workbench_browser_empty_hint({ key: kbd("cmd-l") })}</p>
				{#if visible}<PortsHere
						worktreeId={tab.worktreeId}
						onopen={(url) => ((address = url), void go())}
					/>{/if}
			</div>
		{:else if waiting}
			<div class="state" role="status">
				<Art scene="page-waiting" size="lg" />
				<p class="title">{m.workbench_browser_waiting_title()}</p>
				<p class="dim url">{load.url || tab.url}</p>
				<p class="dim">{m.workbench_browser_waiting_hint()}</p>
				<div class="actions">
					<button class="primary" onclick={stop}>
						<Square size={13} />
						{m.workbench_browser_stop_loading()}
					</button>
					<button onclick={() => tab.url && api.openUrl(tab.url)}>
						<ExternalLink size={13} />
						{m.workbench_browser_open_in_browser()}
					</button>
				</div>
			</div>
		{:else if failure}
			<div class="state">
				<Art scene="browser-down" size="lg" />
				<p class="title">{m.workbench_browser_failure_title()}</p>
				<p class="dim url">{failure.url || tab.url}</p>
				<p class="dim">{failureHint(failure)}</p>
				<div class="actions">
					<button class="primary" onclick={() => nav("reload")}>
						<RotateCw size={13} />
						{m.common_action_retry()}
					</button>
					<button onclick={() => tab.url && api.openUrl(tab.url)}>
						<ExternalLink size={13} />
						{m.workbench_browser_open_in_browser()}
					</button>
				</div>
			</div>
		{/if}
	</div>
</div>

<style>
	.browser {
		flex: 1;
		display: flex;
		flex-direction: column;
		min-height: 0;
	}
	.bar {
		position: relative;
		display: flex;
		align-items: center;
		gap: 4px;
		padding: 4px 8px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.bar button,
	.grabbed button {
		display: inline-flex;
		padding: 4px;
		border: 0;
		border-radius: 5px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.bar button.on {
		color: var(--ca-brand-contrast);
		background: var(--ca-brand-fill);
	}
	:global(.ca-tf.address) {
		flex: 1;
	}
	.grabbed,
	.hint {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 6px 10px;
		font-size: 12px;
		background: color-mix(in oklab, var(--ca-brand-main) 10%, transparent);
	}
	.spacer {
		flex: 1;
	}
	.send {
		padding: 3px 10px;
		border-radius: 6px;
		background: var(--ca-brand-fill);
		color: var(--ca-brand-contrast);
		font-weight: 600;
	}
	.area {
		position: relative;
		flex: 1;
		min-height: 0;
	}
	.fill {
		position: absolute;
		inset: 0;
		pointer-events: none;
		background: var(--ca-surface-base);
	}
	.state {
		position: absolute;
		inset: 0;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: 8px;
		padding: 24px;
		text-align: center;
		color: var(--ca-text-secondary);
	}
	.state .title {
		margin: 4px 0 0;
		font-size: 15px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.state p {
		margin: 0;
		font-size: 12.5px;
		max-width: 420px;
	}
	.state .url {
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		font-size: 12px;
		overflow-wrap: anywhere;
	}
	.actions {
		display: flex;
		gap: 8px;
		margin-top: 10px;
	}
	.actions button {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 6px 12px;
		border-radius: 7px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: none;
		color: var(--ca-text-primary);
		font: inherit;
		font-size: 12.5px;
	}
	.actions button.primary {
		border-color: transparent;
		background: var(--ca-brand-fill);
		color: var(--ca-brand-contrast);
	}
	.dim {
		color: var(--ca-text-secondary);
	}
</style>
