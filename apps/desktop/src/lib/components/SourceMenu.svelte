<script lang="ts">
	/** The further git actions of the Changes panel: the "…" at the end of the branch line. */
	import { DropdownMenu, DropdownMenuItem } from "@codeatlasdev/ui";
	import { Ellipsis } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";

	let {
		busy,
		onamend,
		onrun,
		ondiff,
	}: {
		busy: boolean;
		onamend: () => void;
		onrun: (label: string, args: string[]) => void;
		ondiff: () => void;
	} = $props();

	async function forcePush() {
		const ok = await confirmDialog(m.git_commit_force_push_title(), {
			description: m.git_commit_force_push_body(),
			confirmLabel: m.git_commit_force_push_confirm(),
			destructive: true,
		});
		if (ok) onrun("push", ["push", "--force-with-lease"]);
	}
</script>

<DropdownMenu align="end">
	{#snippet triggerChild(props)}
		<button {...props} type="button" class="more" aria-label={m.git_source_control_more_actions()}>
			<Ellipsis size={14} />
		</button>
	{/snippet}
	<DropdownMenuItem disabled={busy} onclick={onamend}>
		{m.git_source_control_amend_last_commit()}
	</DropdownMenuItem>
	<DropdownMenuItem disabled={busy} onclick={() => onrun("pull", ["pull", "--rebase"])}>
		{m.git_source_control_pull_rebase()}
	</DropdownMenuItem>
	<DropdownMenuItem disabled={busy} onclick={() => onrun("push", ["push"])}>
		{m.git_source_control_push()}
	</DropdownMenuItem>
	<DropdownMenuItem variant="destructive" disabled={busy} onclick={forcePush}>
		{m.git_source_control_force_push_with_lease()}
	</DropdownMenuItem>
	<DropdownMenuItem onclick={ondiff}>
		{m.shell_commands_open_diff()}
	</DropdownMenuItem>
</DropdownMenu>

<style>
	.more {
		margin-left: auto;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 24px;
		height: 24px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.more:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
</style>
