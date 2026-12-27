<script lang="ts">
	/** Both sidebars side by side, so the shared parts can be seen to agree. */
	import CrewSidebar from "#lib/crew/workspace/CrewSidebar.svelte";
	import Sidebar from "#lib/components/Sidebar.svelte";
	import InApp from "./InApp.svelte";

	let { onJump }: { onJump: () => void } = $props();
</script>

<div class="pair">
	<div class="side"><Sidebar {onJump} /></div>
	<div class="side">
		<InApp part={CrewSidebar} onintegrations={() => {}} onsettings={() => {}} onhelp={() => {}} />
	</div>
</div>

<style>
	.pair {
		display: flex;
		width: 100%;
		height: 100%;
	}
	.side {
		display: flex;
		width: 260px;
		flex: none;
	}
	.side > :global(*) {
		flex: 1;
	}
</style>
