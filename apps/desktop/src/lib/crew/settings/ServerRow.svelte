<!-- A crew server's Atlas version next to this app's, and the Update button: `atlas crew update` with its stages, the
     sudo password only when asked, an optional pause of the crew and a way back to the previous version. -->
<script lang="ts">
	import { onMount, untrack } from "svelte";
	import { invoke } from "@tauri-apps/api/core";
	import { Button, Checkbox, Collapsible, Dialog, Spinner, TextField, toast } from "@codeatlasdev/ui";
	import { Check, CircleAlert } from "@lucide/svelte";
	import { clock as every } from "#lib/clock.svelte.ts";
	import Row from "#lib/settings/Row.svelte";
	import { clock as mmss } from "#lib/settings/mobile.ts";
	import { ServerUpdate } from "#lib/crew/access/serverUpdate.svelte.ts";
	import { stagesOf } from "#lib/crew/access/updateStages.ts";
	import { versionState } from "#lib/crew/access/serverVersion.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { updatingServer } from "#lib/crew/workspace/updating.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, name, update: given }: { hostKey: string; name: string; update?: ServerUpdate } = $props();

	const appVersion = $derived(updates.info?.app.version ?? null);
	// Made once per row, never from a prop default (a derivation): see BrowsersRow.
	// svelte-ignore state_referenced_locally
	const u = given ?? new ServerUpdate(hostKey, { app: () => updates.info?.app.version ?? null });

	const online = $derived(crew.serverOk(hostKey));
	const updating = $derived(updatingServer(hostKey));
	const ver = $derived(versionState(u.version, appVersion));
	const stale = $derived(ver === "current" && u.staleUnits);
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

	async function go() {
		await u.run(rollbackMode);
		if (u.phase === "updated") {
			toast.success(
				u.endedOn
					? rollbackMode
						? m.crew_access_rollback_done({ version: u.endedOn })
						: m.crew_access_done({ version: u.endedOn })
					: m.crew_access_done_plain(),
			);
		}
	}

	const chip = $derived(
		stale
			? m.crew_access_state_stale()
			: ver === "current"
				? m.crew_access_state_current()
				: ver === "behind"
					? m.crew_access_state_behind()
					: ver === "ahead"
						? m.crew_access_state_ahead()
						: m.crew_access_state_unknown(),
	);
	const why = $derived(
		updating
			? m.crew_workspace_sidebar_updating({ server: updating })
			: !online
				? m.crew_access_update_offline()
				: !u.admin
					? m.crew_access_update_no_admin()
					: stale
						? m.crew_access_state_stale_hint()
						: ver === "ahead"
							? m.crew_access_state_ahead_hint()
							: ver === "unknown" && u.version === null && u.versionError
								? m.crew_access_state_unknown_hint()
								: undefined,
	);
	const target = $derived(u.admin?.target ?? "");
	const done = $derived(["updated", "rolledBack", "down", "failed"].includes(u.phase));
	const elapsed = $derived(u.running ? Math.max(0, Math.floor((now - u.startedAt) / 1000)) : 0);

	/** The address is set where the server's browsers are: its Resources section, on that row. */
	function toAddress() {
		crewNav.openSettings({ hostKey, section: "resources", item: "crew-browsers" });
	}
</script>

