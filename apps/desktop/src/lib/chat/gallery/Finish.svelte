<!-- The chat as the project place draws it for the end of a turn: a worktree behind the card, the ways past a wall. -->
<script lang="ts">
	import { onMount, type ComponentProps } from "svelte";
	import Chat from "../Chat.svelte";
	import { provideFinish } from "../finishPlace.ts";
	import WallActions from "../WallActions.svelte";
	import { engines, said } from "./states.ts";

	let { unfold = false, ...props }: ComponentProps<typeof Chat> & { unfold?: boolean } = $props();
	// The first file of the card, unfolded as a person leaves it: pressed before the row is first painted.
	onMount(() => {
		if (!unfold) return;
		const press = () => {
			const row = document.querySelector<HTMLElement>(".result button[aria-expanded]");
			if (!row) return;
			seen.disconnect();
			row.click();
		};
		const seen = new MutationObserver(press);
		seen.observe(document.body, { childList: true, subtree: true });
		press();
		return () => seen.disconnect();
	});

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
		onsignin={said("sign-in")}
		onretry={said("again")}
		onterminal={said("terminal")}
	/>
{/snippet}

<Chat {...props} snippets={{ errorActions: wall }} />
