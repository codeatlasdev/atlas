<script lang="ts">
	import { discardGuard } from "#lib/discardGuard.ts";
	/**
	 * NewGroupDialog: a name for the new crew group and, because this computer has several crew servers, which of them
	 * keeps it. Mounted by `newGroup` only when there is a server to choose, and gone once closed; `onclose` gets the
	 * answer, or `null` when the person cancelled.
	 */
	import { Button, Dialog, Select, TextField } from "@codeatlasdev/ui";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		servers,
		onclose,
	}: {
		servers: { key: string; name: string }[];
		onclose: (answer: { hostKey: string; name: string } | null) => void;
	} = $props();

	let open = $state(true);
	// svelte-ignore state_referenced_locally
	let hostKey = $state(servers[0]?.key ?? "");
	let name = $state("");

	let closed = false;
	function close(answer: { hostKey: string; name: string } | null) {
		if (closed) return;
		closed = true;
		open = false;
		onclose(answer);
	}
	const dismiss = discardGuard(
		() => !!name.trim(),
		(v) => !v && close(null),
	);
	const create = () => name.trim() && close({ hostKey, name: name.trim() });
</script>

<Dialog bind:open={() => open, dismiss.set} title={m.crew_org_group_new_title()} size="sm">
	<div class="form">
		<Select
			label={m.crew_org_group_new_server()}
			bind:value={hostKey}
			options={servers.map((s) => ({ value: s.key, label: crewServerLabel(s.name) }))}
		/>
		<TextField
			label={m.crew_org_group_new_name()}
			placeholder={m.crew_org_group_new_placeholder()}
			bind:value={name}
			autofocus
			onkeydown={(e) => e.key === "Enter" && void create()}
		/>
	</div>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => close(null)}>{m.common_action_cancel()}</Button>
		<Button disabled={!name.trim()} onclick={() => void create()}>{m.crew_org_group_new_confirm()}</Button>
	{/snippet}
</Dialog>

<style>
	.form {
		display: flex;
		flex-direction: column;
		gap: 14px;
	}
</style>
