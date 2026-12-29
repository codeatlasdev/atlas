<!--
	A chat whose answer the runner writes while it measures (`kept.ts`): with real row heights, a long answer is followed
	until its first line reaches the top, and a reader who scrolled is not moved.
-->
<script lang="ts">
	import type { ComponentProps } from "svelte";
	import Chat from "#lib/chat/Chat.svelte";
	import * as fx from "#lib/chat/fixtures.ts";

	let props: ComponentProps<typeof Chat> = $props();

	const turns = (paragraphs: number) =>
		fx.turns(...fx.history(6), {
			input: { id: "kept", sent: { text: "Explain the checkout." } },
			events: [fx.running],
			writing: Array.from({ length: paragraphs }, (_, i) => `Step ${i + 1} of the checkout, explained.`).join(
				"\n\n",
			),
		});
	let written = $state.raw<ReturnType<typeof turns>>();
	// The runner's hook: no type of `window` knows it.
	const page = window as { __write?: (paragraphs: number) => void };
	page.__write = (n) => (written = turns(n));
</script>

<Chat {...props} turns={written ?? props.turns} />
