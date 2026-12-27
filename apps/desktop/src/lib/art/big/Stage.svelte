<!--
  The water every whole-screen scene is set on (docs/desktop-art.md): sky, far land, three planes of sea and one light.
  Every colour is mixed from theme tokens, so imported editor themes work. It arrives once, then stands still.
-->
<script lang="ts">
	import type { Snippet } from "svelte";

	let {
		light,
		children,
	}: {
		/** Where the one light of the scene is. */
		light: { x: number; y: number; r: number };
		children: Snippet;
	} = $props();
	const id = $props.id();
</script>

<svg viewBox="0 0 340 230" aria-hidden="true" focusable="false">
	<defs>
		<clipPath id="{id}-clip"><rect width="340" height="230" rx="22" /></clipPath>
		<linearGradient id="{id}-sky" x1="0" y1="0" x2="0" y2="1">
			<stop offset="0" class="sky-top" />
			<stop offset="0.75" class="sky-low" />
		</linearGradient>
		<radialGradient id="{id}-light">
			<stop offset="0" class="glow" stop-opacity="0.75" />
			<stop offset="1" class="glow" stop-opacity="0" />
		</radialGradient>
	</defs>
	<g clip-path="url(#{id}-clip)">
		<rect width="340" height="230" fill="url(#{id}-sky)" />
		<path class="star" d="M36 34h.1M74 18h.1M128 40h.1M196 22h.1M262 44h.1M304 20h.1M230 64h.1M56 70h.1" />
		<path
			class="land"
			d="M0 132c22-4 34-22 62-20s34 16 62 15 34-9 52-7 26 10 60 8 42-22 68-20 24 12 36 14v20H0z"
		/>
		<path class="sea far" d="M0 134h340v96H0z" />
		<path class="sea mid" d="M0 162q21-7 42 0t43 0 42 0 43 0 42 0 43 0 42 0 43 0v68H0z" />
		<circle cx={light.x} cy={light.y} r={light.r} fill="url(#{id}-light)" />
		<g class="arrive">{@render children()}</g>
		<path class="sea near" d="M-20 204q21-9 42 0t43 0 42 0 43 0 42 0 43 0 42 0 43 0 42 0v30H-20z" />
		<path class="foam" d="M18 214q9-4 18 0t18 0M250 220q9-4 18 0t18 0M128 224q9-4 18 0" />
	</g>
</svg>

<style>
	svg {
		display: block;
		width: 100%;
	}
	.sky-top {
		stop-color: color-mix(in oklab, var(--ca-semantic-info) 30%, var(--ca-surface-base));
	}
	.sky-low {
		stop-color: color-mix(in oklab, var(--ca-brand-main) 16%, var(--ca-surface-base));
	}
	.glow {
		stop-color: color-mix(in oklab, var(--ca-semantic-warning) 50%, #ffd873);
	}
	.star {
		stroke: color-mix(in oklab, var(--ca-text-primary) 55%, transparent);
		stroke-width: 2;
		stroke-linecap: round;
	}
	.land {
		fill: color-mix(in oklab, var(--ca-semantic-info) 26%, var(--ca-surface-raised));
	}
	.far {
		fill: color-mix(in oklab, var(--ca-semantic-info) 34%, var(--ca-surface-base));
	}
	.mid {
		fill: color-mix(in oklab, var(--ca-semantic-info) 24%, var(--ca-surface-base));
	}
	.near {
		fill: color-mix(in oklab, var(--ca-semantic-info) 14%, var(--ca-surface-base));
	}
	.foam {
		fill: none;
		stroke: color-mix(in oklab, var(--ca-text-primary) 26%, transparent);
		stroke-width: 2;
		stroke-linecap: round;
	}
	.arrive {
		animation: arrive 520ms cubic-bezier(0.2, 0.8, 0.2, 1) both;
	}
	@keyframes arrive {
		from {
			opacity: 0;
			translate: 0 8px;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.arrive {
			animation: none;
		}
	}
</style>
