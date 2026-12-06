<script lang="ts">
	import { Copy, ExternalLink, Globe } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";

	/** A service's address as selectable text, with copy, open in Atlas's browser and open in the system browser. */
	let { url, onopen, oncopy }: { url: string; onopen: (external: boolean) => void; oncopy: () => void } =
		$props();
</script>

<div class="url">
	<!-- Selecting the text with a double click must not open the logs (the card's own double click). -->
	<span class="text mono" title={url} ondblclick={(e) => e.stopPropagation()} role="presentation">{url}</span>
	<button
		class="b"
		aria-label={m.panel_service_url_open_atlas({ url })}
		title={m.panel_service_url_open_atlas({ url })}
		onclick={(e) => {
			e.stopPropagation();
			onopen(false);
		}}
	>
		<Globe size={12} />
	</button>
	<button
		class="b"
		aria-label={m.panel_service_url_open_system({ url })}
		title={m.panel_service_url_open_system({ url })}
		onclick={(e) => {
			e.stopPropagation();
			onopen(true);
		}}
	>
		<ExternalLink size={12} />
	</button>
	<button
		class="b"
		aria-label={m.panel_card_head_copy_url({ url })}
		title={m.panel_card_head_copy_url({ url })}
		onclick={(e) => {
			e.stopPropagation();
			oncopy();
		}}
	>
		<Copy size={12} />
	</button>
</div>

<style>
	.url {
		display: flex;
		align-items: center;
		gap: 2px;
		min-width: 0;
		font-size: 11.5px;
	}
	.text {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--ca-text-primary);
		user-select: text;
		cursor: text;
	}
	.b {
		flex: none;
		display: grid;
		place-items: center;
		width: 22px;
		height: 22px;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		transition: background 120ms ease-out;
	}
	.b:hover {
		background: color-mix(in oklab, var(--space-accent, var(--ca-brand-main)) 14%, transparent);
		color: var(--ca-text-primary);
	}
	.b:focus-visible {
		outline: 2px solid var(--atlas-focus-ring, var(--ca-action-focus));
		outline-offset: -2px;
	}
</style>
