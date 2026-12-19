<!-- Knowledge and audit of a crew server: what the organization remembers, what the crew did, and a rehearsal of a policy change. -->
<script lang="ts">
	import CrewAuditCard from "#lib/crew/settings/CrewAuditCard.svelte";
	import DryRunCard from "#lib/crew/settings/DryRunCard.svelte";
	import KnowledgeCard from "#lib/crew/settings/KnowledgeCard.svelte";

	let { hostKey }: { hostKey: string } = $props();
</script>

<KnowledgeCard {hostKey} />
<CrewAuditCard {hostKey} />
<DryRunCard {hostKey} />
