<!--
  The kit's Select for a setting that is saved when it is chosen and can be refused (Full bypass declined, a server that
  says no): the field shows the choice at once and goes back to the saved value when `save` resolves false, with no
  error of its own (the row's own status says what happened).
-->
<script lang="ts">
	import { Select } from "@codeatlasdev/ui";
	import type { ComponentProps } from "svelte";

	let {
		value,
		save,
		...rest
	}: Omit<ComponentProps<typeof Select>, "value" | "onchange" | "onsave"> & {
		/** The saved value: the field follows it, and returns to it when a save is refused. */
		value: string;
		save: (value: string) => Promise<boolean> | boolean;
	} = $props();

	let shown = $state("");
	$effect(() => {
		shown = value;
	});

	async function change(next: string) {
		if (!(await save(next))) shown = value;
	}
</script>

<Select {...rest} bind:value={shown} onchange={(v) => void change(v)} />
