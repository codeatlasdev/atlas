<script lang="ts">
	/**
	 * ReadOnlyToggle — under the message box: the "Read-only" chip for the next message. On, the task only looks: hostd
	 * refuses every call that writes or reaches outside, in every permission mode. It goes back off after a send, so a
	 * task that may change things is always the one you meant.
	 */
	import { Eye } from "@lucide/svelte";
	import type { ChatState } from "./chat.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { chat }: { chat: ChatState } = $props();
</script>

<button
	type="button"
	class="chat-pill"
	aria-pressed={chat.readOnly}
	title={m.crew_chat_read_only_tip()}
	onclick={() => (chat.readOnly = !chat.readOnly)}
	data-read-only-toggle
>
	<Eye size={13} aria-hidden="true" />
	<span class="name">{m.crew_chat_read_only_label()}</span>
</button>

<style>
	/* The pills beside it draw no box; on, it is filled. */
	button {
		border: 0;
	}
	button[aria-pressed="true"] {
		background: color-mix(in oklab, var(--chat-accent, var(--ca-brand-main)) 20%, transparent);
		color: var(--ca-text-primary);
	}
</style>
