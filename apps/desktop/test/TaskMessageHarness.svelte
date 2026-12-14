<script lang="ts">
	// @ts-nocheck the props are the thread's own, passed through
	/** A task message whose crewmate can change while it is mounted: what a pending approval leaving the list does to the thread. */
	import TaskMessage from "#lib/crew/chat/TaskMessage.svelte";

	let { crewmate: first, ...rest }: Record<string, any> = $props();
	// svelte-ignore state_referenced_locally (the starting crewmate; `setCrewmate` replaces it)
	let crewmate = $state(first);
	export function setCrewmate(next: unknown) {
		crewmate = next;
	}
</script>

<TaskMessage {...rest} {crewmate} />
