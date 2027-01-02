<!-- A chat where agents talk: the thread's own words and the lines of `MailLine` where they happened. -->
<script lang="ts">
	import type { ComponentProps } from "svelte";
	import Chat from "#lib/chat/Chat.svelte";
	import MailLine from "#lib/mail/MailLine.svelte";
	import type { AgentMail } from "#lib/mail/types.ts";

	let { lines, ...props }: ComponentProps<typeof Chat> & { lines: AgentMail[] } = $props();
</script>

{#snippet mark(id: string)}
	{@const x = lines.find((y) => y.id === id)}
	{#if x}<MailLine mail={x} here="here" />{/if}
{/snippet}

<div class="talk"><Chat {...props} snippets={{ mark }} /></div>

<style>
	.talk {
		display: flex;
		flex-direction: column;
		height: 100vh;
		min-height: 0;
	}
</style>
