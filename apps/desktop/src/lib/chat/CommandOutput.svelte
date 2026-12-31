<!-- What a command of the engine printed (`/usage`, `/context`): the command's own, so it is not drawn as the agent's words. -->
<script lang="ts">
	import { m } from "#lib/i18n/m.ts";
	import MessageText from "./MessageText.svelte";

	let { text }: { text: string } = $props();

	/** An engine says no format: a heading or a table is Markdown, the rest keeps its columns. */
	const markdown = $derived(/^(#{1,6} |\|.*\|\s*$)/m.test(text));
</script>

<!-- Wide columns scroll in here, so the keys must be able to reach them. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div class="output" role="group" aria-label={m.chat_finish_output()} tabindex="0">
	{#if markdown}<MessageText {text} />{:else}<pre class="ca-selectable">{text}</pre>{/if}
</div>

<style>
	.output {
		max-height: 420px;
		overflow: auto;
		padding: 10px 14px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 12px;
		background: var(--ca-surface-sunken);
	}
	pre {
		margin: 0;
		font-family: var(--mono);
		font-size: 12.5px;
		line-height: 1.55;
		color: var(--ca-text-primary);
	}
</style>
