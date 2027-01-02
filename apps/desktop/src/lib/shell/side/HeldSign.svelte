<script lang="ts">
	/** On the row of something closed: the state that matters inside, and for a screen reader what else it keeps. */
	import { Spinner } from "@codeatlasdev/ui";
	import { CircleX } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import type { Held, Mark } from "./held.ts";

	let { held }: { held: Held | undefined } = $props();

	const WORDS: Record<Mark, () => string> = {
		waiting: () => m.sidebar_held_waiting(),
		failed: () => m.sidebar_held_failed(),
		working: () => m.sidebar_held_working(),
	};
</script>

{#if held?.current}<span class="sr-only">, {m.sidebar_held_current()}</span>{/if}
{#if held?.mark}
	<span class="sign {held.mark}" data-mark={held.mark} title={WORDS[held.mark]()}>
		{#if held.mark === "waiting"}<span aria-hidden="true">?</span>
		{:else if held.mark === "failed"}<CircleX size={11} aria-hidden="true" />
		{:else}<Spinner size={11} />{/if}
		<span class="sr-only">, {WORDS[held.mark]()}</span>
	</span>
{/if}

<style>
	.sr-only {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
		white-space: nowrap;
	}
	.sign {
		display: inline-flex;
		flex: none;
		align-items: center;
		justify-content: center;
		width: 14px;
		font-size: 11px;
		font-weight: 800;
	}
	.waiting {
		color: var(--ca-semantic-warning);
	}
	.failed {
		color: var(--ca-semantic-error);
	}
	.working {
		color: var(--ca-brand-main);
	}
</style>
