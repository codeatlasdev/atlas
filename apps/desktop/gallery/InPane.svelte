<!-- A part of a settings page, with the pane's own padding around it. -->
<script lang="ts">
	import type { Component } from "svelte";

	let { part: Part, ...props }: { part: Component<any> } = $props();
</script>

<div class="pane"><Part {...props} /></div>

<style>
	.pane {
		display: flex;
		flex-direction: column;
		gap: 14px;
		width: 100%;
		box-sizing: border-box;
		max-width: 780px;
		margin: 0 auto;
		padding: 16px 20px;
	}
</style>
