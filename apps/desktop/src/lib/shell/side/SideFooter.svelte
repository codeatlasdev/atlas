<script lang="ts">
	/**
	 * The foot of the sidebar: what the workspace puts there, then one line with the place it gives and, at its end, the
	 * gear that opens the app's Settings window (in the Crew, on its Crew page).
	 */
	import { Settings } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import Tip from "#lib/components/Tip.svelte";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import "./side.css";
	import { m } from "#lib/i18n/m.ts";

	let { children, place }: { children?: Snippet; place?: Snippet } = $props();
</script>

<footer>
	{@render children?.()}
	<div class="line">
		{@render place?.()}
		<Tip label={m.sidebar_footer_settings()} command="zed::OpenSettings" side="top">
			{#snippet child(props)}
				<button
					{...props}
					class="side-row settings"
					data-side="settings"
					aria-label={m.sidebar_footer_settings()}
					onclick={() => updates.show(ws.view === "crew" ? "crew" : undefined)}
				>
					<Settings size={14} />
				</button>
			{/snippet}
		</Tip>
	</div>
</footer>

<style>
	footer {
		flex: none;
		display: flex;
		flex-direction: column;
		gap: 6px;
		padding: 8px 10px 10px;
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
	.line {
		display: flex;
		align-items: center;
		gap: 2px;
	}
	/* The place's name in full, also in a longer language ("Computadores e servidores"). */
	.line :global(.place) {
		gap: 7px;
		padding: 0 4px 0 6px;
	}
	.settings {
		display: grid;
		flex: none;
		place-items: center;
		width: 26px;
		height: 28px;
		margin-left: auto;
		padding: 0;
		border: 0;
		background: none;
		color: var(--ca-text-secondary);
	}
	.settings:hover {
		color: var(--ca-text-primary);
	}
</style>
