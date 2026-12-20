<script lang="ts">
	// Test host: a template that asks for the shared people of a server the way the chat header does, in a `$derived`.
	import { sharedPeople } from "#lib/crew/people/people.svelte.ts";

	let { hostKey }: { hostKey: string } = $props();
	const people = $derived(sharedPeople(hostKey)?.people);
</script>

<p data-testid="me">{people ? `${people.me}:${people.members.length}` : "unread"}</p>
