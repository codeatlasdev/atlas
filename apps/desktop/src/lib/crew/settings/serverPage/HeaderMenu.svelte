<!-- The "…" of a server's header: the crew's views, what is new in it and the tour. -->
<script lang="ts">
	import { DropdownMenu, DropdownMenuItem, DropdownMenuSeparator } from "@codeatlasdev/ui";
	import { CircleHelp, Columns3, Ellipsis, Network, Sparkles } from "@lucide/svelte";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { showView } from "#lib/crew/crewViews.ts";
	import { whatsNew } from "#lib/crew/whatsNew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
</script>

<DropdownMenu align="end">
	{#snippet triggerChild(props)}
		<button {...props} class="more" aria-label={m.crew_server_page_home_more()}>
			<Ellipsis size={16} aria-hidden="true" />
			{#if whatsNew.unseen}<span class="dot" aria-hidden="true"></span>{/if}
		</button>
	{/snippet}
	<DropdownMenuItem onclick={() => showView("board")}>
		{#snippet icon()}<Columns3 size={13} />{/snippet}
		{m.crew_workspace_view_bar_board()}
	</DropdownMenuItem>
	<DropdownMenuItem onclick={() => showView("organization")}>
		{#snippet icon()}<Network size={13} />{/snippet}
		{m.crew_org_title()}
	</DropdownMenuItem>
	<DropdownMenuSeparator />
	<DropdownMenuItem onclick={() => whatsNew.open()}>
		{#snippet icon()}<Sparkles size={13} />{/snippet}
		{m.crew_workspace_sidebar_footer_whats_new()}
	</DropdownMenuItem>
	<DropdownMenuItem onclick={() => crewOnboarding.openAt("intro")}>
		{#snippet icon()}<CircleHelp size={13} />{/snippet}
		{m.crew_workspace_sidebar_footer_help()}
	</DropdownMenuItem>
</DropdownMenu>
<LazyOpen when={whatsNew.pageOpen} load={() => import("#lib/crew/CrewNews.svelte")} />

<style>
	.more {
		position: relative;
		display: grid;
		place-items: center;
		width: 30px;
		height: 30px;
		padding: 0;
		border: 0;
		border-radius: 8px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.more:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.more:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.dot {
		position: absolute;
		top: 4px;
		right: 4px;
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--ca-brand-main);
	}
</style>
