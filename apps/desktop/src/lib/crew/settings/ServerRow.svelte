<!-- How a crew server is and what to do about it, in one picture: its Atlas version next to this computer's, the update
     with its steps on the page, the sudo password only when asked, an optional pause of the crew and a way back to the
     previous version (`atlas crew update`). A server joined with a code has no ssh: the update is the owner's. -->
<script lang="ts">
	import { onMount, untrack } from "svelte";
	import { invoke } from "@tauri-apps/api/core";
	import { Button, Checkbox, Collapsible, Dialog, Spinner, TextField, toast } from "@codeatlasdev/ui";
	import { ArrowUp, Check, CircleAlert, Laptop, Server, Unplug } from "@lucide/svelte";
	import { clock as every } from "#lib/clock.svelte.ts";
	import { clock as mmss } from "#lib/settings/mobile.ts";
	import { keptUpdates, ServerUpdate } from "#lib/crew/access/serverUpdate.svelte.ts";
	import { stagesOf } from "#lib/crew/access/updateStages.ts";
	import { versionState } from "#lib/crew/access/serverVersion.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { updatingServer } from "#lib/crew/workspace/updating.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		hostKey,
		name,
		update: given,
		ownerOnly = null,
		waiting = 0,
	}: {
		hostKey: string;
		name: string;
		update?: ServerUpdate;
		ownerOnly?: string | null;
		/** Things of this server that wait for the person, listed under this piece: it never says there is nothing to do. */
		waiting?: number;
	} = $props();

	const appVersion = $derived(updates.info?.app.version ?? null);
	// Made once per row, never from a prop default (a derivation): see BrowsersRow.
	// svelte-ignore state_referenced_locally
	const u =
		given ??
		keptUpdates[hostKey] ??
		new ServerUpdate(hostKey, { app: () => updates.info?.app.version ?? null });

	const online = $derived(crew.serverOk(hostKey));
	const updating = $derived(updatingServer(hostKey));
	const ver = $derived(versionState(u.version, appVersion));
	const stale = $derived(ver === "current" && u.staleUnits);
	/** A computer without ssh, or someone who is not the owner: the update is not theirs to run. */
	const notMine = $derived(crew.isJoined(hostKey) || ownerOnly !== null);
	let open = $state(false);
	let rollbackMode = $state(false);
	let now = $state(Date.now());

	onMount(() => {
		if (!updates.info)
			void invoke<NonNullable<typeof updates.info>>("system_info").then(
				(i) => (updates.info ??= i),
				() => {},
			);
		return every.every(1000, () => (now = Date.now()));
	});
	// The version is read when the server is reachable, and again when it comes back.
	$effect(() => {
		if (online) untrack(() => void u.readVersion());
	});

	// A current server can still run under the unit files of an older install: asked once it is known to be current.
	$effect(() => {
		if (online && ver === "current") untrack(() => void u.readUnits());
	});

	function openSheet(rollback: boolean) {
		rollbackMode = rollback;
		u.prepare();
		open = true;
	}

	async function go(rollback: boolean) {
		await u.run(rollback);
		if (u.phase === "updated") {
			toast.success(
				u.endedOn
					? rollback
						? m.crew_access_rollback_done({ version: u.endedOn })
						: m.crew_access_done({ version: u.endedOn })
					: m.crew_access_done_plain(),
			);
		}
	}

	/** What the page says first, the picture it draws and the one thing it offers. */
	const mode = $derived(
		u.running || updating
			? "updating"
			: u.phase === "down" ||
				  u.phase === "rolledBack" ||
				  (u.phase === "failed" && !(ver === "current" && !stale))
				? "failed"
				: !online && crew.servers.find((h) => h.key === hostKey)?.conn === "loading"
					? "checking"
					: !online
						? "offline"
						: stale
							? "files"
							: u.version === null && !u.versionError
								? "checking"
								: ver,
	);
	const server = $derived(crewServerLabel(name));
	const headline = $derived(
		mode === "updating"
			? m.crew_access_hero_updating({ server })
			: mode === "failed"
				? m.crew_access_failed()
				: mode === "checking"
					? m.crew_access_hero_checking({ server })
					: mode === "offline"
						? m.crew_access_hero_offline({ server })
						: mode === "files" || mode === "behind"
							? m.crew_access_hero_behind({ server })
							: mode === "current"
								? waiting > 0
									? m.crew_server_page_home_waits_title({ server, count: waiting })
									: m.crew_access_hero_current({ server })
								: mode === "ahead"
									? m.crew_access_state_ahead()
									: m.crew_access_state_unknown(),
	);
	const target = $derived(u.admin?.target ?? "");
	const body = $derived.by(() => {
		if (crew.isJoined(hostKey)) return m.crew_access_hero_joined({ server });
		if (ownerOnly) return ownerOnly;
		// An update somebody else started has no steps to show: what happens next is said instead.
		if (mode === "updating") return u.running ? "" : m.crew_workspace_sidebar_updating_back();
		if (mode === "checking") return "";
		if (mode === "failed") {
			if (u.phase === "down") return m.crew_access_down({ target });
			if (u.phase === "rolledBack")
				return u.endedOn
					? m.crew_access_rolled_back({ version: u.endedOn })
					: m.crew_access_rolled_back_plain();
			return u.needsPassword ? m.crew_access_needs_password() : u.error;
		}
		if (mode === "offline") return m.crew_access_hero_offline_body();
		if (!u.admin) return m.crew_access_update_no_admin();
		if (mode === "files") return m.crew_access_state_stale_hint();
		if (mode === "behind") return m.crew_access_sheet_kept();
		if (mode === "ahead") return m.crew_access_state_ahead_hint();
		if (mode === "unknown") return u.versionError ? m.crew_access_state_unknown_hint() : "";
		return u.phase === "updated" && u.endedOn
			? u.progress.rollback
				? m.crew_access_rollback_done({ version: u.endedOn })
				: m.crew_access_done({ version: u.endedOn })
			: waiting > 0
				? m.crew_server_page_home_waits()
				: m.crew_access_hero_current_body();
	});
	const elapsed = $derived(u.running ? Math.max(0, Math.floor((now - u.startedAt) / 1000)) : 0);

	/** The address is set where the server's browsers are: its Resources section, on that row. */
	function toAddress() {
		crewNav.openSettings({ hostKey, section: "resources", item: "crew-browsers" });
	}
