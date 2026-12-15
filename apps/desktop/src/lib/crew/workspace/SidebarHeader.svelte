<script lang="ts">
	/** SidebarHeader — the sidebar's window drag band, the view switcher and the search / new-crewmate buttons. */
	import { Plus, Search } from "@lucide/svelte";
	import { Tooltip } from "@codeatlasdev/ui";
	import { kbd } from "#lib/keys.ts";
	import { palettes } from "#lib/shell/palettes.svelte.ts";
	import ViewSwitcher from "#lib/crew/ViewSwitcher.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const search = $derived(m.crew_workspace_sidebar_header_search({ key: kbd("cmd-k") }));
	// While the recruit panel is open the button stays on the tab order and says why it does nothing (`aria-disabled`,
	// not `disabled`, which drops it from the tooltip and the focus).
	const recruitLabel = $derived(
		recruit.creating
			? m.crew_workspace_sidebar_header_recruit_open()
			: m.crew_workspace_sidebar_header_new_crewmate(),
	);
</script>

<!-- Drag region -->
<div class="col-drag" data-tauri-drag-region aria-hidden="true"></div>

<!-- Top bar: the views, search and add -->
<div class="top-bar">
	<ViewSwitcher compact />
	<span class="spacer"></span>
	<Tooltip content={search} side="bottom" delay={300}>
		{#snippet triggerChild(props)}
			<button {...props} class="icon-btn-round" onclick={() => (palettes.crew = true)} aria-label={search}>
				<Search size={16} />
			</button>
		{/snippet}
	</Tooltip>
	<Tooltip content={recruitLabel} side="bottom" delay={300}>
		{#snippet triggerChild(props)}
			<button
				{...props}
				class="icon-btn-round"
				class:inactive={recruit.creating}
				onclick={() => {
					if (!recruit.creating) void recruit.start();
				}}
				aria-label={recruitLabel}
				aria-disabled={recruit.creating}
			>
				<Plus size={16} />
			</button>
		{/snippet}
	</Tooltip>
</div>

<style>
	/* Drag region at top */
	.col-drag {
		height: 12px;
		flex: none;
	}

	/* Top bar */
	.top-bar {
		display: flex;
		align-items: center;
		justify-content: flex-start;
		gap: 4px;
		padding: 4px var(--side-gutter);
		flex: none;
	}

	.icon-btn-round {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 36px;
		height: 36px;
		border-radius: 50%;
		border: none;
		background: var(--ca-surface-raised, var(--ca-vibrancy-fill));
		color: var(--ca-text-secondary);
		cursor: default;
		flex: none;
		transition: background 150ms;
		padding: 0;
	}
	.icon-btn-round:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.icon-btn-round.inactive {
		opacity: 0.4;
	}
	.spacer {
		flex: 1;
	}
</style>
