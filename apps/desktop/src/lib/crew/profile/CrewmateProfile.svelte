<script lang="ts">
	/** Placeholder: the profile workstream's page replaces this file on merge (same path, same props). */
	const props: {
		hostKey: string;
		crewmateId: string;
		focus?: "name" | "role" | "look";
		onclose: () => void;
	} = $props();
</script>
