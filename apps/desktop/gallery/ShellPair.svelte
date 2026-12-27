<script lang="ts">
	/** Both sidebars side by side, so the shared parts can be seen to agree. */
	import CrewSidebar from "#lib/crew/workspace/CrewSidebar.svelte";
	import Sidebar from "#lib/components/Sidebar.svelte";
</script>

<div class="pair">
	<div class="side"><Sidebar /></div>
	<div class="side"><CrewSidebar onintegrations={() => {}} onsettings={() => {}} onhelp={() => {}} /></div>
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
