<!-- How full the model's context is; red from 90%. -->
<script lang="ts">
	import { formatNumber } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";

	let { used, max }: { used: number; max: number } = $props();
	const share = $derived(max > 0 ? Math.min(1, used / max) : 0);
	const percent = $derived(Math.round(share * 100));
	const title = $derived(
		`${m.chat_context({ percent })} · ${m.chat_context_tokens({ used: formatNumber(used), max: formatNumber(max) })}`,
	);
</script>

<span class="ring" role="img" aria-label={title} {title} class:full={share >= 0.9}>
	<svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
		<circle cx="8" cy="8" r="6" />
		<circle class="used" cx="8" cy="8" r="6" pathLength="100" stroke-dasharray="{share * 100} 100" />
	</svg>
</span>

<style>
	.ring {
		display: grid;
		place-items: center;
		width: 24px;
		height: 24px;
	}
	circle {
		fill: none;
		/* The whole ring is seen on every theme, else a little use reads as a stray dot. */
		stroke: color-mix(in oklab, var(--ca-text-secondary) 38%, transparent);
		stroke-width: 2;
	}
	.used {
		stroke: var(--ca-text-primary);
		transform: rotate(-90deg);
		transform-origin: center;
	}
	.full .used {
		stroke: var(--ca-semantic-error);
	}
</style>
