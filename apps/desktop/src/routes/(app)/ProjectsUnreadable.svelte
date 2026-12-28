<!-- The list of projects could not be read. Its code and the kit's alert are not part of a start that works. -->
<script lang="ts">
	import { Alert, Button } from "@codeatlasdev/ui";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { error }: { error: string } = $props();
</script>

<Alert severity="error" title={m.shell_home_no_project_error_title()}>
	<div class="err">
		<span>{error}</span>
		<Button size="sm" variant="glass" onclick={() => store.refresh()}>
			{m.shell_home_no_project_retry()}
		</Button>
	</div>
</Alert>

<style>
	.err {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 8px;
		max-width: 520px;
		overflow-wrap: anywhere;
		user-select: text;
	}
</style>
