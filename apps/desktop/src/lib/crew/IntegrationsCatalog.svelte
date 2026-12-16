<script lang="ts">
	/**
	 * IntegrationsCatalog — full-catalog modal modelled on the Grok Crewmate integrations screen.
	 *
	 * Two views:
	 *   catalog  — searchable grid of all integrations with category chips (this file).
	 *   detail   — per-integration page (integrations/IntegrationDetail.svelte).
	 *
	 * Only GitHub is a real integration today; every other entry shows "Coming soon".
	 */
	import { untrack } from "svelte";
	import { Dialog } from "@codeatlasdev/ui";
	import BrandIcon from "#lib/crew/BrandIcon.svelte";
	import CloseButton from "#lib/crew/integrations/CloseButton.svelte";
	import IntegrationDetail from "#lib/crew/integrations/IntegrationDetail.svelte";
	import { Check, ChevronRight } from "@lucide/svelte";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import {
		CATALOG,
		CATEGORIES,
		categoryLabel,
		filterCatalog,
		connectedIntegrationIds,
		canConnect,
		type Integration,
		type CatalogCategory,
	} from "./integrations.ts";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		open?: boolean;
		detail?: string | null;
		/** The catalog was closed (it loads lazily, so the owner holds the state). */
		onclose: () => void;
		/** The shown page changed: an integration's id, or null for the catalog list. */
		ondetail: (id: string | null) => void;
	}

	let { open = false, detail = null, onclose, ondetail }: Props = $props();

	let query = $state("");
	let activeCategory = $state<CatalogCategory>("All");

	const currentIntegration = $derived(detail ? (CATALOG.find((i) => i.id === detail) ?? null) : null);
	const connectedIds = $derived(connectedIntegrationIds(githubCrew.connected));
	const connectedCount = $derived(connectedIds.size);
	const filtered = $derived(filterCatalog(CATALOG, query, activeCategory));

	// The connected count and the "Connect"/"Manage" pills come from what each crew server says about GitHub.
	$effect(() => {
		if (!open) return;
		const keys = crew.servers.filter((h) => h.key.startsWith("ssh:")).map((h) => h.key);
		untrack(() => void githubCrew.loadServers(keys));
	});

	// In default (All, no query) mode: recommended section = GitHub first, rest by category.
	const isDefaultView = $derived(activeCategory === "All" && !query.trim());
	const recommended = $derived(isDefaultView ? filtered.filter((i) => i.id === "github") : []);
	const rest = $derived(isDefaultView ? filtered.filter((i) => i.id !== "github") : filtered);
	// What cannot be connected yet is listed once, below everything that can, never between the real ones.
	const soon = $derived(rest.filter((i) => !canConnect(i)));

	const byCategory = $derived.by(() => {
		const map = new Map<string, Integration[]>();
		for (const i of rest) {
			if (!canConnect(i)) continue;
			const existing = map.get(i.category) ?? [];
			existing.push(i);
			map.set(i.category, existing);
		}
		return [...map.entries()];
	});

	// Connected app icons for the chip (only GitHub for now)
	const connectedIntegrations = $derived(CATALOG.filter((i) => connectedIds.has(i.id)));

	function close() {
		onclose();
		query = "";
		activeCategory = "All";
		// Stop all active crew server login flows.
		for (const hostKey of githubCrew.flows.keys()) {
			githubCrew.stopPolling(hostKey);
		}
	}

	function openDetail(id: string) {
		if (!canConnect(CATALOG.find((i) => i.id === id)!)) return;
		ondetail(id);
		query = "";
		activeCategory = "All";
	}

	function backToCatalog() {
		ondetail(null);
		for (const hostKey of githubCrew.flows.keys()) {
			githubCrew.stopPolling(hostKey);
		}
	}
</script>

<Dialog
	{open}
	onOpenChange={(o) => {
		if (!o) close();
	}}
	title={m.crew_workspace_integrations_catalog_integrations()}
	chromeless
	size="xl"
