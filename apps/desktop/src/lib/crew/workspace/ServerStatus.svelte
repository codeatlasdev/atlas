<script lang="ts">
	/**
	 * ServerStatus: what the sidebar says about a crew server that is not answering yet. Connecting (the first read, or its
	 * tunnel coming up) shows the shape of a crew and "Connecting to {server}…", never an empty crew; only a server that
	 * really failed says "Can't reach {server}", with why, when it is read again by itself, and a Retry that shows it works.
	 * One that announced an update says "Updating {server}", with nothing to press; one that answers with its crew off says that.
	 */
	import { Button, Skeleton, Spinner } from "@codeatlasdev/ui";
	import { RotateCw, WifiOff } from "@lucide/svelte";
	import { crew, type ServerEntry } from "#lib/stores/crew.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { clock, useNow } from "#lib/clock.svelte.ts";
	import { retryInSeconds } from "#lib/crew/workspace/connection.ts";
	import { m } from "#lib/i18n/m.ts";

	let { server }: { server: ServerEntry } = $props();

	useNow(1000);
	const label = $derived(crewServerLabel(server.name));
	const unreachable = $derived(crew.connOf(server) === "unreachable");
	const updating = $derived(crew.connOf(server) === "updating");
	// Reading the shared clock re-runs this each second; the time itself is read fresh (the clock's stamp is as old as its last tick).
	const seconds = $derived.by(() => {
		void clock.now;
		return retryInSeconds(server.retryAt, Date.now());
	});
</script>

{#if updating}
	<div class="srv" role="status" aria-busy="true">
		<Spinner size={20} />
		<p class="title">{m.crew_workspace_sidebar_updating({ server: label })}</p>
		<p class="why">{m.crew_workspace_sidebar_updating_back()}</p>
	</div>
{:else if unreachable}
	<div class="srv" role="status">
		<span class="badge" aria-hidden="true"><WifiOff size={16} /></span>
		<p class="title">
			{server.crewOff ? m.hostd_notice_crew_off() : m.crew_workspace_sidebar_cant_reach({ server: label })}
		</p>
		<!-- The tool's own words (ssh, hostd) are for whoever debugs it: folded, never the headline. -->
		{#if server.error && !server.crewOff}
			<details class="detail">
				<summary>{m.common_details()}</summary>
				<p class="why">{server.error}</p>
			</details>
		{/if}
		{#if !server.retrying && seconds !== undefined}
			<p class="why">{m.crew_workspace_sidebar_retrying_in({ seconds })}</p>
		{/if}
		<Button size="sm" loading={server.retrying} onclick={() => void crew.retryServer(server.key)}>
			{#snippet leading()}<RotateCw size={14} />{/snippet}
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
	/* A failed server is a state, not an empty column: a soft warning badge above its name. */
	.badge {
		display: grid;
		place-items: center;
		width: 32px;
		height: 32px;
		margin-bottom: 2px;
		border-radius: 999px;
		color: var(--ca-warning-main, var(--ca-text-secondary));
		background: color-mix(in oklab, var(--ca-warning-main, currentColor) 14%, transparent);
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
	.detail {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.detail summary {
		cursor: pointer;
	}
	.detail .why {
		margin-top: 4px;
		text-align: start;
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
