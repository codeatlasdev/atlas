<script lang="ts">
	import "@codeatlasdev/ui/styles/global.css";
	import "../../src/app.css";
	import Chat from "#lib/chat/Chat.svelte";
	import type { TurnData } from "#lib/chat/rows.ts";

	/** A capture-sized picture, different per hash, so each is decoded on its own. */
	const shot = (hash: string) =>
		`data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="800"><rect width="1280" height="800" fill="#f4f5f8"/><rect width="1280" height="96" fill="#3454a0"/><text x="64" y="300" font-size="90">${hash}</text></svg>`)}`;

	let { initial }: { initial: TurnData[] } = $props();
	let turns = $state.raw<TurnData[]>(initial);
	export function set(next: TurnData[]) {
		turns = next;
	}
</script>

<Chat
	{turns}
	crewmate={{ seed: "rui", name: "Rui" }}
	composer={{ draftKey: "bench", onsend: () => {}, working: true }}
	loadPicture={(picture) => Promise.resolve(shot(picture.hash))}
/>
