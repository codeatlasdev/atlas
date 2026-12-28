<!--
  One scene as SVG: `stage` is the whole scene, `mark` only its subject (a different drawing for a narrow place, never
  the large one squeezed). Every colour is a theme token, so imported editor themes work; strokes do not scale.
-->
<script lang="ts">
	import type { Scene } from "./scenes.ts";

	let { scene, part }: { scene: Scene; part: "stage" | "mark" } = $props();
</script>

<svg
	class="{part} {scene.tone ?? 'accent'}"
	viewBox={part === "stage" ? "0 0 160 112" : "-1 -1 66 66"}
	fill="none"
	aria-hidden="true"
	focusable="false"
>
	{#if part === "stage"}
		{#each scene.world as [paint, d], i (i)}<path class={paint} {d} />{/each}
	{/if}
	<g class="subject" transform={part === "stage" ? "translate(48 24)" : undefined}>
		{#each scene.subject as [paint, d], i (i)}<path class={paint} {d} />{/each}
	</g>
</svg>

<style>
	svg {
		display: block;
		overflow: visible;
		--tone: var(--ca-brand-main);
	}
	.success {
		--tone: var(--ca-semantic-success);
	}
	.warning {
		--tone: var(--ca-semantic-warning);
	}
	.error {
		--tone: var(--ca-semantic-error);
	}
	.stage {
		width: 100%;
		aspect-ratio: 160 / 112;
	}
	.mark {
		width: 56px;
		height: 56px;
	}
	path {
		stroke: var(--ca-text-secondary);
		stroke-width: 1.75;
		stroke-linecap: round;
		stroke-linejoin: round;
		vector-effect: non-scaling-stroke;
	}
	.fill {
		fill: var(--ca-surface-raised);
	}
	.ghost {
		stroke-dasharray: 3 4;
	}
	.faint {
		stroke: color-mix(in oklab, var(--ca-text-secondary) 45%, transparent);
		stroke-width: 1.25;
		stroke-linejoin: round;
	}
	.route {
		stroke: color-mix(in oklab, var(--ca-text-secondary) 70%, transparent);
		stroke-width: 1.5;
		stroke-dasharray: 2 5;
	}
	.accent {
		stroke: var(--ca-brand-main);
		stroke-width: 2.25;
	}
	.wash {
		stroke: none;
		fill: color-mix(in oklab, var(--tone) 18%, transparent);
	}
	.tone {
		stroke: var(--tone);
		stroke-width: 2.25;
	}
	.badge {
		fill: var(--tone);
		stroke: var(--tone);
	}
	.cut {
		stroke: var(--ca-surface-base);
		stroke-width: 2.25;
	}
	/* One short arrival, then still: nothing loops (docs/perf/linux-webkit-study.md). */
	.subject path {
		animation: arrive 360ms cubic-bezier(0.2, 0.8, 0.2, 1) both;
	}
	@keyframes arrive {
		from {
			opacity: 0;
			translate: 0 4px;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.subject path {
			animation: none;
		}
	}
	@media (forced-colors: active) {
		path {
			stroke: CanvasText;
		}
		.fill,
		.cut {
			stroke: CanvasText;
			fill: Canvas;
		}
		.badge {
			fill: Highlight;
		}
	}
</style>
