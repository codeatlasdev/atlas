<script lang="ts">
	/** The switch at the top of the left dock: every panel shows it, so none of them is a dead end. */
	import { SegmentedControl } from "@codeatlasdev/ui";
	import { docks, showLeftPanel, type LeftPanel } from "#lib/stores/docks.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
</script>

<div class="tabs" data-tour="left-tabs">
	<SegmentedControl
		size="sm"
		fullWidth
		aria-label={m.shell_workbench_left_panel_aria()}
		value={docks.leftPanel}
		items={[
			{ value: "explorer", label: m.sidebar_loose_files_files() },
			{ value: "search", label: m.common_action_search() },
			{ value: "scm", label: m.shell_commands_changes() },
		]}
		onchange={(p) => showLeftPanel(p as LeftPanel)}
	/>
</div>

<style>
	.tabs {
		/* Three labels fit down to the narrowest dock (180 px), in Portuguese too. */
		--ca-seg-sm-item-padding-x: 3px;
		flex-shrink: 0;
		padding: 6px 4px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
</style>
