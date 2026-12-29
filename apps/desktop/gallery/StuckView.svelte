<!-- A terminal whose picture stopped (#1573). -->
<script lang="ts">
	import StuckNotice from "#lib/components/panes/StuckNotice.svelte";

	let { onReload }: { onReload: () => void } = $props();
</script>

<StuckNotice {onReload} />
<StuckNotice />
<pre style="margin: 0; padding: 12px">$ bun test
…</pre>
