<!--
	A chat with notices in the corner, as the app shows it: a suggestion, a toast and what the chat itself draws. Nothing
	of the conversation, its cards or the box may be under a card of the corner (`under-notice`).
-->
<script lang="ts">
	import type { Component, ComponentProps } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { invoke } from "@tauri-apps/api/core";
	import Chat from "#lib/chat/Chat.svelte";
	import { m } from "#lib/i18n/m.ts";
	import CornerNotice from "#lib/shell/CornerNotice.svelte";

	/** `part`: a whole screen of the app (the crew chat) in place of the bare chat. */
	let {
		split = false,
		part: Part,
		partProps,
		...props
	}: ComponentProps<typeof Chat> & {
		split?: boolean;
		part?: Component<any>;
		partProps?: Record<string, unknown>;
	} = $props();

	/** The runner's: the card goes and comes back, and nothing under the person's fingers may move. */
	let up = $state(true);
	(window as { __notice?: (on: boolean) => void }).__notice = (on) => (up = on);
</script>

{#if Part}
	<Part {...partProps} />
{:else if split}
	<div class="split">
		<Chat {...props} />
		<Chat {...props} composer={{ ...props.composer, draftKey: "gallery-beside" }} />
	</div>
{:else}
	<Chat {...props} />
{/if}

{#snippet act()}
	<Button size="sm" variant="ghost" onclick={() => void invoke("gallery:not-now")}
		>{m.shell_space_view_integration_not_now()}</Button
	>
	<Button size="sm" onclick={() => void invoke("gallery:enable")}
		>{m.shell_space_view_integration_enable()}</Button
	>
{/snippet}
{#if up}
	<CornerNotice
		id="omp"
		kind="suggestion"
		tone="info"
		mark={{ agent: "omp" }}
		title={m.shell_space_view_integration_title({ label: "omp" })}
		body={m.shell_space_view_integration_body({ label: "omp" })}
		actions={act}
		pair
		ondismiss={() => void invoke("gallery:dismiss")}
	/>
{/if}

<style>
	.split {
		display: flex;
		flex: 1;
		min-height: 0;
	}
</style>
