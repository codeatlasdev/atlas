<script lang="ts">
	/** SidebarHeader — the sidebar's title band (window drag region, search and new-crewmate buttons beside the macOS traffic lights) and the compact view switcher below it. */
	import { Plus, Search } from "@lucide/svelte";
	import { Tooltip } from "@codeatlasdev/ui";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { palettes } from "#lib/shell/palettes.svelte.ts";
	import ViewSwitcher from "#lib/crew/ViewSwitcher.svelte";
	import BackToProjects from "#lib/crew/workspace/BackToProjects.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const search = $derived.by(() => {
		const key = shortcutFor("atlas::Jump");
		return key ? m.crew_workspace_sidebar_header_search({ key }) : m.common_action_search();
	});
	// While the recruit panel is open the button stays on the tab order and says why it does nothing (`aria-disabled`,
	// not `disabled`, which drops it from the tooltip and the focus).
	const recruitLabel = $derived(
		recruit.creating
			? m.crew_workspace_sidebar_header_recruit_open()
			: m.crew_workspace_sidebar_header_new_crewmate(),
	);
</script>

<!-- The first row is the title band (app.css `--window-pad` + `--title-row`, as the IDE sidebar's `.drag`): the window's
     drag region, the macOS traffic lights centred in its left end, search and add right-aligned clear of them. The
     views sit in the row below, never under the lights. -->
<div class="head" data-tauri-drag-region>
	<div class="band" data-tauri-drag-region>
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
	<div class="views"><ViewSwitcher compact /></div>
	<div class="back"><BackToProjects /></div>
</div>

<style>
	.head {
		flex: none;
		display: flex;
		flex-wrap: wrap;
		align-items: center;
	}
	.band {
		order: -1;
		flex: 1 0 100%;
		height: calc(var(--window-pad) + var(--title-row));
		box-sizing: border-box;
		padding: var(--window-pad) var(--side-gutter) 0;
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 4px;
	}
	.views {
		padding: 0 var(--side-gutter) 4px;
	}
	.back {
		flex: 1 0 100%;
		padding: 0 calc(var(--side-gutter) - 6px) 4px;
	}
	/* Windows and Linux: no traffic lights, so no band: one compact row, the views first and the buttons right. */
	:global(html.opaque-window) .head {
		flex-wrap: nowrap;
		justify-content: space-between;
		height: 44px;
		padding: 0 var(--side-gutter);
	}
	:global(html.opaque-window) .band {
		order: 1;
		flex: none;
		height: auto;
		padding: 0;
	}
	:global(html.opaque-window) .views {
		padding: 0;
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
	@media (prefers-reduced-motion: reduce) {
		.icon-btn-round {
			transition: none;
		}
	}
</style>
