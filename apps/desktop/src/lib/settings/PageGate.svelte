<script lang="ts">
	import { onMount, type Component } from "svelte";
	import { Spinner } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import { provideHold } from "./hold.ts";

	let { page }: { page: Component } = $props();
	const Page = $derived(page);

	/** A host that never answers does not leave the page blank: it shows what it has after this long. */
	const CAP_MS = 1000;
	/** A wait shorter than this needs no word about it: nothing flashes on a normal answer. */
	const SAY_MS = 200;
	const loads: Promise<unknown>[] = [];
	let ready = $state(false);
	let slow = $state(false);
	provideHold((load) => loads.push(load));

	// The children's `onMount` ran before this one: every first load is in the list.
	onMount(() => {
		if (!loads.length) {
			ready = true;
			return;
		}
		const show = () => (ready = true);
		const say = setTimeout(() => (slow = true), SAY_MS);
		const cap = setTimeout(show, CAP_MS);
		void Promise.allSettled(loads).then(show);
		return () => (clearTimeout(say), clearTimeout(cap));
	});
</script>

<div class="gate" aria-busy={!ready}>
	{#if slow && !ready}
		<div class="wait" role="status" aria-label={m.common_state_loading()}><Spinner size={14} /></div>
	{/if}
	<div
		class="body"
		data-held={ready ? undefined : ""}
		data-shown={ready ? "" : undefined}
		style:visibility={ready ? null : "hidden"}
	>
		<Page />
	</div>
</div>

<style>
	/* The settings column's own spacing, twice, so the page's blocks sit as they would without the gate. */
	.gate {
		position: relative;
		gap: inherit;
	}
	.gate,
	.body {
		display: flex;
		flex-direction: column;
	}
	.body {
		gap: inherit;
	}
	.body > :global(*) {
		flex-shrink: 0;
	}
	/* Out of the flow: its coming and going move nothing. */
	.wait {
		position: absolute;
		top: 16px;
		left: 0;
		right: 0;
		display: flex;
		justify-content: center;
		color: var(--ca-text-secondary);
	}
</style>
