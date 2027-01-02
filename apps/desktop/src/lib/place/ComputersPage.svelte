<script lang="ts">
	/**
	 * Computers and servers: one card per machine that runs Atlas for this person. This computer and the others with the
	 * agents running on them, each crew server with who lives there, then the SSH hosts that are nothing else.
	 */
	import { onMount } from "svelte";
	import { Laptop, Server, Plug, Plus } from "@lucide/svelte";
	import { DropdownMenu, DropdownMenuItem, IconButton } from "@codeatlasdev/ui";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import ServerCard from "#lib/computers/ServerCard.svelte";
	import { followHosts, loadHosts } from "#lib/computers/sshHosts.svelte.ts";
	import ServerConnect from "#lib/place/ServerConnect.svelte";
	import Grow from "#lib/place/Grow.svelte";
	import MyComputers, { page as mine } from "#lib/place/MyComputers.svelte";
	import PendingSetup from "#lib/crew/onboarding/PendingSetup.svelte";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { dedupeBy } from "#lib/dedupe.ts";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";
	import Group from "#lib/settings/Group.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const servers = $derived(
		dedupeBy(
			crew.servers.filter((h) => h.key !== ""),
			(h) => h.key,
		),
	);
	const answering = $derived(servers.some((h) => crew.connOf(h) === "ok"));

	onMount(() => {
		void loadHosts();
		return followHosts();
	});

	let connecting = $state(false);
</script>

{#if connecting}
	<ServerConnect onclose={() => (connecting = false)} />
{/if}

<section class="computers" aria-labelledby="computers-title">
	<ViewHeader>
		{#snippet start()}
			<ShowSidebar />
			<h2 id="computers-title">{m.place_computers_title()}</h2>
		{/snippet}
		{#snippet end()}
			<DropdownMenu align="end">
				{#snippet triggerChild(props)}
					<IconButton {...props} variant="ghost" size="sm" aria-label={m.common_action_add()}>
						<Plus size={16} />
					</IconButton>
				{/snippet}
				<DropdownMenuItem onclick={() => (mine.addOpen = true)}>
					{#snippet icon()}<Laptop size={13} />{/snippet}
					{m.computers_add_mine()}
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => crewOnboarding.openAt("connect")}>
					{#snippet icon()}<Server size={13} />{/snippet}
					{m.crew_workspace_sidebar_footer_add_a_crew_server()}
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => (connecting = true)}>
					{#snippet icon()}<Plug size={13} />{/snippet}
					{m.place_computers_connect_ready()}
				</DropdownMenuItem>
			</DropdownMenu>
		{/snippet}
	</ViewHeader>
	<div class="body">
		<div class="column">
			<PendingSetup />
			<!-- The servers stand between the list and what is read later, which would push them down. -->
			<MyComputers>
				{#snippet children(onuse, onforget)}
					{#if servers.length}
						<Group title={m.crew_workspace_sidebar_footer_servers()}>
							{#each servers as h (h.key)}
								<ServerCard server={h} {onuse} {onforget} />
							{/each}
						</Group>
						<LazyOpen when={answering} load={() => import("#lib/crew/plan/FooterPlan.svelte")} />
					{/if}
				{/snippet}
			</MyComputers>
			<Grow servers={servers.length} />
		</div>
	</div>
</section>

<style>
	.computers {
		flex: 1;
		min-width: 0;
		min-height: 0;
		display: flex;
		flex-direction: column;
	}
	.body {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		/* A scrollbar that takes room (a mouse) never pushes the page aside when the lists arrive. */
		scrollbar-gutter: stable;
		padding: 12px 16px 24px;
	}
	.column {
		display: flex;
		flex-direction: column;
		gap: 12px;
		max-width: 848px;
		margin-inline: auto;
	}
</style>
