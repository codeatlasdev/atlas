<script lang="ts">
	/** The Panel reduced to which project it was given (PaneTree.test.ts). */
	let { project }: { project: { root: string } } = $props();
</script>

<div data-stub="panel">{project.root}</div>
