<!-- One line of a crewmate's memory: a draft that Escape gives back and that follows the memory while it is not edited. -->
<script lang="ts">
	import InlineField from "#lib/crew/profile/InlineField.svelte";
	import { syncField } from "#lib/crew/settings/autosave.ts";

	let { text, label, onchange }: { text: string; label: string; onchange: (text: string) => void } = $props();

	let value = $state("");
	let saved = $state("");
	$effect(() => {
		const next = syncField(value, saved, text);
		value = next.value;
		saved = next.saved;
	});
</script>

<InlineField
	bind:value
	{label}
	dirty={value !== saved}
	onsave={() => {
		const next = value.trim();
		if (next !== saved) onchange(next);
		else value = saved;
	}}
	onrevert={() => (value = saved)}
/>
