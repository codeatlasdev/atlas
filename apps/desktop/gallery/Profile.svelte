<!-- The dialog that makes a chat the person's own, over the app's own conversation, each time it is opened. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { hostCall } from "#lib/host.ts";
	import { Conversation } from "#lib/projectChat/conversation.ts";
	import ProfileDialog from "#lib/projectChat/ProfileDialog.svelte";
	import type { Profile } from "#lib/projectChat/opened.ts";

	let { profile }: { profile: Profile } = $props();
	const conversation = new Conversation("c1", hostCall, {} as ConstructorParameters<typeof Conversation>[2]);
	// svelte-ignore state_referenced_locally
	conversation.profile = profile;
	let open = $state(true);
	onMount(() => {
		const show = () => (open = true);
		addEventListener("gallery:profile", show);
		return () => removeEventListener("gallery:profile", show);
	});
</script>

{#if open}<ProfileDialog {conversation} onclose={() => (open = false)} />{/if}
