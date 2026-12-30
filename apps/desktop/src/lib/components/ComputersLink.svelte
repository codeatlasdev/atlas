<!-- Settings > Computers: the computers have one page of their own; this is the way there. -->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	function go() {
		updates.open = false;
		ws.view = "computers";
	}
</script>

<Group>
	<Row id="computers-link" label={m.place_computers_title()} description={m.computers_tab_description()}>
		<Button size="sm" onclick={go}>{m.common_action_open()}</Button>
	</Row>
</Group>
