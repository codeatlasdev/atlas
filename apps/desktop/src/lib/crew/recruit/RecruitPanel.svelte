<script lang="ts">
	/** Placeholder: the recruit workstream's panel replaces this file on merge (same path, same props). */
	const props: {
		seed: { hostKey?: string; project?: { name: string; path: string }; agent?: string };
		onclose: () => void;
	} = $props();
</script>
