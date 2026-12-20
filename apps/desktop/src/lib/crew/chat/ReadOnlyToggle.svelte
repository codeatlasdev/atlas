<script lang="ts">
	/**
	 * ReadOnlyToggle — under the message box: the "Read-only" chip for the next message. On, the task only looks: hostd
	 * refuses every call that writes or reaches outside, in every permission mode. It goes back off after a send, so a
	 * task that may change things is always the one you meant.
	 */
	import { Chip } from "@codeatlasdev/ui";
	import { Eye } from "@lucide/svelte";
	import type { ChatState } from "./chat.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { chat }: { chat: ChatState } = $props();
</script>

<Chip
	size="sm"
	icon={Eye}
	label={m.crew_chat_read_only_label()}
	title={m.crew_chat_read_only_tip()}
	selected={chat.readOnly}
	onclick={() => (chat.readOnly = !chat.readOnly)}
	data-read-only-toggle
/>