>
	<div class="catalog-shell">
		{#if !detail}
			<!-- ─── Catalog view ──────────────────────────────────────────── -->
			<div class="catalog-head">
				<h2 class="catalog-title">{m.crew_workspace_integrations_catalog_integrations()}</h2>
				<CloseButton onclose={close} />
			</div>

			{#if connectedCount > 0}
				<button
					class="connected-chip"
					onclick={() => openDetail(connectedIntegrations[0].id)}
					aria-label={m.crew_workspace_integrations_catalog_manage({ name: connectedIntegrations[0].name })}
				>
					{#each connectedIntegrations as integ (integ.id)}
						<span class="connected-chip-icon" aria-hidden="true">
							{@render integIcon(integ.id, 14)}
						</span>
					{/each}
					<span>{m.crew_workspace_integrations_connected_count({ count: connectedCount })}</span>
					<ChevronRight size={11} aria-hidden="true" />
				</button>
			{/if}

			<div class="search-row">
				<label class="search-label">
					<svg
						class="search-icon"
						viewBox="0 0 16 16"
						aria-hidden="true"
						fill="none"
						stroke="currentColor"
						stroke-width="1.5"
					>
						<circle cx="6.5" cy="6.5" r="4" />
						<path d="M11 11l2.5 2.5" stroke-linecap="round" />
					</svg>
					<input
						class="search-input"
						type="search"
						placeholder={m.crew_workspace_integrations_catalog_search_integrations()}
						bind:value={query}
						aria-label={m.crew_workspace_integrations_catalog_search_integrations()}
					/>
				</label>
			</div>

			<div
				class="category-chips"
				role="group"
				aria-label={m.crew_workspace_integrations_catalog_filter_by_category()}
			>
				{#each CATEGORIES as cat (cat)}
					<button
						class="category-chip"
						class:active={activeCategory === cat}
						onclick={() => (activeCategory = cat)}
						aria-pressed={activeCategory === cat}
					>
						{categoryLabel(cat)}
					</button>
				{/each}
			</div>

			<div class="catalog-body">
				{#if recommended.length > 0}
					<section
						class="catalog-section"
						aria-label={m.crew_workspace_integrations_catalog_recommended_for_you()}
					>
						<div class="section-head">
							<span class="section-label">{m.crew_workspace_integrations_catalog_recommended_for_you()}</span>
						</div>
						<div class="items-grid">
							{#each recommended as integ (integ.id)}
								{@render integRow(integ)}
							{/each}
						</div>
					</section>
				{/if}

				{#if byCategory.length > 0}
					{#each byCategory as [category, items] (category)}
						{@const label = categoryLabel(category as CatalogCategory)}
						<section class="catalog-section" aria-label={label}>
							<div class="section-head">
								<span class="section-label">{label}</span>
							</div>
							<div class="items-grid">
								{#each items as integ (integ.id)}
									{@render integRow(integ)}
								{/each}
							</div>
						</section>
					{/each}
				{/if}

				{#if soon.length > 0}
					<section class="catalog-section" aria-label={m.crew_workspace_integrations_catalog_coming_soon()}>
						<div class="section-head">
							<span class="section-label">{m.crew_workspace_integrations_catalog_coming_soon()}</span>
						</div>
						<div class="items-grid">
							{#each soon as integ (integ.id)}
								{@render integRow(integ)}
							{/each}
						</div>
					</section>
				{/if}

				{#if filtered.length === 0}
					<p class="empty-state">{m.crew_workspace_integrations_catalog_empty()}</p>
				{/if}
			</div>
		{:else if currentIntegration}
			<IntegrationDetail integration={currentIntegration} onback={backToCatalog} onclose={close} />
		{/if}
	</div>
</Dialog>

<!-- ─── Snippets ─────────────────────────────────────────────────────────────── -->

{#snippet integRow(integ: Integration)}
	{@const connected = connectedIds.has(integ.id)}
	{@const real = canConnect(integ)}
	<div class="integ-row">
		<div class="integ-row-icon" aria-hidden="true">
			{@render integIcon(integ.id, 36)}
		</div>
		<div class="integ-row-body">
			<span class="integ-row-name">{integ.name}</span>
		</div>
		{#if real}
			<button
				class="integ-pill"
				class:integ-pill--connected={connected}
				onclick={() => openDetail(integ.id)}
				aria-label={connected
					? m.crew_workspace_integrations_catalog_manage({ name: integ.name })
					: m.crew_workspace_integrations_catalog_connect({ name: integ.name })}
			>
				{#if connected}
					<Check size={11} aria-hidden="true" />
					{m.crew_workspace_integrations_catalog_connected()}
				{:else}
					{m.crew_chat_task_action_card_connect()}
					<ChevronRight size={11} aria-hidden="true" />
				{/if}
			</button>
		{:else}
			<span
				class="integ-pill integ-pill--soon"
				aria-label={m.crew_workspace_integrations_catalog_coming_soon()}
			>
				{m.crew_workspace_integrations_catalog_coming_soon()}
			</span>
		{/if}
	</div>
{/snippet}

{#snippet integIcon(id: string, size: number)}
	<BrandIcon {id} {size} />
{/snippet}

<style>
	/* ─── Shell ──────────────────────────────────────────────────── */
	.catalog-shell {
		display: flex;
		flex-direction: column;
		width: 100%;
		min-height: 520px;
		max-height: min(680px, 88svh);
		overflow: hidden;
		background: var(--ca-surface-base);
		border-radius: 14px;
	}

	/* ─── Catalog head ───────────────────────────────────────────── */
	.catalog-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 20px 20px 0;
		flex: none;
	}

	.catalog-title {
		font-size: 17px;
		font-weight: 700;
		color: var(--ca-text-primary);
		margin: 0;
	}

	/* ─── Connected chip ─────────────────────────────────────────── */
	.connected-chip {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		margin: 10px 20px 0;
		padding: 3px 8px 3px 6px;
		border-radius: 999px;
		border: 0.5px solid var(--ca-outline-subtle);
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		background: color-mix(in oklab, var(--ca-semantic-success) 8%, transparent);
		align-self: flex-start;
		cursor: pointer;
		font: inherit;
		font-size: 11.5px;
	}
	.connected-chip:hover {
		color: var(--ca-text-primary);
	}
	.connected-chip:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.connected-chip-icon {
		display: flex;
		align-items: center;
	}

	/* ─── Search ─────────────────────────────────────────────────── */
	.search-row {
		padding: 12px 20px 0;
		flex: none;
	}

	.search-label {
		display: flex;
		align-items: center;
		gap: 8px;
		height: 34px;
		border-radius: 8px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: color-mix(in oklab, var(--ca-outline-subtle) 40%, transparent);
		padding: 0 12px;
		cursor: text;
	}
	.search-label:focus-within {
		border-color: var(--ca-brand-main);
		background: color-mix(in oklab, var(--ca-outline-subtle) 20%, transparent);
	}

	.search-icon {
		width: 14px;
		height: 14px;
		color: var(--ca-text-disabled);
		flex: none;
	}

	.search-input {
		flex: 1;
		border: none;
		background: transparent;
		color: var(--ca-text-primary);
		font-size: 13px;
		outline: none;
		min-width: 0;
	}
	.search-input::placeholder {
		color: var(--ca-text-disabled);
	}
	/* Reset browser default search input styling */
	.search-input::-webkit-search-decoration,
	.search-input::-webkit-search-cancel-button {
		display: none;
	}

	/* ─── Category chips ─────────────────────────────────────────── */
	.category-chips {
		display: flex;
		flex-wrap: wrap; /* a longer language wraps to a second row; a hidden scroll cut the last chip off */
		gap: 6px;
		padding: 12px 20px;
		flex: none;
	}

	.category-chip {
		flex: none;
		padding: 4px 12px;
		border-radius: 999px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: transparent;
		color: var(--ca-text-secondary);
		font-size: 12.5px;
		cursor: default;
		white-space: nowrap;
		transition:
			background 120ms,
			color 120ms;
	}
	.category-chip:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.category-chip.active {
		background: var(--ca-brand-main);
		color: var(--ca-text-on-brand);
		border-color: transparent;
	}

	/* ─── Catalog body ───────────────────────────────────────────── */
	.catalog-body {
		flex: 1;
		overflow-y: auto;
		padding: 0 20px 20px;
	}

	.catalog-section {
		margin-bottom: 20px;
	}

	.section-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		margin-bottom: 8px;
	}

	.section-label {
		font-size: 11px;
		font-weight: 600;
		letter-spacing: 0.06em;
		text-transform: uppercase;
		color: var(--ca-text-disabled);
	}

	/* Two-column grid on wide modal */
	.items-grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
		gap: 2px;
	}

	/* ─── Integration row ────────────────────────────────────────── */
	.integ-row {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 8px 10px;
		border-radius: 8px;
		transition: background 100ms;
	}
	.integ-row:hover {
		background: var(--ca-vibrancy-fill);
	}

	.integ-row-icon {
		width: 36px;
		height: 36px;
		border-radius: 8px;
		overflow: hidden;
		flex: none;
		display: flex;
		align-items: center;
		justify-content: center;
	}

	.integ-row-body {
		flex: 1;
		min-width: 0;
	}

	.integ-row-name {
		font-size: 13px;
		font-weight: 500;
		color: var(--ca-text-primary);
	}

	/* ─── Integration pills ──────────────────────────────────────── */
	.integ-pill {
		flex: none;
		display: inline-flex;
		align-items: center;
		gap: 4px;
		padding: 4px 10px;
		border-radius: 999px;
		font-size: 11.5px;
		font-weight: 500;
		border: 0.5px solid var(--ca-outline-subtle);
		background: transparent;
		color: var(--ca-text-secondary);
		cursor: default;
		white-space: nowrap;
	}
	button.integ-pill:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.integ-pill--connected {
		border-color: transparent;
		background: color-mix(in oklab, var(--ca-semantic-success) 12%, transparent);
		color: var(--ca-semantic-success);
	}
	button.integ-pill--connected:hover {
		background: color-mix(in oklab, var(--ca-semantic-success) 20%, transparent);
		color: var(--ca-semantic-success);
	}
	.integ-pill--soon {
		opacity: 0.55;
		cursor: default;
	}

	/* ─── Empty state ────────────────────────────────────────────── */
	.empty-state {
		color: var(--ca-text-secondary);
		font-size: 13px;
		text-align: center;
		padding: 40px 0;
		margin: 0;
	}
</style>