</script>

<div class="hero" data-testid="crew-server" data-setting="crew-server-version" data-state={mode}>
	<div class="said" role="status" aria-live="polite">
		<h2>{headline}</h2>
		<!-- Always there, so nothing under it moves when the answer arrives. -->
		<p class="ca-selectable">{body}</p>
	</div>

	<!-- This computer, the line to the server, and the server: the version difference is seen on the line. -->
	<div class="link">
		<figure>
			<span class="node"><Laptop size={24} aria-hidden="true" /></span>
			<figcaption>
				{m.crew_access_this_computer()}
				<b class="ca-selectable" data-testid="app-version">{appVersion ?? "…"}</b>
			</figcaption>
		</figure>
		<div class="wire" aria-hidden="true">
			{#if mode === "offline"}<span class="break"><Unplug size={16} /></span>{/if}
		</div>
		<figure class="far">
			<span class="node">
				<Server size={24} aria-hidden="true" />
				<span class="badge">
					{#if mode === "current"}<Check size={12} />{:else if mode === "behind" || mode === "files"}<ArrowUp
							size={12}
						/>{:else if mode === "updating"}<Spinner size={12} />{:else}<CircleAlert size={12} />{/if}
				</span>
			</span>
			<figcaption>
				{crewServerLabel(name)}
				<b class="ca-selectable" data-testid="server-version"
					>{u.version ?? m.crew_access_version_unknown()}</b
				>
			</figcaption>
		</figure>
	</div>

	{#if mode === "updating" && u.running}
		<ol class="stages">
			{#each stagesOf(u.progress) as s (s.id)}
				<li data-state={s.state} aria-current={s.state === "active" ? "step" : undefined}>
					<span class="mark">
						{#if s.state === "done"}<Check size={13} />{:else if s.state === "active"}<Spinner
								size={12}
							/>{/if}
					</span>
					{s.label}
				</li>
			{/each}
		</ol>
		<p class="hint">{m.crew_access_keep_open()} · {m.crew_access_elapsed({ time: mmss(elapsed) })}</p>
	{/if}

	{#if mode === "failed" && !online}
		<p class="hint">{m.crew_access_hero_offline({ server })}</p>
	{:else if mode === "failed" && u.phase === "failed" && !u.needsPassword}
		<p class="hint">{m.crew_access_failed_next()}</p>
	{/if}

	{#if u.needsPassword && mode === "failed"}
		<form
			class="pw"
			onsubmit={(e) => {
				e.preventDefault();
				void go(u.progress.rollback);
			}}
		>
			<TextField
				label={m.crew_settings_browsers_row_sudo_password()}
				type="password"
				bind:value={u.password}
			/>
			<p class="hint">{m.crew_access_sheet_password_hint()}</p>
		</form>
	{/if}

	<div class="actions">
		{#if mode === "offline"}
			<Button
				variant="outlined"
				disabled={crew.servers.find((h) => h.key === hostKey)?.retrying}
				onclick={() => void crew.retryServer(hostKey)}
			>
				{m.common_action_retry()}
			</Button>
		{/if}
		{#if !notMine}
			{#if mode === "behind"}
				<Button disabled={!u.canRun} onclick={() => openSheet(false)}>
					{m.crew_access_update_to({ version: appVersion ?? "" })}
				</Button>
			{:else if mode === "files"}
				<Button disabled={!u.canRun} onclick={() => openSheet(false)}>{m.crew_access_update_files()}</Button>
			{:else if mode === "failed" && !online}
				<!-- The update cannot run until the server answers: the press asks it again. -->
				<Button
					disabled={crew.servers.find((h) => h.key === hostKey)?.retrying}
					onclick={() => void crew.retryServer(hostKey)}
				>
					{m.common_action_retry()}
				</Button>
			{:else if mode === "failed"}
				<Button
					disabled={!u.canRun || (u.needsPassword && !u.password)}
					onclick={() => void go(u.progress.rollback)}
				>
					{m.common_action_retry()}
				</Button>
				{#if u.needsPassword}
					<Button
						variant="ghost"
						onclick={() => {
							void u.cancelPending();
							u.prepare();
						}}
					>
						{m.common_action_cancel()}
					</Button>
				{/if}
			{/if}
			{#if online && !u.admin}
				<Button variant="ghost" onclick={toAddress}>{m.crew_access_update_set_address()}</Button>
			{/if}
			{#if u.previous && !u.running}
				<Button size="sm" variant="ghost" disabled={!u.canRun} onclick={() => openSheet(true)}>
					{m.crew_access_rollback_to({ version: u.previous })}
				</Button>
			{/if}
		{/if}
	</div>

	{#if u.log.length > 0 && (mode === "updating" || mode === "failed")}
		<div class="logbox">
			<Collapsible variant="flush" title={m.crew_access_log()}>
				<pre class="log">{u.log.join("\n")}</pre>
			</Collapsible>
		</div>
	{/if}
</div>

<Dialog
	bind:open
	title={rollbackMode ? m.crew_access_sheet_title_rollback({ name }) : m.crew_access_sheet_title({ name })}
	size="md"
>
	<div class="sheet">
		<p class="from-to ca-selectable">
			{rollbackMode
				? (u.previous ?? "")
				: ver === "current"
					? m.crew_access_state_stale_hint()
					: m.crew_access_sheet_from_to({ from: u.version ?? "?", to: appVersion ?? "?" })}
		</p>
		<p class="hint">{rollbackMode ? m.crew_access_sheet_kept_rollback() : m.crew_access_sheet_kept()}</p>
		<div class="pause">
			<Checkbox bind:checked={u.pauseFirst} label={m.crew_access_sheet_pause()} />
			<p class="hint">{m.crew_access_sheet_pause_hint()}</p>
		</div>
	</div>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (open = false)}>{m.common_action_cancel()}</Button>
		<Button
			disabled={!u.canRun}
			onclick={() => {
				open = false;
				void go(rollbackMode);
			}}
		>
			{rollbackMode ? m.crew_access_sheet_start_rollback() : m.crew_access_sheet_start()}
		</Button>
	{/snippet}
</Dialog>

<style>
	.hero {
		--tone: var(--ca-outline-subtle);
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 20px;
		padding: 28px 20px 22px;
		border-radius: 14px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-raised);
		text-align: center;
		container-type: inline-size;
	}
	.hero[data-state="current"] {
		--tone: var(--ca-semantic-success);
	}
	.hero[data-state="behind"],
	.hero[data-state="files"],
	.hero[data-state="updating"] {
		--tone: var(--ca-brand-main);
	}
	.hero[data-state="ahead"],
	.hero[data-state="unknown"] {
		--tone: var(--ca-semantic-warning);
	}
	.hero[data-state="offline"],
	.hero[data-state="failed"] {
		--tone: var(--ca-semantic-error);
	}
	h2 {
		margin: 0;
		font-size: 20px;
		font-weight: 650;
		line-height: 1.25;
		text-wrap: balance;
	}
	.said p {
		max-width: 56ch;
		min-height: 1.5em;
		margin: 6px auto 0;
		font-size: 13px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
		text-wrap: pretty;
		overflow-wrap: anywhere;
	}
	.link {
		display: flex;
		align-items: flex-start;
		width: 100%;
		max-width: 480px;
	}
	figure {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 8px;
		width: 128px;
		margin: 0;
	}
	figcaption {
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-width: 100%;
		font-size: 12px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	figcaption b {
		font-size: 13px;
		font-weight: 600;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-primary);
	}
	.node {
		position: relative;
		display: grid;
		place-items: center;
		width: 60px;
		height: 60px;
		border-radius: 16px;
		background: var(--ca-surface-sunken);
		border: 1.5px solid var(--ca-outline-subtle);
	}
	.far .node {
		border-color: var(--tone);
		background: color-mix(in oklab, var(--tone) 12%, var(--ca-surface-sunken));
	}
	.badge {
		position: absolute;
		top: -8px;
		right: -8px;
		display: grid;
		place-items: center;
		width: 22px;
		height: 22px;
		border-radius: 50%;
		background: var(--ca-surface-raised);
		border: 1.5px solid var(--tone);
		color: var(--tone);
	}
	.wire {
		position: relative;
		flex: 1;
		height: 3px;
		margin-top: 29px;
		border-radius: 2px;
		background: var(--tone);
	}
	[data-state="behind"] .wire,
	[data-state="files"] .wire,
	[data-state="updating"] .wire {
		background: repeating-linear-gradient(90deg, var(--tone) 0 8px, transparent 8px 14px);
	}
	/* Data moving to the server, only while an update runs. */
	[data-state="updating"] .wire {
		animation: flow 0.9s linear infinite;
	}
	@keyframes flow {
		to {
			background-position-x: 14px;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		[data-state="updating"] .wire {
			animation: none;
		}
	}
	.break {
		position: absolute;
		top: 50%;
		left: 50%;
		transform: translate(-50%, -50%);
		display: grid;
		place-items: center;
		padding: 0 6px;
		background: var(--ca-surface-raised);
		color: var(--tone);
	}
	.stages {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 10px;
		text-align: left;
	}
	.stages li {
		display: flex;
		align-items: center;
		gap: 10px;
		font-size: 13px;
		color: var(--ca-text-secondary);
		opacity: 0.6;
	}
	.stages li[data-state="active"] {
		color: var(--ca-text-primary);
		font-weight: 600;
		opacity: 1;
	}
	.stages li[data-state="done"] {
		opacity: 1;
	}
	.mark {
		display: grid;
		place-items: center;
		width: 20px;
		height: 20px;
		border-radius: 50%;
		border: 1.5px solid var(--ca-outline-subtle);
	}
	li[data-state="done"] .mark {
		border-color: var(--ca-semantic-success);
		color: var(--ca-semantic-success);
	}
	li[data-state="active"] .mark {
		border-color: transparent;
	}
	.hint {
		margin: 0;
		font-size: 12px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	.pw {
		display: flex;
		flex-direction: column;
		gap: 6px;
		width: 100%;
		max-width: 320px;
		text-align: left;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: 8px;
	}
	.actions:not(:has(button)) {
		display: none;
	}
	.logbox {
		width: 100%;
		text-align: left;
	}
	.sheet {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	.from-to {
		margin: 0;
		font: 600 13px/1.3 var(--ca-font-mono, monospace);
	}
	.pause {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.log {
		margin: 0;
		max-height: 180px;
		overflow: auto;
		padding: 8px;
		border-radius: 6px;
		background: var(--ca-surface-sunken);
		font: 11px/1.45 var(--ca-font-mono, monospace);
		white-space: pre-wrap;
		user-select: text;
	}
	/* Up to date is a line of health, not a picture: the header already says the version. Asked about, the same line. */
	.hero:is([data-state="current"], [data-state="checking"]) {
		align-items: flex-start;
		gap: 10px;
		padding: 14px 16px;
		text-align: left;
	}
	.hero:is([data-state="current"], [data-state="checking"]) h2 {
		font-size: 13px;
	}
	.hero:is([data-state="current"], [data-state="checking"]) .said p {
		margin: 2px 0 0;
		font-size: 12px;
	}
	.hero:is([data-state="current"], [data-state="checking"]) .link {
		display: none;
	}
	@container (max-width: 380px) {
		figure {
			width: 96px;
		}
	}
</style>
