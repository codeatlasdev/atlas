<!--
	The saved SSH hosts that are no computer and no crew server: one quiet list, each with its menu (test, use it as a
	computer, remove). A host that is one of those has these on that machine's card.
-->
<script lang="ts">
	import { StatusChip, Spinner } from "@codeatlasdev/ui";
	import Group from "#lib/settings/Group.svelte";
	import LoadError from "#lib/settings/LoadError.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { sshStatusView } from "#lib/settings/sshStatus.ts";
	import HostItems from "#lib/computers/HostItems.svelte";
	import MachineMore from "#lib/computers/MachineMore.svelte";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { ssh } from "#lib/computers/sshHosts.svelte.ts";
	import { otherHosts } from "#lib/computers/view.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { onadd }: { onadd: (alias: string) => void } = $props();

	const hosts = $derived(
		otherHosts(
			ssh.saved,
			computers.list,
			crew.servers.map((h) => h.key),
		),
	);
</script>

{#if ssh.error}
	<LoadError what="ssh" error={ssh.error} />
{/if}

{#if hosts.length}
	<Group title={m.computers_ssh_title()} description={m.computers_ssh_description()}>
		{#each hosts as h, i (h)}
			{@const view = sshStatusView(ssh.status[h])}
			<Row id={i === 0 ? "ssh-hosts" : undefined} label={h} description={ssh.tests[h] ?? undefined}>
				{#if ssh.status[h] && ssh.status[h] !== "idle"}
					<StatusChip status={view.tone} label={view.label} />
				{/if}
				{#if ssh.status[h] === "connecting"}<Spinner size={11} />{/if}
				<MachineMore label={m.computers_more({ name: h })}>
					<HostItems alias={h} onuse={onadd} />
				</MachineMore>
				{#snippet below()}
					{#if view.detail}<div class="err ca-selectable">
							{view.detail}
						</div>{/if}
				{/snippet}
			</Row>
		{/each}
	</Group>
{/if}

<style>
	.err {
		font-size: 11.5px;
		color: var(--ca-semantic-error, #d33);
		white-space: pre-wrap;
	}
</style>
