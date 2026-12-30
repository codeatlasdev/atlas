<script lang="ts">
	/** The spaces sidebar: pinned beside the content, or hidden and revealed from the window's left edge. */
	import Contain from "#lib/errors/Contain.svelte";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import Sidebar from "#lib/components/Sidebar.svelte";
	import DeleteDialog from "#lib/components/sidebar/DeleteDialog.svelte";
	import { discovery } from "#lib/stores/discovery.svelte.ts";
	import { identities } from "#lib/stores/identity.svelte.ts";
	import EdgePeek from "#lib/shell/EdgePeek.svelte";
	import { palettes } from "#lib/shell/palettes.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { docks } from "#lib/stores/docks.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { accent }: { accent?: string } = $props();
</script>

{#snippet sidebar()}
	<!-- Pinned, it runs to the window's top: the card stays below the traffic lights and the strip still drags. -->
	<Contain
		where="Sidebar"
		titlebar={docks.sidebar}
		title={m.shell_layout_sidebar_title()}
		hint={m.shell_layout_sidebar_hint()}
	>
		<Sidebar
			onJump={() => (palettes.jump = true)}
			onAgent={(id) => {
				store.selected = id;
				ws.select(id);
				void import("#lib/computers/startIn.ts").then(async ({ startIn }) => {
					const there = await startIn(id);
					if (there) await agents.launch(there, undefined, { ask: true });
				});
			}}
		/>
	</Contain>
{/snippet}

<!-- The column's width in the row, snapped: an animated width lays the whole content out on every frame. -->
<div class="sidebar-slot" class:hidden={!docks.sidebar} aria-hidden="true"></div>
<!-- The one sidebar. Pinned or peeking it is the same node, so its scroll, filter and commands stay. -->
<EdgePeek
	edge="left"
	size={260}
	label={m.shell_layout_sidebar_label()}
	pinned={docks.sidebar}
	active={!docks.sidebar}
	{accent}
>
	{@render sidebar()}
</EdgePeek>
<!-- Outside the panel: hidden, it would hide them too. -->
<DeleteDialog />
<LazyOpen when={!!identities.editing} load={() => import("#lib/components/IdentityDialog.svelte")} />
<LazyOpen when={discovery.open} load={() => import("#lib/components/sidebar/DiscoverDialog.svelte")} />
