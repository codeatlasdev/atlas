<script lang="ts">
	/**
	 * FollowItem: the "Follow" item of the crewmate menu and the task menu (#1315). Its own chunk (the menus import it on first
	 * open), so the follow store is not part of the startup bundle. A member sees it; the owner's menu has no such item.
	 */
	import { DropdownMenuItem } from "@codeatlasdev/ui";
	import { Bell } from "@lucide/svelte";
	import { follows } from "#lib/crew/follows.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, followKey, size }: { hostKey: string; followKey: string; size?: number } = $props();

	$effect(() => void follows.load(hostKey));
</script>

{#if follows.offered(hostKey)}
	<DropdownMenuItem onclick={() => void follows.toggle(hostKey, followKey)}>
		{#snippet icon()}<Bell {size} />{/snippet}
		{follows.has(hostKey, followKey) ? m.crew_chat_follow_off() : m.crew_chat_follow_on()}
	</DropdownMenuItem>
{/if}
