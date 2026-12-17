<script lang="ts">
	import { PIECE_PAINT, shade, type Hat } from "#lib/crew/look.ts";

	// Drawn in the body's coordinates (globe: centre 214,213, radius ~213; top at y≈0). `main` and `accent` are the
	// piece's two colours (see PIECE_PAINT in look.ts for what each is on every hat); the other tones are shades of them.
	let { hat, main, accent }: { hat: Hat; main: string; accent: string } = $props();
	// The crown's side gems and the party hat's ball keep their own colours until the accent is painted.
	const stockGems = $derived(accent === PIECE_PAINT.hat.crown[1]);
	const stockBall = $derived(accent === PIECE_PAINT.hat.party[1]);
</script>

{#if hat === "straw"}
	<!--
		Our straw hat: wide flat brim, rounded dome crown, woven texture, band in the accent colour (the crewmate's own
		shell colour unless painted), thin globe-meridian arc on crown. Slight fixed tilt via CSS;
		brim gets a secondary idle tip (.brim-tip). Scales 24–140 px.
	-->
	{@const weave = shade(main, -0.29)}
	<g class="straw-hat">
		<!-- Crown dome -->
		<path d="M84 56 Q214 -72 344 56 Z" fill={main} />
		<!-- Woven texture: 3 diagonal stroke arcs across crown -->
		<path
			d="M114 42 Q152 -4 174 -44"
			stroke={weave}
			stroke-width="3.5"
			stroke-linecap="round"
			fill="none"
			opacity="0.42"
		/>
		<path
			d="M162 22 Q200 -20 214 -58"
			stroke={weave}
			stroke-width="3.5"
			stroke-linecap="round"
			fill="none"
			opacity="0.42"
		/>
		<path
			d="M210 12 Q250 -24 260 -54"
			stroke={weave}
			stroke-width="3.5"
			stroke-linecap="round"
			fill="none"
			opacity="0.42"
		/>
		<!-- Globe meridian arc on crown -->
		<path
			d="M214 -72 Q198 -24 196 56"
			stroke={weave}
			stroke-width="2"
			stroke-linecap="round"
			fill="none"
			opacity="0.32"
		/>
		<!-- Brim (flat wide ellipse) — darker edge stroke -->
		<g class="brim-tip">
			<ellipse cx="214" cy="56" rx="178" ry="24" fill={main} stroke={weave} stroke-width="3.5" />
			<!-- Crown outline on top of brim -->
			<path d="M84 56 Q214 -72 344 56" fill="none" stroke={weave} stroke-width="3" />
			<!-- Band -->
			<path
				d="M92 46 Q214 16 336 46"
				stroke={accent}
				stroke-width="11"
				stroke-linecap="round"
				fill="none"
				opacity="0.88"
			/>
		</g>
	</g>
{:else if hat === "cap"}
	<path d="M70 78 Q214 -96 358 78 Q214 46 70 78 Z" fill={main} />
	<path d="M300 64 Q412 44 452 80 Q376 98 296 84 Z" fill={accent} />
	<path d="M214 -8 L214 60" stroke={accent} stroke-width="6" opacity=".5" />
	<circle cx="214" cy="-10" r="12" fill={accent} />
{:else if hat === "beanie"}
	<path d="M66 92 Q214 -120 362 92 Z" fill={main} />
	<path d="M58 96 Q214 40 370 96 L364 130 Q214 74 64 130 Z" fill={shade(main, -0.15)} />
	<g class="pom"><circle cx="214" cy="-22" r="30" fill={accent} /></g>
{:else if hat === "tophat"}
	<g transform="rotate(-6 214 40)">
		<rect x="122" y="-132" width="184" height="170" rx="14" fill={main} />
		<rect x="122" y="2" width="184" height="26" fill={accent} />
		<ellipse cx="214" cy="40" rx="172" ry="26" fill={shade(main, 0.06)} />
	</g>
{:else if hat === "crown"}
	<path
		d="M112 56 L96 -58 L158 -4 L214 -86 L270 -4 L332 -58 L316 56 Q214 34 112 56 Z"
		fill={main}
		stroke={shade(main, -0.25)}
		stroke-width="6"
		stroke-linejoin="round"
	/>
	<circle class="gem" cx="214" cy="22" r="14" fill={accent} />
	<circle class="gem g2" cx="150" cy="30" r="10" fill={stockGems ? "#22c55e" : shade(accent, 0.3)} />
	<circle class="gem g3" cx="278" cy="30" r="10" fill={stockGems ? "#3b82f6" : shade(accent, -0.3)} />
{:else if hat === "party"}
	<g transform="rotate(14 214 40)">
		<path d="M146 44 L214 -146 L282 44 Q214 28 146 44 Z" fill={main} />
		<path d="M170 -24 L258 -24 L268 4 L160 4 Z" fill={accent} opacity=".9" />
		<path d="M194 -86 L234 -86 L242 -64 L186 -64 Z" fill={accent} opacity=".9" />
		<g class="pom"><circle cx="214" cy="-150" r="18" fill={stockBall ? "#a5f3fc" : shade(accent, 0.5)} /></g>
	</g>
{:else if hat === "wizard"}
	<path d="M128 46 Q190 -40 228 -170 Q248 -60 300 46 Z" fill={main} />
	<ellipse cx="214" cy="46" rx="170" ry="26" fill={shade(main, -0.16)} />
	<path
		class="sparkle"
		d="M214 -40 l9 20 21 3 -16 14 5 21 -19 -11 -19 11 5 -21 -16 -14 21 -3 Z"
		fill={accent}
	/>
{:else if hat === "headphones"}
	<path
		d="M30 210 Q24 -44 214 -44 Q404 -44 398 210"
		stroke={shade(main, -0.38)}
		stroke-width="28"
		fill="none"
	/>
	<rect x="-14" y="148" width="64" height="124" rx="28" fill={main} />
	<rect x="378" y="148" width="64" height="124" rx="28" fill={main} />
	<rect class="led" x="4" y="170" width="16" height="80" rx="8" fill={accent} />
	<rect class="led" x="408" y="170" width="16" height="80" rx="8" fill={accent} />
{:else if hat === "antenna"}
	<path d="M214 14 Q210 -40 222 -92" stroke={main} stroke-width="12" stroke-linecap="round" fill="none" />
	<circle class="beacon" cx="222" cy="-100" r="24" fill={accent} />
{:else if hat === "bicorne"}
	<!--
		Our pirate hat, Atlas style: a captain's bicorne folded from an old sea
		chart. Paper colour, faded coastline, dashed route ending in an X.
	-->
	{@const ink = shade(main, -0.35)}
	<g transform="rotate(-4 214 40)">
		<path
			d="M20 74 Q60 -40 214 -62 Q368 -40 408 74 Q300 30 214 34 Q128 30 20 74 Z"
			fill={main}
			stroke={ink}
			stroke-width="5"
			stroke-linejoin="round"
		/>
		<path d="M214 -62 L214 34" stroke={shade(main, -0.15)} stroke-width="4" />
		<path d="M70 40 Q120 -6 160 10 Q190 22 176 -20" stroke={ink} stroke-width="4" fill="none" opacity=".6" />
		<path
			d="M240 20 Q290 -30 330 0 Q350 14 372 -4"
			stroke="#e5484d"
			stroke-width="5"
			stroke-dasharray="10 10"
			stroke-linecap="round"
			fill="none"
		/>
		<path d="M362 -16 l20 20 M382 -16 l-20 20" stroke="#e5484d" stroke-width="6" stroke-linecap="round" />
		<path
			d="M20 74 Q214 4 408 74"
			stroke={accent}
			stroke-width="10"
			stroke-linecap="round"
			fill="none"
			opacity=".9"
		/>
		<circle cx="214" cy="-10" r="20" fill={accent} stroke="#fff" stroke-width="5" />
		<path d="M214 -26 L220 -10 L214 6 L208 -10 Z" fill="#fff" />
	</g>
{:else if hat === "bandana"}
	<g>
		<path d="M40 110 Q50 -20 214 -26 Q378 -20 388 110 Q214 60 40 110 Z" fill={main} />
		<path d="M40 110 Q50 -20 214 -26 Q378 -20 388 110 Q214 60 40 110 Z" fill="#000" opacity=".18" />
		<g fill={accent} opacity=".85">
			<circle cx="120" cy="40" r="9" /><circle cx="180" cy="10" r="9" /><circle cx="250" cy="10" r="9" />
			<circle cx="310" cy="40" r="9" /><circle cx="214" cy="60" r="9" /><circle cx="150" cy="70" r="7" />
			<circle cx="280" cy="70" r="7" />
		</g>
		<circle cx="392" cy="96" r="20" fill={shade(main, -0.3)} />
		<path d="M392 96 l70 -10 l-20 40 Z M392 96 l54 50 l-42 8 Z" fill={shade(main, -0.3)} />
	</g>
{:else if hat === "kerchief"}
	<!-- A swordsman's dark bandana, tied low over green hair (the accent), the knot's tails flying on the left. -->
	<g>
		<path d="M44 132 l-16 34 l34 -16 l-4 30 l26 -36 Z" fill={accent} />
		<path d="M384 132 l16 34 l-34 -16 l4 30 l-26 -36 Z" fill={accent} />
		<path d="M38 132 Q40 -34 214 -40 Q388 -34 390 132 Q214 88 38 132 Z" fill={main} />
		<path d="M38 132 Q214 88 390 132" stroke={shade(main, 0.11)} stroke-width="12" fill="none" />
		<path
			d="M110 40 Q160 -6 214 -14"
			stroke={shade(main, 0.21)}
			stroke-width="10"
			stroke-linecap="round"
			fill="none"
			opacity=".6"
		/>
		<circle cx="52" cy="104" r="22" fill={shade(main, 0.04)} />
		<g class="tails">
			<path d="M52 104 l-74 -22 l10 40 Z" fill={shade(main, 0.04)} />
			<path d="M52 104 l-58 34 l36 18 Z" fill={main} />
		</g>
	</g>
{/if}

<style>
	/* The hat's loops run only while the crewmate works (`.hat-live`, set by CrewmateFace): an idle one is still. */
	.pom {
		transform-origin: 214px 40px;
	}
	:global(.hat-live) .pom {
		animation: pom 2.4s ease-in-out infinite;
	}
	@keyframes pom {
		0%,
		100% {
			transform: rotate(-4deg);
		}
		50% {
			transform: rotate(4deg);
		}
	}
	.tails {
		transform-origin: 52px 104px;
	}
	:global(.hat-live) .tails {
		animation: tails 1.8s ease-in-out infinite;
	}
	@keyframes tails {
		0%,
		100% {
			transform: rotate(0deg);
		}
		50% {
			transform: rotate(-9deg);
		}
	}
	.sparkle {
		transform-box: fill-box;
		transform-origin: center;
	}
	:global(.hat-live) .sparkle {
		animation: sparkle 2.2s ease-in-out infinite;
	}
	@keyframes sparkle {
		0%,
		100% {
			transform: scale(1) rotate(0deg);
			opacity: 1;
		}
		50% {
			transform: scale(0.8) rotate(20deg);
			opacity: 0.7;
		}
	}
	:global(.hat-live) .beacon {
		animation: beacon 1.6s ease-in-out infinite;
	}
	@keyframes beacon {
		0%,
		100% {
			opacity: 1;
		}
		50% {
			opacity: 0.45;
		}
	}
	/* Crown gems twinkle in turn; headphone lights breathe, the two cups a beat apart. */
	.gem {
		transform-box: fill-box;
		transform-origin: center;
	}
	:global(.hat-live) .gem {
		animation: gem 2.6s ease-in-out infinite;
	}
	:global(.hat-live) .g2 {
		animation-delay: 0.9s;
	}
	:global(.hat-live) .g3 {
		animation-delay: 1.8s;
	}
	@keyframes gem {
		0%,
		70%,
		100% {
			transform: scale(1);
			opacity: 1;
		}
		82% {
			transform: scale(1.35);
			opacity: 0.8;
		}
	}
	:global(.hat-live) .led {
		animation: beacon 1.4s ease-in-out infinite;
	}
	:global(.hat-live) .led:last-child {
		animation-delay: 0.35s;
	}
	/* Straw hat: slight fixed tilt on the whole hat group */
	.straw-hat {
		transform-box: fill-box;
		transform-origin: 50% 70%;
		transform: rotate(-5deg);
	}
	/* Brim secondary idle tip: occasional gentle tilt, respects reduced-motion */
	.brim-tip {
		transform-box: fill-box;
		transform-origin: 50% 100%;
	}
	:global(.hat-live) .brim-tip {
		animation: brim-tip 9s ease-in-out infinite;
	}
	@keyframes brim-tip {
		0%,
		18%,
		100% {
			transform: rotate(0deg);
		}
		8% {
			transform: rotate(3deg);
		}
		13% {
			transform: rotate(-1.5deg);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.gem,
		.led,
		.straw-hat,
		.brim-tip {
			animation: none;
			transform: none;
		}
		.straw-hat {
			transform: rotate(-5deg);
		}
	}
</style>
