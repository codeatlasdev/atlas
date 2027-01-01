<!-- While the worktree of a new chat is created: its name, and what was sent and waits to go there. -->
<script lang="ts">
	import { Spinner } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";

	let { name, held }: { name: string; held: string[] } = $props();
</script>

<div class="moving">
	<p role="status"><Spinner size={12} /> {m.project_chat_where_creating({ name })}</p>
	{#each held as words, i (i)}<p class="held">{words}</p>{/each}
</div>

<style>
	.moving {
		display: flex;
		flex-direction: column;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	p {
		display: flex;
		align-items: center;
		gap: 6px;
		margin: 0;
		overflow-wrap: anywhere;
	}
	.held {
		display: block;
		padding: 4px 8px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: var(--ca-radius-md, 8px);
		color: var(--ca-text-primary);
	}
</style>
