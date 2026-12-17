<script lang="ts">
	import { shade, type Outfit } from "#lib/crew/look.ts";

	// Drawn inside the body group, under the face, clipped to the shell (clip id from CrewmateFace). `main` and `accent`
	// are the piece's two colours (PIECE_PAINT in look.ts); edges and folds are shades of them. `live`: the crewmate
	// works, so the cloth moves a little.
	let {
		outfit,
		color,
		main,
		accent,
		clip,
		live = false,
	}: { outfit: Outfit; color: string; main: string; accent: string; clip: string; live?: boolean } = $props();

	const INK = "#14142b";
</script>

{#if outfit === "scarf"}
	<g clip-path="url(#{clip})">
		<path d="M0 304 Q214 350 428 304 L428 346 Q214 392 0 346 Z" fill={main} />
		<path
			d="M0 316 Q214 362 428 316"
			stroke={accent}
			stroke-width="6"
			stroke-dasharray="18 22"
			fill="none"
			opacity=".7"
		/>
	</g>
	<g class="tail" class:live>
		<path d="M300 340 l40 70 l-34 6 Z" fill={shade(main, -0.15)} />
		<path d="M310 338 l-6 78 l-30 -10 Z" fill={main} />
	</g>
	<circle cx="304" cy="338" r="16" fill={shade(main, -0.15)} />
{:else if outfit === "coat"}
	<g clip-path="url(#{clip})">
		<path d="M0 312 Q214 300 428 312 L428 440 L0 440 Z" fill={main} />
		<path d="M150 300 L214 380 L278 300 Z" fill={shade(color, 0.15)} />
		<path d="M150 300 L196 390 L120 330 Z M278 300 L232 390 L308 330 Z" fill={shade(main, 0.07)} />
		<path d="M0 312 Q214 300 428 312" stroke={accent} stroke-width="7" fill="none" />
		{#each [340, 380] as y (y)}
			<circle class="bead" class:live cx="180" cy={y + 30} r="8" fill={accent} />
			<circle class="bead" class:live cx="248" cy={y + 30} r="8" fill={accent} />
		{/each}
	</g>
{:else if outfit === "apron"}
	<g clip-path="url(#{clip})">
		<path d="M120 300 L308 300 L330 440 L98 440 Z" fill={main} />
		<rect x="170" y="340" width="88" height="46" rx="8" fill={shade(main, -0.17)} />
		<path d="M188 340 v-14 M240 340 v-14" stroke={accent} stroke-width="8" stroke-linecap="round" />
	</g>
	<path
		d="M120 300 L60 120 M308 300 L368 120"
		stroke={shade(main, -0.17)}
		stroke-width="10"
		stroke-linecap="round"
	/>
{:else if outfit === "satchel"}
	<path d="M70 80 L340 360" stroke={shade(main, -0.22)} stroke-width="16" stroke-linecap="round" />
	<g transform="translate(330 340) rotate(-8)">
		<rect x="-10" y="0" width="110" height="84" rx="14" fill={main} />
		<path d="M-10 14 h110 v20 q-55 20 -110 0 Z" fill={shade(main, -0.22)} />
		<circle class="bead" class:live cx="45" cy="40" r="7" fill={accent} />
	</g>
{:else if outfit === "vest"}
	<!-- An open vest, buttoned down the front. -->
	{@const edge = shade(main, -0.24)}
	<g clip-path="url(#{clip})">
		<path d="M0 300 Q214 286 428 300 L428 440 L0 440 Z" fill={main} />
		<path d="M150 292 L214 372 L278 292 Z" fill={shade(color, 0.08)} />
		<path d="M150 292 L214 372 L278 292" stroke={edge} stroke-width="7" stroke-linejoin="round" fill="none" />
		<path d="M0 300 Q214 286 428 300" stroke={edge} stroke-width="6" fill="none" />
		{#each [384, 410, 436] as y, i (y)}
			<circle
				class="bead"
				class:live
				style:animation-delay="{i * 0.4}s"
				cx="214"
				cy={y}
				r="9"
				fill={accent}
				stroke={edge}
				stroke-width="3"
			/>
		{/each}
	</g>
{:else if outfit === "sash"}
	<!-- A shirt open at the neck, a sash wound round the middle. -->
	{@const fold = shade(main, -0.24)}
	<g clip-path="url(#{clip})">
		<path d="M0 296 Q214 284 428 296 L428 440 L0 440 Z" fill={accent} />
		<path d="M168 288 L214 340 L260 288 Z" fill={shade(color, 0.08)} />
		<path d="M168 288 L214 340 L260 288" stroke={shade(accent, -0.16)} stroke-width="5" fill="none" />
		<g class="wave" class:live>
			<path d="M0 372 Q214 356 428 372 L428 424 Q214 408 0 424 Z" fill={main} />
			<path d="M0 386 Q214 370 428 386" stroke={fold} stroke-width="5" fill="none" opacity=".7" />
			<path d="M0 410 Q214 394 428 410" stroke={fold} stroke-width="5" fill="none" opacity=".7" />
		</g>
	</g>
{:else if outfit === "tie"}
	<path d="M196 300 h36 l-6 18 h-24 Z" fill={main} />
	<path d="M202 318 h24 l18 92 l-30 22 l-30 -22 Z" fill={main} />
	<path d="M206 340 l30 20 M200 372 l40 26" stroke={accent} stroke-width="6" opacity=".6" />
{/if}

<style>
	/* Cloth loops run only while the crewmate works (`live`). */
	.tail {
		transform-box: fill-box;
		transform-origin: 50% 0%;
	}
	.tail.live {
		animation: sway 2.2s ease-in-out infinite;
	}
	@keyframes sway {
		0%,
		100% {
			transform: rotate(0deg);
		}
		50% {
			transform: rotate(6deg);
		}
	}
	.bead {
		transform-box: fill-box;
		transform-origin: center;
	}
	.bead.live {
		animation: bead 2.4s ease-in-out infinite;
	}
	@keyframes bead {
		0%,
		75%,
		100% {
			transform: scale(1);
		}
		87% {
			transform: scale(1.25);
		}
	}
	.wave.live {
		animation: wave 3.2s ease-in-out infinite;
	}
	@keyframes wave {
		0%,
		100% {
			transform: translateY(0);
		}
		50% {
			transform: translateY(-3px);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.tail,
		.bead,
		.wave {
			animation: none !important;
		}
	}
</style>
