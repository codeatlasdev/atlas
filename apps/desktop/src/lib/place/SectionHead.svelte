<script lang="ts">
	/** The title of one kind of thing in the open project; its "+" shows with the pointer or the keyboard on it. */
	import AddMenu from "#lib/place/AddMenu.svelte";
	import type { ProjectView } from "#lib/api.ts";
	import "#lib/shell/side/side.css";

	let {
		label,
		project,
		kind,
	}: { label: string; project: ProjectView; kind: "crewmate" | "work" | "person" } = $props();
</script>

<div class="head side-title side-head">
	<span>{label}</span>
	<span class="add"><AddMenu {project} {kind} /></span>
</div>

<style>
	.add {
		display: inline-flex;
		opacity: 0;
	}
	.head:hover .add,
	.head:focus-within .add,
	.add:has(:global([aria-expanded="true"])) {
		opacity: 1;
	}
</style>
