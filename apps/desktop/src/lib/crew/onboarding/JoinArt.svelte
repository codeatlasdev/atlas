<!--
  The art of the connect step while "Join with a code or link" is chosen: this computer, the pairing link, the owner's
  server and the owner deciding what this computer may do. It replaces the install scene (an SSH command, authorized_keys
  and the seven install steps), which says nothing true about a join: nothing is installed. Still: no motion but a slow
  dash on the link, and none with reduced motion.
-->
<script lang="ts">
	import { reducedMotion } from "#lib/crew/motion.ts";
	import { scopeWords } from "#lib/crew/join/join.ts";
	import { machineName } from "./machine.ts";
	import ServerRack from "./ServerRack.svelte";
	import { m } from "#lib/i18n/m.ts";

	const machine = $derived(machineName());
	const grants = ["read", "act", "approve"];
</script>

<div class="join-art" data-testid="join-art">
	<div class="scene" class:still={reducedMotion}>
		<svg
			viewBox="6 56 628 250"
			role="img"
			aria-label={m.crew_join_art_label()}
			preserveAspectRatio="xMidYMid meet"
		>
			<!-- this computer -->
			<g class="me">
				<rect class="screen" x="30" y="86" width="200" height="130" rx="12" />
				<rect class="glass" x="40" y="96" width="180" height="110" rx="6" />
				<path class="txt" d="M54 118h46M54 134h96M54 150h70M54 166h112" />
				<path class="base" d="M30 216h200l18 18a6 6 0 0 1-4 10H16a6 6 0 0 1-4-10z" />
				<text class="cap" x="130" y="266" text-anchor="middle">{machine}</text>
			</g>

			<!-- the pairing link: a chain between the two -->
			<line class="link" x1="250" y1="150" x2="440" y2="150" />
			<g transform="translate(345 150)">
				<circle class="badge" r="20" />
				<path class="chain" d="M-4 4l8-8M-9 -1l-3 3a5 5 0 0 0 7 7l3-3M9 1l3-3a5 5 0 0 0-7-7l-3 3" />
			</g>
			<text class="cap small" x="345" y="196" text-anchor="middle">{m.crew_join_art_link()}</text>

			<!-- the owner's server -->
			<g transform="translate(450 62)">
				<ServerRack state="ok" />
			</g>
			<text class="cap" x="525" y="266" text-anchor="middle">{m.crew_join_art_server()}</text>

			<!-- the owner decides: a person above the link, the grants under the server -->
			<g transform="translate(345 92)">
				<circle class="owner" r="16" />
				<circle class="person" cy="-4" r="5" />
				<path class="person" d="M-8 9c1-8 15-8 16 0" />
			</g>
			<text class="cap small" x="345" y="62" text-anchor="middle">{m.crew_join_art_owner()}</text>
		</svg>
	</div>

	<ul class="grants" aria-hidden="true">
		{#each grants as scope (scope)}
			<li>{scopeWords(scope)}</li>
		{/each}
	</ul>
	<p class="note">{m.crew_join_art_note()}</p>
</div>

<style>
	.join-art {
		box-sizing: border-box;
		width: 100%;
		height: 100%;
		display: flex;
		flex-direction: column;
		gap: 14px;
		padding: 28px clamp(20px, 4cqi, 48px) 24px;
	}

	.scene {
		width: 100%;
		min-height: 0;
		flex: 1 1 auto;
		display: flex;
		align-items: center;
		justify-content: center;
	}

	svg {
		width: 100%;
		height: 100%;
		max-height: 100%;
		overflow: visible;
	}

	.screen,
	.base {
		fill: var(--ob-panel, var(--ca-surface-base));
		stroke: var(--ob-accent, var(--ca-brand-main));
		stroke-width: 2;
		stroke-linejoin: round;
	}

	.glass {
		fill: var(--ob-screen, var(--ca-surface-sunken));
	}

	.txt {
		stroke: var(--ob-line-idle, var(--ca-outline-subtle));
		stroke-width: 5;
		stroke-linecap: round;
	}

	.cap {
		fill: var(--ca-text-secondary);
		font-size: 15px;
	}

	.cap.small {
		font-size: 13px;
	}

	.link {
		stroke: var(--ob-ok, var(--ca-semantic-success));
		stroke-width: 4;
		stroke-linecap: round;
		stroke-dasharray: 10 14;
		animation: join-dash 1400ms linear infinite;
	}

	.still .link {
		animation: none;
	}

	.badge {
		fill: var(--ob-panel, var(--ca-surface-base));
		stroke: var(--ob-ok, var(--ca-semantic-success));
		stroke-width: 2;
	}

	.chain,
	.person {
		fill: none;
		stroke: var(--ca-text-secondary);
		stroke-width: 2.5;
		stroke-linecap: round;
		stroke-linejoin: round;
	}

	.owner {
		fill: var(--ob-panel, var(--ca-surface-base));
		stroke: var(--ob-accent, var(--ca-brand-main));
		stroke-width: 2;
	}

	.grants {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: 8px;
	}

	.grants li {
		padding: 4px 10px;
		border-radius: 999px;
		border: 1px solid var(--ob-line-idle, var(--ca-outline-subtle));
		font-size: 12px;
		color: var(--ca-text-secondary);
	}

	.note {
		margin: 0;
		text-align: center;
		font-size: 13px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}

	@keyframes join-dash {
		to {
			stroke-dashoffset: -24;
		}
	}
</style>
