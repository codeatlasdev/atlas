<!-- The chat as the project place draws it for the end of a turn: a worktree behind the card, the ways past a wall. -->
<script lang="ts">
	import type { ComponentProps } from "svelte";
	import Chat from "../Chat.svelte";
	import { provideFinish } from "../finishPlace.ts";
	import WallActions from "../WallActions.svelte";
	import { engines, said } from "./states.ts";

	let props: ComponentProps<typeof Chat> = $props();

	provideFinish({
		latest: (turn) => turn === props.turns.at(-1)?.input.id,
		services: () => [{ name: "web", url: "http://web.loja.localhost:1355" }],
		open: said("service"),
		review: said("review"),
		commit: said("commit"),
		openFile: said("open-file"),
		diff: async () => [],
	});
	const ready = engines.map((e) => (e.id === "codex" ? { ...e, state: "ready" as const } : e));
</script>

{#snippet wall(turn: string)}
	{@const data = props.turns.find((t) => t.input.id === turn)!}
	<WallActions
		why={data.input.error?.detail}
		resetsAt={data.turn?.resetsAt}
		agent="claude"
		engines={ready}
		onswitch={said("continue-with")}
		onretry={said("again")}
		onterminal={said("terminal")}
	/>
{/snippet}

<Chat {...props} snippets={{ errorActions: wall }} />
