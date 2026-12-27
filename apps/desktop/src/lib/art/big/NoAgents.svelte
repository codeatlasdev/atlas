<!--
  No agents: the harbour at dusk. A lantern is lit over an empty berth, a mooring line lies loose, the place where a
  crewmate would stand is only outlined, and a ship is still far out.
-->
<script lang="ts">
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 108, y: 78, r: 70 }}>
	<!-- the ship, far out -->
	<g transform="translate(268 108)">
		<path class="sail far" d="M12 0q14 10 12 24H12zM9 4Q0 14 1 24h8z" />
		<path class="hull far" d="M-2 26h36l-7 9H6z" />
	</g>
	<!-- the light on the water -->
	<path class="pool" d="M88 176h52M80 188h66M96 200h38" />
	<!-- the empty berth: the agent's boat would lie here, its crewmate aboard -->
	<path class="ghost" d="M180 172h128l-18 26q-4 6-12 6h-68q-8 0-12-6z" />
	<circle class="ghost" cx="244" cy="148" r="26" />
	<path class="ghost" d="M244 122v-12M233 144v7M255 144v7M234 160q10 8 20 0" />
	<!-- the quay -->
	<path class="post" d="M30 160v52M84 160v52M150 160v52" />
	<path class="deck" d="M-4 148h170v16H-4z" />
	<path class="plank" d="M20 148v16M52 148v16M86 148v16M120 148v16" />
	<!-- the lantern -->
	<path class="pole" d="M92 148V66q0-8 8-8h6" />
	<path class="cap" d="M98 66h20l-4-8h-12z" />
	<path class="flame" d="M101 68h14l-2 18h-10z" />
	<!-- bollards and the loose line -->
	<path class="bollard" d="M148 148v-14a7 7 0 0 1 14 0v14zM22 148v-10a6 6 0 0 1 12 0v10z" />
	<path class="rope" d="M155 138c12 6 4 30 18 36s20-6 14-10-12 10 4 12M34 143c10-6 24 8 14 9s-10-8 4-8 18 4 22 6" />
</Stage>

<style>
	.hull {
		fill: color-mix(in oklab, var(--ca-brand-main) 45%, var(--ca-surface-raised));
	}
	.sail {
		fill: color-mix(in oklab, white 85%, var(--ca-surface-base));
	}
	.far {
		opacity: 0.75;
	}
	.deck {
		fill: color-mix(in oklab, var(--ca-semantic-warning) 42%, var(--ca-surface-raised));
	}
	.post,
	.pole,
	.plank {
		fill: none;
		stroke: color-mix(in oklab, var(--ca-semantic-warning) 26%, var(--ca-surface-base));
		stroke-width: 9;
	}
	.plank {
		stroke-width: 1.5;
	}
	.pole {
		stroke: color-mix(in oklab, var(--ca-text-secondary) 70%, var(--ca-surface-base));
		stroke-width: 5;
		stroke-linecap: round;
	}
	.cap,
	.bollard {
		fill: color-mix(in oklab, var(--ca-text-secondary) 70%, var(--ca-surface-base));
	}
	.flame {
		fill: color-mix(in oklab, var(--ca-semantic-warning) 45%, #ffe9a8);
	}
	.pool {
		stroke: color-mix(in oklab, var(--ca-semantic-warning) 55%, transparent);
		stroke-width: 3;
		stroke-linecap: round;
	}
	.rope {
		fill: none;
		stroke: color-mix(in oklab, var(--ca-semantic-warning) 45%, var(--ca-text-primary));
		stroke-width: 3;
		stroke-linecap: round;
	}
	.ghost {
		fill: color-mix(in oklab, var(--ca-brand-main) 10%, transparent);
		stroke: color-mix(in oklab, var(--ca-text-primary) 70%, transparent);
		stroke-width: 2;
		stroke-linecap: round;
		stroke-dasharray: 5 6;
	}
</style>
