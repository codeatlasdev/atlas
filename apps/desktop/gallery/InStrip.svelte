<!-- The foot of the sidebar at its usual width: the strip above Settings. -->
<script lang="ts">
	import SidebarFooter from "#lib/components/sidebar/SidebarFooter.svelte";
</script>

<div>
	<SidebarFooter />
</div>

<style>
	div {
		display: flex;
		flex-direction: column;
		justify-content: flex-end;
		width: 260px;
		height: 100vh;
	}
</style>
