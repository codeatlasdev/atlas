<script lang="ts">
	/** A terminal whose picture stopped: nothing here ends the program, which is alive (#1573). */
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import PaneNotice from "./PaneNotice.svelte";

	let { onReload }: { onReload: () => void } = $props();
</script>

<PaneNotice>
	<span>{m.workbench_term_pane_view_stuck()}</span>
	<Button size="sm" onclick={onReload}>{m.workbench_term_pane_reload_view()}</Button>
</PaneNotice>
