<script lang="ts">
	/**
	 * Settings ▸ General ▸ Usage signal: the switch, and the exact message. Off deletes what was sent. Not drawn in a
	 * build that cannot send.
	 */
	import { invoke } from "@tauri-apps/api/core";
	import { Switch, toast } from "@codeatlasdev/ui";
	import { onMount } from "svelte";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";

	interface Status {
		enabled: boolean;
		available: boolean;
		deletionPending: boolean;
		message: unknown;
	}

	let status = $state.raw<Status | null>(null);

	async function load() {
		status = await invoke<Status>("usage_status");
	}

	onMount(() => void load().catch(() => {}));

	async function set(on: boolean) {
		try {
			await invoke("usage_set", { on });
			await load();
		} catch (e) {
			toast.error(errText(e));
		}
	}
</script>

{#if status?.available}
	<Group title={m.usage_signal_title()}>
		<Row
			label={m.usage_signal_label()}
			description={status.deletionPending ? m.usage_signal_delete_pending() : m.usage_signal_description()}
		>
			<Switch checked={status.enabled} aria-label={m.usage_signal_label()} onchange={set} />
			{#snippet below()}
				<details>
					<summary>{m.usage_signal_see()}</summary>
					<pre class="ca-selectable">{JSON.stringify(status?.message, null, 2)}</pre>
				</details>
			{/snippet}
		</Row>
	</Group>
{/if}

<style>
	details {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	pre {
		margin: 6px 0 0;
		font: 11px/1.5 var(--mono);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		user-select: text;
		-webkit-user-select: text;
	}
</style>
