<!--
	A short conversation that is not turns of an engine (a channel, a recruit interview): the transcript's column and the
	box's place under it. The end stays in sight while the reader is at it.
-->
<script lang="ts">
	import { tick, type Snippet } from "svelte";

	let {
		children,
		foot,
		watch,
		label,
		log = false,
		start = false,
	}: {
		children: Snippet;
		foot?: Snippet | undefined;
		/** Read to learn that something was added. */
		watch: () => unknown;
		label?: string | undefined;
		log?: boolean;
		/** Nothing said yet by the person: it stands where a new chat does, the box right under it. */
		start?: boolean;
	} = $props();

	let el = $state<HTMLElement>();
	let follow = true;

	export function toEnd() {
		void tick().then(() => el?.scrollTo({ top: el.scrollHeight }));
	}
	$effect(() => {
		void watch();
		if (follow) toEnd();
	});
</script>

{#if start}<div class="room"></div>{/if}
<div
	class="thread"
	class:start
	bind:this={el}
	onscroll={() => el && (follow = el.scrollHeight - el.scrollTop - el.clientHeight < 40)}
	role={log ? "log" : undefined}
	aria-label={label}
	aria-live={log ? undefined : "polite"}
>
	<div class="column">{@render children()}</div>
</div>
{#if foot}<div class="foot">{@render foot()}</div>{/if}

<style>
	/* A short conversation sits above the box, as the transcript's does. */
	.thread {
		display: flex;
		flex: 1;
		flex-direction: column;
		min-height: 0;
		overflow-x: hidden;
		overflow-y: auto;
	}
	.room {
		flex: 0 1 20%;
	}
	.thread.start {
		flex: 0 1 auto;
	}
	.start .column {
		margin-top: 0;
	}
	.column,
	.foot {
		box-sizing: border-box;
		width: 100%;
		max-width: 776px;
		margin: 0 auto;
		padding: 0 20px;
	}
	.column {
		display: flex;
		flex: none;
		margin-top: auto;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
		padding-block: 8px 12px;
	}
	.foot {
		padding-block: 6px 10px;
	}
</style>
