<script lang="ts" module>
	/** Mounted by the sidebar and by Settings > Workspaces (Crew mode has no sidebar): only the first shows it. */
	let hosts = $state<symbol[]>([]);
</script>

<script lang="ts">
	/** Confirmation for deleting worktrees (driven by `sidebar.deleteIds`); the body loads when first asked. */
	import { onMount } from "svelte";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import { sidebar } from "./state.svelte.ts";

	const me = Symbol();
	onMount(() => {
		hosts.push(me);
		return () => void hosts.splice(hosts.indexOf(me), 1);
	});
</script>

{#if hosts[0] === me}
	<LazyOpen when={sidebar.deleteIds.length > 0} load={() => import("./DeleteDialogBody.svelte")} />
{/if}
