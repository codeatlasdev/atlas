<script lang="ts">
	/**
	 * Settings dialog: section nav on the left, the selected page (or search results) on the right. What exists,
	 * its titles and its tabs all come from the registry (`lib/settings/registry.ts`); this file only lays it out.
	 */
	import { Dialog, IconButton, Tabs, TabsContent, TabsList, TabsTrigger } from "@codeatlasdev/ui";
	import { X } from "@lucide/svelte";
	import {
		SECTIONS,
		SECTION_TABS,
		searchSettings,
		withServers,
		type SettingEntry,
		type SettingsTab,
	} from "#lib/settings/index.ts";
	import PageGate from "#lib/settings/PageGate.svelte";
	import PageHead from "#lib/settings/PageHead.svelte";
	import { revealSetting } from "#lib/settings/reveal.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { updates as u } from "#lib/stores/updates.svelte.ts";
	import { PAGE_COMPONENTS, type PageKey } from "./settings/pageComponents.ts";
	import SearchResults from "./settings/SearchResults.svelte";
	import SettingsNav from "./settings/SettingsNav.svelte";
	import { m } from "#lib/i18n/m.ts";

	// A crew server's settings are a page of the Crew workspace, once per server: with several the hit is listed per server.
	const crewServers = $derived(
		crew.servers.filter((h) => h.key !== "").map((h) => ({ key: h.key, name: crewServerLabel(h.name) })),
	);
	let results = $derived(withServers(searchSettings(u.query), crewServers));
	let searching = $derived(u.query.trim() !== "");
	let paneEl: HTMLDivElement | undefined = $state();

	let section = $derived(SECTIONS.find((s) => s.id === u.section)!);
	let tabs = $derived(SECTION_TABS[u.section]);
	/** A tab id that does not belong to the open section (left over from another) reads as its first tab. */
	let tab = $derived(tabs?.find((t) => t.id === u.tab) ?? tabs?.[0]);
	let Page = $derived(PAGE_COMPONENTS[(tab ? `${u.section}/${tab.id}` : u.section) as PageKey]);

	// The pane is one scroller for every page: another one starts at its top, not where the last was left.
	$effect(() => {
		void [section, tab?.id, searching];
		if (paneEl) paneEl.scrollTop = 0;
	});

	/** Scroll to the row a deep link or a search result names, and flash it once its page is shown. */
	$effect(() => {
		const id = u.open && !searching ? u.reveal : null;
		if (!id) return;
		void revealSetting(
			() => paneEl,
			id,
			() => u.reveal === id,
		).then(() => {
			if (u.reveal === id) u.reveal = null;
		});
	});
</script>

<Dialog bind:open={u.open} size="xl" chromeless title={m.settings_general_settings()} class="settings-dialog">
	<div class="wrap" data-ground>
		<SettingsNav {searching} />

		<div class="pane" bind:this={paneEl}>
			<div class="close">
				<IconButton
					variant="ghost"
					size="sm"
					aria-label={m.settings_general_close_settings()}
					onclick={() => (u.open = false)}
				>
					<X size={15} />
				</IconButton>
			</div>
			<div class="page">
				{#if searching}
					<SearchResults
						{results}
						query={u.query}
						onpick={(e: SettingEntry) =>
							e.section === "crew-server"
								? u.openCrewServer({ hostKey: e.server?.key, section: e.tab, item: e.id })
								: u.select({ ...e, item: e.id })}
					/>
				{:else}
					<PageHead title={section.label} description={section.description} />
					{#if tabs}
						<Tabs bind:value={u.tab as SettingsTab}>
							<TabsList>
								{#each tabs as t (t.id)}
									<TabsTrigger value={t.id}>{t.label}</TabsTrigger>
								{/each}
							</TabsList>
						</Tabs>
						<p class="tabdesc">{tab?.description}</p>
					{/if}
					{#key `${u.section}/${tab?.id ?? ""}`}
						<PageGate page={Page} />
					{/key}
				{/if}
			</div>
		</div>
	</div>
</Dialog>

<style>
	/* Two panes fill the dialog edge to edge: ~1100 x 780, never larger than the window. */
	:global(.ca-dialog.settings-dialog) {
		/* The size prop sets --dialog-max-w inline (820px for xl), so the property itself is overridden. */
		width: min(1100px, 90vw);
		max-width: min(1100px, 90vw);
		height: min(780px, 88vh);
		max-height: 88vh;
	}
	:global(.settings-dialog .ca-dialog__body) {
		flex: 1 1 auto;
		padding: 0 !important;
		overflow: hidden;
	}
	.wrap {
		position: relative;
		display: grid;
		grid-template-columns: 232px minmax(0, 1fr);
		height: 100%;
		min-height: 0;
	}
	.pane {
		position: relative;
		min-height: 0;
		overflow-y: auto;
		padding: 28px 36px 36px;
	}
	.close {
		position: sticky;
		top: 0;
		z-index: 1;
		height: 0;
		display: flex;
		justify-content: flex-end;
		margin: -12px -20px 0 0;
	}
	/* One reading column: rows keep a comfortable measure on a wide dialog. */
	.page {
		max-width: 780px;
		margin: 0 auto;
		display: flex;
		flex-direction: column;
		gap: 22px;
	}
	/* A scrolling column: children keep their content height (alerts and groups were squeezed). */
	.page > :global(*) {
		flex-shrink: 0;
	}
	.tabdesc {
		margin: -10px 0 0;
		max-width: 72ch;
		font-size: 12.5px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
</style>
