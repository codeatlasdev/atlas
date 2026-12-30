<!-- `ShipCard` as the changes panel holds it: what `changed` says moves with the git status. -->
<script lang="ts">
	import ShipCard from "#lib/components/ShipCard.svelte";

	let changed = $state("0");
	export const moved = () => (changed = `${Number(changed) + 1}`);
</script>

<ShipCard worktreeId="w" {changed} onran={async () => moved()} />
