<!-- A place that builds the composer's props again on every change of the conversation, as the project chat does. -->
<script lang="ts">
	import Composer from "../Composer.svelte";

	let sent = $state(0);
	const composer = $derived({ draftKey: "k", name: `after ${sent}`, onsend: () => void sent++ });
</script>

<Composer {...composer} />