<Row id="crew-server-version" label={m.crew_access_server_label()} description={why}>
	<div class="server" data-testid="crew-server">
		<dl class="facts">
			<dt>{m.crew_access_label_server_version()}</dt>
			<dd class="ca-selectable">{u.version ?? m.crew_access_version_unknown()}</dd>
			<dt>{m.crew_access_label_app_version()}</dt>
			<dd class="ca-selectable">{appVersion ?? "…"}</dd>
			<dt>{m.crew_access_label_status()}</dt>
			<dd class="status">
				<span class="online" class:on={online}>
					{updating
						? m.crew_workspace_sidebar_footer_server_updating()
						: online
							? m.settings_agents_crew_status_online()
							: m.settings_agents_crew_status_offline()}
				</span>
				<!-- Nothing to say about a version nobody can read while the server is being updated. -->
				{#if !updating}
					<span class="chip" data-state={stale ? "behind" : ver}>
						{#if ver === "current" && !stale}<Check size={11} />{:else if ver !== "behind"}<CircleAlert
								size={11}
							/>{/if}
						{chip}
					</span>
				{/if}
			</dd>
		</dl>
		{#if u.running || (ver === "behind" && appVersion) || stale || u.previous || (online && !u.admin)}
			<div class="actions">
				{#if u.running}
					<Button size="sm" variant="ghost" onclick={() => (open = true)}>
						{#snippet leading()}<Spinner size={12} />{/snippet}
						{m.crew_access_elapsed({ time: mmss(elapsed) })}
					</Button>
				{:else}
					{#if ver === "behind" && appVersion}
						<Button size="sm" disabled={!u.canRun} onclick={() => openSheet(false)}>
							{m.crew_access_update_to({ version: appVersion })}
						</Button>
					{/if}
					{#if stale}
						<Button size="sm" disabled={!u.canRun} onclick={() => openSheet(false)}>
							{m.crew_access_update_files()}
						</Button>
					{/if}
					{#if u.previous}
						<Button size="sm" variant="ghost" disabled={!u.canRun} onclick={() => openSheet(true)}>
							{m.crew_access_rollback_to({ version: u.previous })}
						</Button>
					{/if}
				{/if}
				{#if online && !u.admin}
					<Button size="sm" variant="ghost" onclick={toAddress}>{m.crew_access_update_set_address()}</Button>
				{/if}
			</div>
		{/if}
	</div>
</Row>

<Dialog
	bind:open
	title={rollbackMode ? m.crew_access_sheet_title_rollback({ name }) : m.crew_access_sheet_title({ name })}
	size="md"
>
	<div class="sheet">
		{#if u.phase === "idle"}
			<p class="from-to ca-selectable">
				{rollbackMode
					? (u.previous ?? "")
					: stale
						? m.crew_access_state_stale_hint()
						: m.crew_access_sheet_from_to({ from: u.version ?? "?", to: appVersion ?? "?" })}
			</p>
			<p class="kept">{rollbackMode ? m.crew_access_sheet_kept_rollback() : m.crew_access_sheet_kept()}</p>
			<div class="pause">
				<Checkbox bind:checked={u.pauseFirst} label={m.crew_access_sheet_pause()} />
				<p class="hint">{m.crew_access_sheet_pause_hint()}</p>
			</div>
		{:else}
			<ol class="stages" aria-live="polite">
				{#each stagesOf(u.progress) as s (s.id)}
					<li data-state={s.state}>
						<span class="mark">
							{#if s.state === "done"}<Check size={13} />{:else if s.state === "active"}<Spinner
									size={12}
								/>{/if}
						</span>
						{s.label}
					</li>
				{/each}
			</ol>
			{#if u.running}
				<p class="hint">{m.crew_access_elapsed({ time: mmss(elapsed) })}</p>
			{/if}
		{/if}

		{#if u.phase === "updated"}
			<p class="outcome ok" role="status">
				{u.endedOn
					? rollbackMode
						? m.crew_access_rollback_done({ version: u.endedOn })
						: m.crew_access_done({ version: u.endedOn })
					: m.crew_access_done_plain()}
			</p>
		{:else if u.phase === "rolledBack"}
			<p class="outcome warn" role="alert">
				{u.endedOn ? m.crew_access_rolled_back({ version: u.endedOn }) : m.crew_access_rolled_back_plain()}
			</p>
		{:else if u.phase === "down"}
			<p class="outcome bad" role="alert">{m.crew_access_down({ target })}</p>
		{:else if u.phase === "failed"}
			<p class="outcome bad" role="alert"><b>{m.crew_access_failed()}</b> {u.error}</p>
		{/if}

		{#if u.needsPassword}
			<div class="pw">
				<p class="hint">{m.crew_access_sheet_password_hint()}</p>
				<TextField
					label={m.crew_settings_browsers_row_sudo_password()}
					type="password"
					bind:value={u.password}
					disabled={u.running}
					autofocus
				/>
			</div>
		{/if}

		{#if u.log.length > 0}
			<Collapsible variant="flush" title={m.crew_access_log()}>
				<pre class="log">{u.log.join("\n")}</pre>
			</Collapsible>
		{/if}
	</div>
	{#snippet actions()}
		{#if u.running}
			<Button variant="ghost" onclick={() => (open = false)}>{m.common_action_close()}</Button>
		{:else if u.phase === "idle"}
			<Button variant="ghost" onclick={() => (open = false)}>{m.common_action_cancel()}</Button>
			<Button disabled={!u.canRun} onclick={go}>
				{rollbackMode ? m.crew_access_sheet_start_rollback() : m.crew_access_sheet_start()}
			</Button>
		{:else}
			<Button
				variant="ghost"
				onclick={() => {
					open = false;
					void u.cancelPending();
				}}
			>
				{m.common_action_close()}
			</Button>
			{#if u.phase === "failed" || u.phase === "down"}
				<Button disabled={!u.canRun || (u.needsPassword && !u.password)} onclick={go}>
					{m.common_action_retry()}
				</Button>
			{/if}
		{/if}
	{/snippet}
</Dialog>

<style>
	.server {
		display: flex;
		flex-direction: column;
		align-items: flex-end;
		gap: 10px;
		min-width: 260px;
	}
	/* Label and value, each on its line; the action sits under them in the row's control column. */
	.facts {
		margin: 0;
		display: grid;
		grid-template-columns: max-content max-content;
		column-gap: 16px;
		row-gap: 6px;
		align-items: center;
		font-size: 12.5px;
	}
	.facts dt {
		color: var(--ca-text-secondary);
	}
	.facts dd {
		margin: 0;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-primary);
	}
	.status {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		justify-content: flex-end;
		gap: 8px;
	}
	.online {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.online.on {
		color: var(--ca-success-main, #30d158);
	}
	.chip {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		font-size: 11.5px;
		font-weight: 600;
		padding: 2px 8px;
		border-radius: 999px;
		background: var(--ca-surface-sunken);
		color: var(--ca-text-secondary);
	}
	.chip[data-state="current"] {
		color: var(--ca-success-main, #30d158);
	}
	.chip[data-state="behind"] {
		background: color-mix(in oklab, var(--ca-brand-main) 16%, transparent);
		color: var(--ca-text-primary);
	}
	.chip[data-state="ahead"],
	.chip[data-state="unknown"] {
		background: color-mix(in oklab, var(--ca-warning-main, #ff9f0a) 18%, transparent);
		color: var(--ca-text-primary);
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
	.kept,
	.hint {
		margin: 0;
		font-size: 12px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	.pause {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.stages {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.stages li {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 13px;
		color: var(--ca-text-tertiary, var(--ca-text-secondary));
	}
	.stages li[data-state="active"] {
		color: var(--ca-text-primary);
		font-weight: 600;
	}
	.stages li[data-state="done"] {
		color: var(--ca-text-secondary);
	}
	.mark {
		display: grid;
		place-items: center;
		width: 16px;
		height: 16px;
	}
	.outcome {
		margin: 0;
		font-size: 13px;
		line-height: 1.45;
	}
	.outcome.ok {
		color: var(--ca-success-main, #30d158);
	}
	.outcome.warn {
		color: var(--ca-warning-main, #ff9f0a);
	}
	.outcome.bad {
		color: var(--ca-error-main, #ff453a);
	}
	.pw {
		display: flex;
		flex-direction: column;
		gap: 6px;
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
</style>
