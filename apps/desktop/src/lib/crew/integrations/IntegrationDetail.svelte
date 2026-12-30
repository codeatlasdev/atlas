<script lang="ts">
	/** IntegrationDetail — one integration's page: header, description and, for GitHub, what each server can do with it. */
	import { ArrowLeft, ExternalLink } from "@lucide/svelte";
	import BrandIcon from "#lib/crew/BrandIcon.svelte";
	import CloseButton from "#lib/crew/integrations/CloseButton.svelte";
	import GithubAccounts from "#lib/crew/integrations/GithubAccounts.svelte";
	import type { Integration } from "#lib/crew/integrations.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		integration,
		onback,
		onclose,
	}: { integration: Integration; onback: () => void; onclose: () => void } = $props();
</script>

<div class="detail-head">
	<button
		class="back-btn"
		onclick={onback}
		aria-label={m.crew_workspace_integration_detail_back_to_integrations()}
	>
		<ArrowLeft size={15} />
		<span>{m.crew_workspace_integrations_catalog_integrations()}</span>
	</button>
	<CloseButton {onclose} />
</div>

<div class="detail-header">
	<div class="detail-icon-wrap" aria-hidden="true">
		<BrandIcon id={integration.id} size={48} />
	</div>
	<div class="detail-meta">
		<h2 class="detail-name">{integration.name}</h2>
		{#if integration.sourceUrl}
			<a
				class="detail-source"
				href={integration.sourceUrl}
				target="_blank"
				rel="noreferrer"
				aria-label={m.crew_workspace_integration_detail_view_source_for_name({ name: integration.name })}
			>
				{m.crew_workspace_integration_detail_view_source()}
				<ExternalLink size={11} aria-hidden="true" />
			</a>
		{/if}
	</div>
	<div class="detail-actions"></div>
</div>

<p class="detail-description">{integration.description}</p>

{#if integration.id === "github"}
	<GithubAccounts {onclose} />
{/if}

<style>
	/* ─── Detail head ────────────────────────────────────────────── */
	.detail-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 16px 20px 0;
		flex: none;
	}

	.back-btn {
		display: flex;
		align-items: center;
		gap: 5px;
		border: none;
		background: none;
		color: var(--ca-brand-main);
		font-size: 13px;
		cursor: default;
		padding: 4px 6px;
		border-radius: 6px;
		transition: background 120ms;
	}
	.back-btn:hover {
		background: var(--ca-vibrancy-fill);
	}

	/* ─── Detail header ──────────────────────────────────────────── */
	.detail-header {
		display: flex;
		align-items: center;
		gap: 14px;
		padding: 16px 20px 0;
		flex: none;
	}

	.detail-icon-wrap {
		width: 48px;
		height: 48px;
		border-radius: 12px;
		overflow: hidden;
		flex: none;
		display: flex;
		align-items: center;
		justify-content: center;
	}

	.detail-meta {
		flex: 1;
		min-width: 0;
	}

	.detail-name {
		font-size: 20px;
		font-weight: 700;
		color: var(--ca-text-primary);
		margin: 0 0 2px;
	}

	.detail-source {
		display: inline-flex;
		align-items: center;
		gap: 3px;
		font-size: 12px;
		color: var(--ca-brand-main);
		text-decoration: none;
	}
	.detail-source:hover {
		text-decoration: underline;
	}

	.detail-actions {
		flex: none;
	}

	.detail-description {
		padding: 10px 20px 0;
		margin: 0;
		font-size: 13.5px;
		color: var(--ca-text-secondary);
		line-height: 1.5;
	}
</style>
