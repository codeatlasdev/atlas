<script lang="ts">
	import { shade, type Face } from "#lib/crew/look.ts";

	// Eyewear, drawn in the body's coordinates above the eyes. `px`/`py` are the pupil
	// offsets: lenses and patch drift a fraction of the look so the gear feels worn, not pasted.
	// `main` and `accent` are the piece's two colours (PIECE_PAINT in look.ts says what each is on every piece).
	// A duck bill is the crewmate's mouth: `open` drops its lower half (the crewmate needs you); `working` makes it
	// quack now and then.
	let {
		face,
		main,
		accent,
		px = 0,
		py = 0,
		open = false,
		working = false,
	}: {
		face: Face;
		main: string;
		accent: string;
		px?: number;
		py?: number;
		open?: boolean;
		working?: boolean;
	} = $props();

	const INK = "#14142b";
	const dx = $derived(px * 0.25);
	const dy = $derived(py * 0.25);
	// Brass frames (monocle, goggles) and the bill take their shadow tones from the main colour.
	const dark = $derived(shade(main, face === "monocle" || face === "goggles" ? -0.31 : -0.2));
	const low = $derived(shade(main, -0.1));
	// The mouth of an open bill is the accent on the plain bill; the scarred bill keeps its own and paints the scar.
	const mouth = $derived(face === "duckbill" ? accent : "#7a1f2b");
</script>

