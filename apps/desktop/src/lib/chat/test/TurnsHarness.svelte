<!-- A project conversation whose turns the test replaces. -->
<script lang="ts">
	import { untrack } from "svelte";
	import Chat from "../Chat.svelte";
	import type { TurnData } from "../rows.ts";

	let { turns: first }: { turns: TurnData[] } = $props();
	let turns = $state.raw(untrack(() => first));
	export const set = (next: TurnData[]) => (turns = next);
</script>

<Chat {turns} project={{ name: "x" }} composer={{ draftKey: "h", onsend: () => {} }} />
