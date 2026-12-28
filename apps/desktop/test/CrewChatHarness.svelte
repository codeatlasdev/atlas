<script lang="ts">
	// @ts-nocheck the props are the chat's own, passed through
	/** The crew chat over one task (or `tasks`), whose crewmate can change while it is mounted. */
	import CrewChat from "#lib/crew/chat/CrewChat.svelte";

	let { crewmate: first, task, tasks, ...rest }: Record<string, any> = $props();
	// svelte-ignore state_referenced_locally (the starting crewmate; `setCrewmate` replaces it)
	let crewmate = $state(first);
	export function setCrewmate(next: unknown) {
		crewmate = next;
	}
</script>

<div class="chat-col">
	<CrewChat
		tasks={tasks ?? [task]}
		loading={false}
		unreadIdx={-1}
		online={true}
		blocked={false}
		placeholder="Message"
		{crewmate}
		{...rest}
	/>
</div>
