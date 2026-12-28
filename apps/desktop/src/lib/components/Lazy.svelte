<script lang="ts" generics="P extends Record<string, unknown>">
	/**
	 * Renders a component whose module is fetched on first use, so heavy views (editor, diff, chat,
	 * charts) stay out of the startup bundle. Nothing is drawn until it arrives: the pane behind it
	 * is already themed, so there is no placeholder frame to flicker. Pass `import("…svelte")` as
	 * `load` and the component's props as `props`. A view that sits in a flex column and would shift
	 * its siblings while absent passes `pending`: an empty box of the final size, drawn until it arrives.
	 */
	import { untrack, type Component, type Snippet } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { messageOf } from "#lib/errors/report.ts";
	import { reloadWindow } from "#lib/shell/reload.ts";
	import PaneNotice from "./panes/PaneNotice.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		load,
		props,
		pending,
	}: { load: () => Promise<{ default: Component<P> }>; props: P; pending?: Snippet } = $props();

	// One import per instance: the loader is a fixed expression at the use site, and a fresh arrow
	// on every parent render must not restart the await (that would blank the view).
	let loaded = $state.raw(untrack(() => load()));
	let retried = false;
	/** A web view may keep a failed import failed: the second try starts the page over, and hostd keeps what runs. */
	function retry() {
		if (retried) return void reloadWindow();
		retried = true;
		loaded = load();
	}
</script>

{#await loaded}
	{@render pending?.()}
{:then mod}
	{@const View = mod.default}
	<View {...props} />
{:catch err}
	<PaneNotice>
		{m.workbench_lazy_load_failed({ error: messageOf(err) })}
		<Button size="sm" onclick={retry}>{m.common_action_retry()}</Button>
	</PaneNotice>
{/await}
