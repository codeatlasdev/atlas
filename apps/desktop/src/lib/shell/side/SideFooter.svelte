<script lang="ts">
	/**
	 * The foot of both sidebars: what the workspace puts there, then "Settings" at the bottom left, which opens the app's
	 * Settings window (in the Crew, on its Crew page).
	 */
	import { Settings } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import Tip from "#lib/components/Tip.svelte";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import "./side.css";
	import { m } from "#lib/i18n/m.ts";

	let { children }: { children?: Snippet } = $props();
</script>

<footer>
	{@render children?.()}
	<Tip label={m.sidebar_footer_settings()} command="zed::OpenSettings" side="top">
		{#snippet child(props)}
			<button
				{...props}
				class="side-row settings"
				data-side="settings"
				onclick={() => updates.show(ws.appMode === "crew" ? "crew" : undefined)}
			>
				<Settings size={14} />
				<span>{m.sidebar_footer_settings()}</span>
			</button>
		{/snippet}
	</Tip>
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
	.settings {
		align-self: flex-start;
		display: flex;
		align-items: center;
		gap: 9px;
		height: 30px;
		padding: 0 8px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 13px;
		font-weight: 500;
		color: var(--ca-text-secondary);
	}
	.settings:hover {
		color: var(--ca-text-primary);
	}
</style>
