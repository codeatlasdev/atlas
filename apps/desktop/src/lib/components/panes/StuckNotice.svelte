<script lang="ts">
	/**
	 * A terminal whose picture stopped (with `onReload`), whose program (or `host`) is not taking the keyboard, or
	 * whose waiting input a restart lost (`lost`): nothing here ends the program, which is alive (#1573).
	 */
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import PaneNotice from "./PaneNotice.svelte";

	let {
		onReload,
		host = false,
		lost = false,
	}: { onReload?: () => void; host?: boolean; lost?: boolean } = $props();
</script>

<PaneNotice>
	{#if onReload}
		<span>{m.workbench_term_pane_view_stuck()}</span>
		<Button size="sm" onclick={onReload}>{m.workbench_term_pane_reload_view()}</Button>
	{:else}
		<span role="status"
			>{lost
				? m.workbench_term_pane_input_lost()
				: host
					? m.workbench_term_pane_input_host()
					: m.workbench_term_pane_input_waiting()}</span
		>
	{/if}
</PaneNotice>
