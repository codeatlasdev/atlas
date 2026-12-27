<svelte:options namespace="svg" />

<!-- A crewmate's head for a scene: the same globe shell and eyes as in the app, standing still. -->
<script lang="ts">
	import { SHELL_PATHS } from "#lib/crew/shell.ts";

	let {
		x,
		y,
		size,
		tone = "brand",
		mood = "calm",
	}: {
		x: number;
		y: number;
		size: number;
		tone?: "brand" | "success" | "info";
		mood?: "calm" | "worried";
	} = $props();
</script>

<g class={tone} transform="translate({x} {y}) scale({size / 428}) translate(-214 -208)">
	<circle class="body" cx="214" cy="208" r="196" />
	{#each SHELL_PATHS as d, i (i)}<path class="shell" {d} />{/each}
	<circle class="white" cx="170" cy="195" r="36" />
	<circle class="white" cx="258" cy="195" r="36" />
	<circle class="pupil" cx={mood === "worried" ? 182 : 172} cy="198" r="18" />
	<circle class="pupil" cx={mood === "worried" ? 270 : 256} cy="198" r="18" />
	<path class="mouth" d={mood === "worried" ? "M184 290q30-28 60 0" : "M186 268q28 28 56 0"} />
</g>

<style>
	.brand {
		--mate: var(--ca-brand-main);
	}
	.success {
		--mate: var(--ca-semantic-success);
	}
	.info {
		--mate: var(--ca-semantic-info);
	}
	.body {
		fill: var(--mate);
	}
	.shell {
		fill: color-mix(in oklab, var(--mate) 62%, black);
	}
	.white {
		fill: white;
	}
	.pupil {
		fill: #16181d;
	}
	.mouth {
		fill: none;
		stroke: #16181d;
		stroke-width: 16;
		stroke-linecap: round;
	}
</style>
