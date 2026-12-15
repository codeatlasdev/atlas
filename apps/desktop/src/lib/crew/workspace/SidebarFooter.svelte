<script lang="ts">
	/**
	 * SidebarFooter — user avatar and the crew server pill. With no crew server the pill is the "Add a crew server"
	 * call to action; otherwise it opens a click menu (integrations, crew server settings, help).
	 */
	import { Settings, CircleHelp, User, Plug2, Pause, Play } from "@lucide/svelte";
	import { toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { connectedIntegrationIds } from "#lib/crew/integrations.ts";
	import CrewFlag from "#lib/crew/CrewFlag.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		onintegrations,
		onsettings,
		onhelp,
	}: { onintegrations: () => void; onsettings: () => void; onhelp: () => void } = $props();

	let open = $state(false);
	let wrap = $state<HTMLElement>();
	$effect(() => {
		if (!open) return;
		const onDown = (e: PointerEvent) => {
			if (wrap && !wrap.contains(e.target as Node)) open = false;
		};
		const onKey = (e: KeyboardEvent) => {
			if (e.key === "Escape") open = false;
		};
		document.addEventListener("pointerdown", onDown, true);
		document.addEventListener("keydown", onKey);
		return () => {
			document.removeEventListener("pointerdown", onDown, true);
			document.removeEventListener("keydown", onKey);
		};
	});

	const remoteServers = $derived(crew.servers.filter((h) => h.key !== ""));
	const connectedCount = $derived(connectedIntegrationIds(githubCrew.connected).size);

	const paused = $derived(remoteServers.some((h) => h.paused === true));

	/** Pause every crew server, or resume the paused ones: the kill switch next to the server pill. */
	async function togglePause() {
		try {
			if (paused) {
				await Promise.all(remoteServers.filter((h) => h.paused).map((h) => crew.resumeServer(h.key)));
			} else {
				await Promise.all(remoteServers.map((h) => crew.pauseServer(h.key)));
			}
		} catch (e) {
			toast.error(errText(e));
		}
	}

	/** Run a menu action, then close the menu. */
	function pick(action: () => void) {
		action();
		open = false;
	}
</script>

