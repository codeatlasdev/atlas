<!-- Knowledge and audit of a crew server: what the organization remembers, what the crew did, and a rehearsal of a policy change.
     Only what the organization remembers is the owner's to change: reading the audit and previewing a change are any member's. -->
<script lang="ts">
	import CrewAuditCard from "#lib/crew/settings/CrewAuditCard.svelte";
	import DryRunCard from "#lib/crew/settings/DryRunCard.svelte";
	import KnowledgeCard from "#lib/crew/settings/KnowledgeCard.svelte";
	import Frozen from "#lib/crew/settings/serverPage/Frozen.svelte";

	let { hostKey, ownerOnly = null }: { hostKey: string; ownerOnly?: string | null } = $props();
</script>

<Frozen frozen={false} {ownerOnly}><KnowledgeCard {hostKey} /></Frozen>
<CrewAuditCard {hostKey} />
<DryRunCard {hostKey} />
