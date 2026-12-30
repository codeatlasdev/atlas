<script lang="ts">
	/**
	 * GithubAccounts — per crew server GitHub connection of the GitHub integration page: connect (device flow),
	 * connected-as, disconnect, and what that connection lets the server's crewmates do.
	 */
	import { untrack } from "svelte";
	import { Button, Skeleton, Spinner, Switch } from "@codeatlasdev/ui";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import GithubAbilities from "#lib/crew/integrations/GithubAbilities.svelte";
	import GithubDeviceFlow from "#lib/crew/GithubDeviceFlow.svelte";
	import IntegrationCard from "#lib/crew/integrations/IntegrationCard.svelte";
	import { m } from "#lib/i18n/m.ts";

	let { onclose }: { onclose: () => void } = $props();

	/** Off unless chosen: a changed workflow runs with the repository's CI secrets. */
	let workflows = $state(false);

	const servers = $derived(crew.servers.filter((h) => h.key !== ""));
	// Each crew server tells its own GitHub status: read them when this opens and when a server is added.
	$effect(() => {
		const keys = servers.map((h) => h.key);
		// The store's own state (loading, the statuses read) must not re-run this: a server that failed would be retried forever.
		untrack(() => void githubCrew.loadServers(keys));
	});

	/** Disconnect signs the whole server out of GitHub, for every crewmate on it: ask first, say when it is done. */
	async function disconnect(hostKey: string, name: string) {
		const ok = await confirmDialog(m.crew_workspace_github_accounts_disconnect_confirm({ server: name }), {
			confirmLabel: m.crew_workspace_github_accounts_disconnect(),
			destructive: true,
		});
		if (!ok) return;
		if (await githubCrew.logout(hostKey))
			marked("removed").success(m.crew_workspace_github_accounts_disconnected({ server: name }));
	}
</script>

<IntegrationCard title={m.crew_workspace_github_accounts_title()}>
	{#each servers as server}
		{@const status = githubCrew.statuses.get(server.key)}
		{@const flow = githubCrew.flows.get(server.key)}
		{@const polling = githubCrew.isPolling(server.key)}
		{@const error = githubCrew.errors.get(server.key)}
		{@const label = crewServerLabel(server.name)}
		<div class="server-gh">
			<div class="server-gh-row">
				<span class="server-gh-name">{label}</span>
				{#if flow}
					<!-- Login flow in progress -->
					<GithubDeviceFlow {flow} {polling} oncancel={() => githubCrew.stopPolling(server.key)} />
				{:else if githubCrew.isLoading(server.key)}
					<Skeleton variant="rounded" height={16} width={96} />
					<Skeleton variant="rounded" height={28} width={76} />
				{:else if status?.login}
					<!-- Connected -->
					<span class="server-gh-login">
						{m.crew_chat_task_action_card_connected_as_login({ account: `@${status.login}` })}
					</span>
					<Button variant="ghost" size="sm" onclick={() => void disconnect(server.key, label)}>
						{m.crew_workspace_github_accounts_disconnect()}
					</Button>
				{:else if !status && error}
					<!-- The server could not be asked: not "Not connected", which would send a connected person to log in again. -->
					<span class="server-gh-error" role="alert">
						{m.crew_workspace_github_accounts_check_failed({ reason: error })}
					</span>
					<Button variant="ghost" size="sm" onclick={() => void githubCrew.loadServer(server.key)}>
						{m.common_action_retry()}
					</Button>
				{:else if status?.app}
					<span class="server-gh-login">{m.crew_workspace_integrations_github_app({ name: status.app })}</span
					>
				{:else}
					<!-- Not connected -->
					<span class="server-gh-status-off">{m.crew_workspace_github_accounts_not_connected()}</span>
					{#if error}<span class="server-gh-error" role="alert">{error}</span>{/if}
					<Switch label={m.crew_workspace_integrations_github_allow_workflows()} bind:checked={workflows} />
					<Button
						variant="filled"
						size="sm"
						disabled={githubCrew.isStarting(server.key)}
						onclick={() => void githubCrew.startLogin(server.key, workflows)}
					>
						{#if githubCrew.isStarting(server.key)}
							<Spinner size={12} />
							{m.crew_workspace_github_accounts_connecting()}
						{:else}
							{m.crew_chat_task_action_card_connect()}
						{/if}
					</Button>
				{/if}
			</div>
			{#if status && !flow}
				<GithubAbilities hostKey={server.key} {status} {onclose} />
			{/if}
		</div>
	{:else}
		<p class="no-servers">
			{m.crew_workspace_github_accounts_no_crew_servers_added_yet()}
		</p>
	{/each}
</IntegrationCard>

<style>
	.server-gh {
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.server-gh:last-child {
		border-bottom: none;
	}
	.server-gh-row {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 8px 14px;
		flex-wrap: wrap;
	}
	.server-gh-name {
		flex: 1;
		font-size: 13px;
		font-weight: 500;
		color: var(--ca-text-primary);
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.server-gh-login {
		font-size: 13px;
		color: var(--ca-text-secondary);
	}
	.server-gh-error {
		font-size: 12px;
		color: var(--ca-semantic-error, #ef4444);
	}
	.server-gh-status-off {
		font-size: 13px;
		color: var(--ca-text-disabled);
	}

	.no-servers {
		font-size: 13px;
		color: var(--ca-text-secondary);
		padding: 12px 14px;
		margin: 0;
	}
</style>