{#if face === "eyepatch"}
	<g class="gear" style:transform="translate({dx}px, {dy}px)">
		<path d="M128 112 L336 232" stroke={accent} stroke-width="8" stroke-linecap="round" opacity=".9" />
		<ellipse cx="170" cy="198" rx="48" ry="44" fill={main} />
		<ellipse cx="156" cy="180" rx="14" ry="8" fill="#fff" opacity=".18" />
	</g>
{:else if face === "monocle"}
	<g class="gear" style:transform="translate({dx}px, {dy}px)">
		<circle cx="258" cy="195" r="48" fill={accent} opacity=".22" />
		<circle cx="258" cy="195" r="48" fill="none" stroke={main} stroke-width="9" />
		<circle cx="258" cy="195" r="48" fill="none" stroke={dark} stroke-width="2" opacity=".6" />
		<path
			d="M236 168 Q250 156 270 158"
			stroke="#fff"
			stroke-width="6"
			stroke-linecap="round"
			fill="none"
			opacity=".7"
		/>
		<path d="M300 228 Q316 290 292 340" stroke={main} stroke-width="4" stroke-linecap="round" fill="none" />
	</g>
{:else if face === "round-glasses"}
	<g class="gear" style:transform="translate({dx}px, {dy}px)">
		{#each [170, 258] as cx (cx)}
			<circle {cx} cy="195" r="46" fill={accent} opacity=".2" />
			<circle {cx} cy="195" r="46" fill="none" stroke={main} stroke-width="8" />
			<path
				d="M{cx - 24} 170 Q{cx - 10} 158 {cx + 6} 160"
				stroke="#fff"
				stroke-width="6"
				stroke-linecap="round"
				fill="none"
				opacity=".7"
			/>
		{/each}
		<path d="M200 190 Q214 180 228 190" stroke={main} stroke-width="8" stroke-linecap="round" fill="none" />
		<path d="M124 190 L96 176 M304 190 L332 176" stroke={main} stroke-width="7" stroke-linecap="round" />
	</g>
{:else if face === "sunglasses"}
	<g class="gear" style:transform="translate({dx}px, {dy}px)">
		<path d="M200 184 Q214 176 228 184" stroke={main} stroke-width="9" stroke-linecap="round" fill="none" />
		<path d="M126 180 L96 168 M302 180 L332 168" stroke={main} stroke-width="8" stroke-linecap="round" />
		<path d="M118 172 H206 Q206 242 162 246 Q118 242 118 172 Z" fill={main} />
		<path d="M222 172 H310 Q310 242 266 246 Q222 242 222 172 Z" fill={main} />
		<path d="M132 184 L170 184 L146 222 Z" fill={accent} opacity=".16" />
		<path d="M236 184 L274 184 L250 222 Z" fill={accent} opacity=".16" />
	</g>
{:else if face === "goggles"}
	<g class="gear" style:transform="translate({dx}px, {dy}px)">
		<path
			d="M-6 190 H118 M310 190 H434"
			stroke={INK}
			stroke-width="22"
			stroke-linecap="round"
			opacity=".85"
		/>
		{#each [170, 258] as cx (cx)}
			<circle {cx} cy="195" r="50" fill={accent} opacity=".22" />
			<circle {cx} cy="195" r="50" fill="none" stroke={main} stroke-width="14" />
			<circle {cx} cy="195" r="57" fill="none" stroke={dark} stroke-width="3" opacity=".6" />
			<path
				d="M{cx - 26} 170 Q{cx - 8} 154 {cx + 12} 158"
				stroke="#fff"
				stroke-width="7"
				stroke-linecap="round"
				fill="none"
				opacity=".75"
			/>
		{/each}
		<rect x="206" y="184" width="16" height="22" rx="5" fill={dark} />
	</g>
{:else if face === "duckbill" || face === "duckbill-scar"}
	<!-- A rubber duck's flat bill, front on: wide rounded upper half, nostrils, a lower half that drops open. -->
	<g class="gear" style:transform="translate({dx * 0.6}px, {dy * 0.4}px)">
		{#if open}
			<path d="M146 278 Q214 372 282 278 Q214 298 146 278 Z" fill={low} stroke={dark} stroke-width="5" />
			<path d="M162 284 Q214 350 266 284 Q214 300 162 284 Z" fill={mouth} />
		{:else}
			<path d="M150 276 Q214 322 278 276 Q214 296 150 276 Z" fill={low} stroke={dark} stroke-width="5" />
			<!-- A quack now and then while working: the lower half drops open for a moment, twice. -->
			<g class="quack" class:working>
				<path d="M146 278 Q214 372 282 278 Q214 298 146 278 Z" fill={low} stroke={dark} stroke-width="5" />
				<path d="M162 284 Q214 350 266 284 Q214 300 162 284 Z" fill={mouth} />
			</g>
		{/if}
		<path
			d="M128 252 Q126 214 214 212 Q302 214 300 252 Q298 292 214 294 Q130 292 128 252 Z"
			fill={main}
			stroke={dark}
			stroke-width="6"
			stroke-linejoin="round"
		/>
		<ellipse cx="190" cy="234" rx="7" ry="5" fill={dark} />
		<ellipse cx="238" cy="234" rx="7" ry="5" fill={dark} />
		<ellipse cx="166" cy="228" rx="24" ry="7" fill="#fff" opacity=".35" />
	</g>
	{#if face === "duckbill-scar"}
		<!-- A stitched scar under the crewmate's left eye. -->
		<g stroke={accent} stroke-linecap="round" opacity=".85">
			<path d="M298 242 L334 220" stroke-width="6" />
			<path d="M306 226 L314 242 M320 218 L328 234" stroke-width="5" />
		</g>
	{/if}
{/if}

<style>
	.gear {
		transition: transform 160ms cubic-bezier(0.2, 0.8, 0.2, 1);
	}
	/* Closed until it quacks: the open half is squashed flat against the bill's seam. */
	.quack {
		transform-origin: 214px 278px;
		transform: scaleY(0);
	}
	.quack.working {
		animation: quack 5.2s ease-in-out infinite;
	}
	@keyframes quack {
		0%,
		84%,
		100% {
			transform: scaleY(0);
		}
		88% {
			transform: scaleY(1);
		}
		91% {
			transform: scaleY(0.15);
		}
		94% {
			transform: scaleY(0.85);
		}
		97% {
			transform: scaleY(0);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.quack {
			animation: none !important;
		}
	}
</style>
