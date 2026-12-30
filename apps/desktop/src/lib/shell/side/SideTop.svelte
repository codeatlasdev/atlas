<script lang="ts">
	/**
	 * The top of both sidebars, in one order: the title band (window drag region, the macOS traffic lights in its left
	 * end), the switch between the two workspaces, and the field that filters the list below, with the jump key beside it.
	 */
	import { Kbd } from "@codeatlasdev/ui";
	import { CodeXml, Search } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import SearchField from "#lib/components/SearchField.svelte";
	import Tip from "#lib/components/Tip.svelte";
	import CrewFlag from "#lib/crew/CrewFlag.svelte";
	import { liveShortcut } from "#lib/keymap.svelte.ts";
	import { crewWaiting } from "#lib/stores/crewWaiting.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import "./side.css";

	let {
		filter = $bindable(""),
		placeholder,
		jumpLabel,
		onjump,
		actions,
	}: {
		filter?: string;
		placeholder: string;
		jumpLabel: string;
		onjump: () => void;
		/** Buttons at the right end of the title band. */
		actions?: Snippet;
	} = $props();

	const WORKSPACES = [
		{ mode: "ide", label: () => m.shell_chrome_space_dots_projects() },
		{ mode: "crew", label: () => m.shell_chrome_side_crew() },
	] as const;
	const jumpKey = $derived(liveShortcut("atlas::Jump"));
</script>

<div class="band" class:bare={!actions} data-tauri-drag-region>{@render actions?.()}</div>
<div
	class="switch"
	data-side="switch"
	role="group"
	aria-label={m.shell_chrome_workspace_rail_workspace_switcher()}
>
	{#each WORKSPACES as w (w.mode)}
		<Tip label={w.label()} command="atlas::ToggleCrewWorkspace" side="bottom">
			{#snippet child(props)}
				<button
					{...props}
					class="seg"
					aria-current={ws.appMode === w.mode ? "page" : undefined}
					onclick={() => (ws.appMode = w.mode)}
				>
					{#if w.mode === "ide"}<CodeXml size={14} />{:else}<CrewFlag size={14} />{/if}
					<span>{w.label()}</span>
					<!-- What waits in the other workspace; the crew's own sidebar counts it on "Needs you". -->
					{#if w.mode === "crew" && ws.appMode !== "crew" && crewWaiting.count}
						<span
							class="side-count"
							data-waiting
							role="img"
							aria-label={m.shell_chrome_workspace_rail_crewmates_need_you({ count: crewWaiting.count })}
						>
							{crewWaiting.count}
						</span>
					{/if}
				</button>
			{/snippet}
		</Tip>
	{/each}
</div>
<div class="find" data-side="search">
	<SearchField
		clearable
		label={m.sidebar_clear_filter()}
		{placeholder}
		bind:value={filter}
		onkeydown={(e) => e.key === "Escape" && ((filter = ""), e.currentTarget.blur())}
	/>
	<Tip label={jumpLabel} command="atlas::Jump" side="bottom">
		{#snippet child(props)}
			<button {...props} class="jump" data-tour="palette" aria-label={jumpLabel} onclick={onjump}>
				{#if jumpKey}<Kbd>{jumpKey}</Kbd>{:else}<Search size={14} />{/if}
			</button>
		{/snippet}
	</Tip>
</div>

<style>
	.band {
		height: calc(var(--title-pad) + var(--title-row));
		box-sizing: border-box;
		padding: var(--title-pad) 10px 0;
		flex: none;
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 4px;
	}
	/* Windows and Linux: the page's own title row above, no traffic lights to clear. */
	:global(html.opaque-window) .band {
		height: 36px;
		padding-top: 0;
	}
	:global(html.opaque-window) .band.bare {
		height: 10px;
	}
	.switch {
		flex: none;
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 2px;
		margin: 0 10px 8px;
		padding: 2px;
		border-radius: 9px;
		background: color-mix(in oklab, var(--ca-text-primary) 6%, transparent);
	}
	.seg {
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 6px;
		min-width: 0;
		height: 26px;
		border: 0;
		border-radius: 7px;
		background: none;
		font: inherit;
		font-size: 12px;
		font-weight: 550;
		color: var(--ca-text-secondary);
	}
	.seg:hover {
		color: var(--ca-text-primary);
	}
	.seg[aria-current] {
		background: var(--ca-surface-raised);
		color: var(--ca-text-primary);
		box-shadow:
			var(--ca-shadow-xs),
			0 0 0 0.5px var(--ca-outline-subtle);
	}
	.seg:focus-visible {
		outline: 2px solid var(--atlas-focus-ring, var(--ca-action-focus));
	}
	.seg .side-count {
		margin-left: 0;
	}
	.find {
		flex: none;
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 0 10px 8px;
	}
	.jump {
		display: inline-flex;
		border: 0;
		background: none;
		padding: 0;
		color: var(--ca-text-secondary);
	}
	/* The keycap is a label of this button: trim its line box to the caps and give the leading back on both sides, as the
	   kit does for its own controls (base.css), and keep its edges equal. Else the label rides above or below the middle
	   by a font-dependent half pixel, which the kit's optical-center audit reports. */
	.jump :global(.ca-kbd) {
		border-bottom-width: var(--ca-border-width);
	}
	@supports (text-box: trim-both cap alphabetic) {
		.jump :global(.ca-kbd) {
			text-box: trim-both cap alphabetic;
			padding-block: 4px;
		}
	}
</style>
