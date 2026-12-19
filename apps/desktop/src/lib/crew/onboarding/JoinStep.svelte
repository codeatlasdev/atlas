<!--
  The join form of the connect step: a pairing link or code, the server id when only a code was typed, an optional
  name, and what to do when it fails. The server sees this computer as a paired device (like a phone): no SSH, no
  password, and what it may do is the owner's call.
-->
<script lang="ts">
	import { CircleAlert } from "@lucide/svelte";
	import { Button, TextField } from "@codeatlasdev/ui";
	import type { JoinForm } from "#lib/crew/join/joinForm.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { join }: { join: JoinForm } = $props();
</script>

<p class="join-intro">{m.crew_join_intro()}</p>

<!-- i18n-ignore: an example link and code, not prose -->
<TextField
	name="join-input"
	label={m.crew_join_field_input()}
	placeholder="atlas-mobile://pair?node=…  or  123 456"
	bind:value={join.input}
	oninput={join.edited}
	disabled={join.busy}
	autocomplete="off"
	spellcheck={false}
	onkeydown={(e) => e.key === "Enter" && void join.submit()}
/>

{#if join.needsNode}
	<TextField
		name="join-node"
		label={m.crew_join_field_server()}
		description={m.crew_join_field_server_hint()}
		bind:value={join.node}
		oninput={join.edited}
		disabled={join.busy}
		autocomplete="off"
		spellcheck={false}
		onkeydown={(e) => e.key === "Enter" && void join.submit()}
	/>
{/if}

<TextField
	name="join-name"
	label={m.crew_join_field_name()}
	optional
	description={m.crew_join_field_name_hint()}
	bind:value={join.name}
	disabled={join.busy}
	autocomplete="off"
	onkeydown={(e) => e.key === "Enter" && void join.submit()}
/>

{#if join.failure}
	<div class="failure" role="alert" data-testid="join-failure">
		<CircleAlert size={16} class="failure-icon" aria-hidden="true" />
		<div class="failure-main">
			<p class="failure-title">{join.failure.title}</p>
			<p class="failure-body">{join.failure.body}</p>
			{#if join.failure.detail}
				<details class="failure-detail">
					<summary>{m.common_details()}</summary>
					<code>{join.failure.detail}</code>
				</details>
			{/if}
			{#if join.failure.retry}
				<div class="failure-actions">
					<Button size="sm" variant="outlined" onclick={() => void join.submit()}>
						{m.crew_onboarding_connect_step_action_retry()}
					</Button>
				</div>
			{/if}
		</div>
	</div>
{/if}

<style>
	.join-intro {
		margin: 0;
		font-size: 13px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	.failure {
		display: flex;
		gap: 10px;
		padding: 12px 14px;
		border-radius: 8px;
		border: 1px solid var(--ca-danger, #ef4444);
		background: var(--ca-surface-sunken);
	}
	.failure :global(.failure-icon) {
		flex-shrink: 0;
		margin-top: 2px;
		color: var(--ca-danger, #ef4444);
	}
	.failure-main {
		display: flex;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
	}
	.failure-title {
		margin: 0;
		font-size: 14px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.failure-body {
		margin: 0;
		font-size: 13px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	.failure-detail summary {
		cursor: pointer;
		font-size: 12px;
		color: var(--ca-text-muted);
	}
	.failure-detail code {
		display: block;
		margin-top: 4px;
		font-size: 12px;
		overflow-wrap: anywhere;
		color: var(--ca-text-secondary);
	}
	.failure-actions {
		display: flex;
		gap: 8px;
	}
</style>
