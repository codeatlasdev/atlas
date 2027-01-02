<!--
	What happens in a project (or a crew server), drawn over its icon (`doing.ts`). The ring is its agents: an arc that turns while one works, a
	whole ring when one waits for the person or has ended. With `all`, also how many wait and the state of its services, each
	with a shape of its own.
-->
<script lang="ts" module>
	export { doingIn, wordsOf } from "./doing.svelte.ts";
</script>

<script lang="ts">
	import { ringOf, type Doing } from "./doing.ts";
	import { now } from "./doing.svelte.ts";

	/** `of`: what happens in something that is no project (a crew server). */
	let { id, of, size, all = false }: { id?: string; of?: Doing; size: number; all?: boolean } = $props();
	const doing = $derived(of ?? (id === undefined ? undefined : now.doing.get(id)));
	const ring = $derived(ringOf(doing));
</script>

{#if doing}
	<!-- Out of the flow by itself: this view comes later than the strip, and WebKit may draw it once before its CSS. -->
	<span class="signs" style:position="absolute" style:inset="0" style:--s="{size}px" aria-hidden="true">
		{#if ring}<span class="ring {ring}"><i></i></span>{/if}
		{#if all && doing.waiting}<b>{doing.waiting}</b>{/if}
		{#if all && doing.services !== "off"}<i class="stack {doing.services}"></i>{/if}
	</span>
{/if}

<style>
	.signs {
		pointer-events: none;
	}
	/* Only the band around the icon is left of it: what turns inside is cut by the mask. */
	.ring {
		position: absolute;
		inset: -4px;
		padding: 2px;
		border-radius: calc(var(--s) * 0.3 + 4px);
		overflow: hidden;
		mask:
			linear-gradient(#000 0 0) content-box exclude,
			linear-gradient(#000 0 0);
	}
	.ring i {
		position: absolute;
		inset: -25%;
		background: var(--ca-semantic-success);
	}
	.ring.waiting i {
		background: var(--ca-semantic-warning);
		animation: breathe 0.9s ease-in-out 10 alternate;
	}
	.ring.working {
		background: color-mix(in oklab, var(--ca-brand-main) 22%, transparent);
	}
	.ring.working i {
		background: conic-gradient(transparent 40%, var(--ca-brand-main) 92%, transparent);
		animation: turn 1.8s linear infinite;
	}
	/* One running animation costs a tenth of a core there (`app.css`, #815): a still arc says it as well. */
	:global(html.linux) .ring.working i {
		animation-iteration-count: 4;
	}
	@keyframes turn {
		to {
			transform: rotate(1turn);
		}
	}
	@keyframes breathe {
		from {
			opacity: 0.35;
		}
	}
	b,
	.stack {
		position: absolute;
		box-sizing: border-box;
		border: 1.5px solid var(--ca-surface-base);
	}
	/* How many wait for the person. */
	b {
		top: -7px;
		right: -8px;
		min-width: 14px;
		height: 14px;
		padding: 0 3px;
		border-radius: 7px;
		background: var(--ca-semantic-warning);
		color: var(--ca-surface-base);
		font-size: 9px;
		line-height: 11px;
		text-align: center;
	}
	.stack {
		right: -4px;
		bottom: -4px;
		width: 9px;
		height: 9px;
		border-radius: 50%;
		background: var(--dot-ok);
	}
	.stack.warn {
		border-color: var(--dot-warn);
		background: var(--ca-surface-base);
	}
	.stack.fail {
		display: grid;
		place-items: center;
		right: -6px;
		bottom: -6px;
		width: 13px;
		height: 13px;
		background: var(--dot-fail);
		color: var(--ca-surface-base);
		font: 800 9px/1 var(--mono);
	}
	.stack.fail::before {
		content: "!";
	}
</style>