<!-- Footer: user avatar + crew server pill -->
<div class="dm-footer">
	<button class="footer-user-btn" aria-label={m.crew_workspace_sidebar_footer_user()}>
		<User size={15} />
	</button>
	<!-- A click menu closes on a click outside or Esc, never on mouseleave: the gap between the pill and the
	     popover closed it while the pointer travelled up to it. -->
	<div class="footer-pill-wrap" bind:this={wrap}>
		{#if remoteServers.length === 0}
			<button
				class="footer-pill footer-pill--launch"
				onclick={onhelp}
				aria-label={m.crew_workspace_sidebar_footer_add_a_crew_server()}
			>
				<CrewFlag size={13} />
				<span>{m.crew_workspace_sidebar_footer_add_a_crew_server()}</span>
			</button>
		{:else}
			<button
				class="footer-pill"
				onclick={() => (open = !open)}
				aria-label={remoteServers[0].name}
				aria-expanded={open}
				aria-haspopup="menu"
			>
				<CrewFlag size={13} />
				<span class="server-dot" class:online={crew.serverOk(remoteServers[0].key)} aria-hidden="true"></span>
				<span class="footer-server-name">{remoteServers[0].name}</span>
				{#if paused}<span class="paused-tag">{m.crew_workspace_sidebar_footer_paused()}</span>{/if}
			</button>
			{#if open}
				<div class="footer-popover" role="menu">
					<div class="popover-section-title" aria-hidden="true">
						{m.crew_workspace_integrations_catalog_integrations()}
					</div>
					<button
						class="popover-item popover-item--integration"
						role="menuitem"
						onclick={() => pick(onintegrations)}
						aria-label={m.crew_workspace_sidebar_footer_open_integrations()}
					>
						<Plug2 size={13} aria-hidden="true" />
						<span>{m.crew_workspace_integrations_catalog_integrations()}</span>
						{#if connectedCount > 0}
							<span class="integration-status integration-status--on">
								{m.crew_workspace_integrations_connected_count({ count: connectedCount })}
							</span>
						{:else}
							<span class="integration-status">{m.crew_workspace_sidebar_footer_manage()}</span>
						{/if}
					</button>
					<div class="popover-divider" role="separator" aria-hidden="true"></div>
					<button class="popover-item" role="menuitem" onclick={() => pick(() => void togglePause())}>
						{#if paused}
							<Play size={13} />
							<span>{m.crew_workspace_sidebar_footer_resume_all()}</span>
						{:else}
							<Pause size={13} />
							<span>{m.crew_workspace_sidebar_footer_pause_all()}</span>
						{/if}
					</button>
					<button class="popover-item" role="menuitem" onclick={() => pick(onsettings)}>
						<Settings size={13} />
						<span>{m.crew_workspace_sidebar_footer_crew_server_settings()}</span>
					</button>
					<button class="popover-item" role="menuitem" onclick={() => pick(onhelp)}>
						<CircleHelp size={13} />
						<span>{m.crew_workspace_sidebar_footer_help()}</span>
					</button>
				</div>
			{/if}
		{/if}
	</div>
</div>

<style>
	/* ─── Footer: user + crew server pill ────────────────────────────── */
	.dm-footer {
		flex: none;
		display: flex;
		flex-direction: row;
		align-items: center;
		gap: 8px;
		padding: 8px var(--side-gutter);
		min-height: 48px;
		border-top: 1px solid var(--ca-border, rgba(255, 255, 255, 0.06));
	}

	.footer-user-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 28px;
		height: 28px;
		border-radius: 50%;
		border: none;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-secondary);
		cursor: default;
		flex: none;
		padding: 0;
	}
	.footer-user-btn:hover {
		color: var(--ca-text-primary);
	}
	.footer-pill-wrap {
		flex: 1;
		min-width: 0;
		position: relative;
	}
	.footer-pill {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
		padding: 6px 10px;
		border-radius: 999px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: none;
		color: var(--ca-text-secondary);
		font-size: 12px;
		font-weight: 500;
		cursor: default;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		transition: background 120ms;
	}
	.footer-pill:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.footer-pill--launch {
		background: var(--ca-brand-main);
		color: var(--ca-surface-base);
		height: 40px;
		font-weight: 600;
		border-color: transparent;
	}
	.footer-pill--launch:hover {
		opacity: 0.88;
		color: var(--ca-surface-base);
		background: var(--ca-brand-main);
	}
	.footer-server-name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.paused-tag {
		flex: none;
		margin-left: auto;
		font-size: 10px;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--ca-semantic-warning, #e8a33d);
	}
	.footer-popover {
		position: absolute;
		bottom: calc(100% + 6px);
		left: 0;
		/* As wide as the pill, and wider for a longer label (Portuguese runs 20-30% longer): never a wrapped menu row. */
		min-width: 100%;
		width: max-content;
		max-width: min(320px, calc(100vw - 24px));
		background: var(--ca-surface-overlay, var(--ca-surface-base));
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 10px;
		box-shadow: 0 4px 20px rgba(0, 0, 0, 0.22);
		padding: 4px;
		z-index: 100;
	}
	.popover-item {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		padding: 7px 10px;
		border: none;
		background: none;
		border-radius: 7px;
		font-size: 12.5px;
		color: var(--ca-text-primary);
		cursor: default;
		text-align: left;
	}
	.popover-item:hover {
		background: var(--ca-vibrancy-fill);
	}

	.popover-section-title {
		font-size: 10px;
		font-weight: 600;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--ca-text-disabled);
		padding: 6px 10px 2px;
	}
	.popover-divider {
		height: 0.5px;
		background: var(--ca-outline-subtle);
		margin: 4px 0;
	}
	.popover-item--integration {
		display: flex;
		align-items: center;
		gap: 7px;
	}
	.integration-status {
		margin-left: auto;
		padding-left: 8px;
		white-space: nowrap;
		font-size: 11px;
		color: var(--ca-text-disabled);
	}
	.integration-status--on {
		color: var(--ca-semantic-success, #2f9e44);
	}
</style>
