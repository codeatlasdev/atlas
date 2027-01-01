<!-- A server that already runs Atlas, added by its SSH address: nothing is installed on it. -->
<script lang="ts">
	import { Button, Dialog, TextField, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { onclose }: { onclose: () => void } = $props();

	let target = $state("");
	let name = $state("");
	let adding = $state(false);

	async function add(e: SubmitEvent) {
		e.preventDefault();
		const at = target.trim();
		if (!at || adding) return;
		adding = true;
		try {
			const as = name.trim() || at.split("@").pop() || at;
			await crew.addServer(at, as);
			marked("added").success(m.settings_agents_crew_added({ name: as }));
			onclose();
		} catch (err) {
			toast.error(errText(err));
		} finally {
			adding = false;
		}
	}
</script>

<Dialog
	open
	title={m.place_computers_connect_ready()}
	description={m.settings_agents_crew_target_description()}
	onOpenChange={(o) => !o && onclose()}
>
	<form onsubmit={add}>
		<!-- i18n-ignore: an example user@host, not prose -->
		<TextField
			label={m.settings_agents_crew_target()}
			hideLabel
			placeholder="atlas-crew@server"
			bind:value={target}
		/>
		<TextField
			label={m.settings_agents_crew_display_name()}
			hideLabel
			placeholder={m.settings_agents_crew_display_name_optional()}
			bind:value={name}
		/>
		<Button type="submit" size="sm" disabled={adding || !target.trim()}>
			{adding ? m.settings_agents_crew_adding() : m.common_action_add()}
		</Button>
	</form>
</Dialog>

<style>
	form {
		display: flex;
		flex-direction: column;
		gap: 8px;
		align-items: stretch;
	}
	form :global(.ca-btn) {
		align-self: flex-end;
	}
</style>
