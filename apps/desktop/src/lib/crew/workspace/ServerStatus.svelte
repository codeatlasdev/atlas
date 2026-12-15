<script lang="ts">
	/**
	 * ServerStatus: what the sidebar says about a crew server that is not answering yet. Connecting (the first read, or its
	 * tunnel coming up) shows the shape of a crew and "Connecting to {server}…", never an empty crew; only a server that
	 * really failed says "Can't reach {server}", with why, when it is read again by itself, and a Retry that shows it works.
	 */
	import { Button, Skeleton } from "@codeatlasdev/ui";
	import { crew, type ServerEntry } from "#lib/stores/crew.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { clock, useNow } from "#lib/clock.svelte.ts";
	import { retryInSeconds } from "#lib/crew/workspace/connection.ts";
	import { m } from "#lib/i18n/m.ts";

	let { server }: { server: ServerEntry } = $props();

	useNow(1000);
	const label = $derived(crewServerLabel(server.name));
	const unreachable = $derived(crew.connOf(server) === "unreachable");
	// Reading the shared clock re-runs this each second; the time itself is read fresh (the clock's stamp is as old as its last tick).
	const seconds = $derived.by(() => {
		void clock.now;
		return retryInSeconds(server.retryAt, Date.now());
	});
</script>

{#if unreachable}
	<div class="srv" role="status">
		<p class="title">{m.crew_workspace_sidebar_cant_reach({ server: label })}</p>
		{#if server.error}<p class="why">{server.error}</p>{/if}
		{#if !server.retrying && seconds !== undefined}
			<p class="why">{m.crew_workspace_sidebar_retrying_in({ seconds })}</p>
		{/if}
		<Button
			size="sm"
			variant="outlined"
			loading={server.retrying}
			onclick={() => void crew.retryServer(server.key)}
		>
			{m.common_action_retry()}
		</Button>
	</div>
{:else}
	<div class="srv" role="status" aria-busy="true">
		{#if server.crewmates.length === 0}
			<!-- The shape of the list that is coming, so the column does not look empty (and then jump) while it connects. -->
			<div class="sk" aria-hidden="true">
				{#each [0, 1, 2] as i (i)}
					<div class="sk-row">
						<Skeleton variant="circular" width={32} height={32} />
						<div class="sk-lines">
							<Skeleton variant="rounded" height={12} width="55%" />
							<Skeleton variant="rounded" height={10} width="80%" />
						</div>
					</div>
				{/each}
			</div>
		{/if}
		<p class="why">{m.crew_workspace_sidebar_connecting({ server: label })}</p>
	</div>
{/if}

<style>
	.srv {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 6px;
		padding: 16px;
		text-align: center;
	}
	.title {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.why {
		margin: 0;
		font-size: 12px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.sk {
		align-self: stretch;
		display: flex;
		flex-direction: column;
		gap: 14px;
		padding: 4px 0 8px;
	}
	.sk-row {
		display: flex;
		align-items: center;
		gap: 10px;
	}
	.sk-lines {
		flex: 1;
		display: flex;
		flex-direction: column;
		gap: 6px;
		align-items: flex-start;
	}
</style>
