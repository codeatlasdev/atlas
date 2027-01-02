<script lang="ts">
	import { Button, Dialog } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";

	let { names, onanswer }: { names: string[]; onanswer: (choice: "keep" | "discard" | "cancel") => void } =
		$props();
</script>

<Dialog
	open
	onOpenChange={(o) => !o && onanswer("cancel")}
	title={m.shell_commands_unsaved_title()}
	description={m.shell_commands_unsaved_body({ names: names.join(", ") })}
	size="sm"
>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => onanswer("cancel")}>{m.common_action_cancel()}</Button>
		<!-- One loud button, the safe one: what loses work is quiet. -->
		<Button variant="ghost" tone="danger" onclick={() => onanswer("discard")}>
			{m.shell_commands_discard_changes()}
		</Button>
		<Button onclick={() => onanswer("keep")}>{m.workbench_loose_editor_keep_my_version()}</Button>
	{/snippet}
</Dialog>
