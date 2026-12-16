<!--
	What to do next with a task that did not finish (failed or cancelled): send it again, or take the request back into
	the message box to change it first. A task that finished has no "again": that would run it a second time with no
	question asked (a second pull request, a second deploy); its menu offers "Edit and resend" instead.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
	import { FOLDER_OUTSIDE } from "#lib/crew/budget.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import { openTaskTerminal, taskHasTerminal } from "./taskOutcome.ts";

	let {
		task: t,
		crewmate,
		hostKey,
		chat,
	}: { task: CrewmateTask; crewmate: Crewmate; hostKey: string; chat: ChatState } = $props();
</script>

<div class="actions">
	{#if t.error_code === FOLDER_OUTSIDE}
		<!-- Sending it again would fail the same way: the project is what has to change. -->
		<Button size="sm" onclick={() => crewNav.openProfile(hostKey, crewmate.id, "project")}>
			{m.crew_settings_project_change()}
		</Button>
	{:else}
		<Button size="sm" onclick={() => void chat.retryTask(t)}>{m.common_action_retry()}</Button>
	{/if}
	<Button size="sm" variant="ghost" onclick={() => void chat.editTask(t)}>
		{m.crew_live_edit_request()}
	</Button>
	{#if taskHasTerminal(crewmate, t)}
		<Button size="sm" variant="ghost" onclick={() => void openTaskTerminal(hostKey, crewmate, t)}>
			{m.crew_chat_task_message_open_terminal()}
		</Button>
	{/if}
</div>

<style>
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px;
		margin-top: 2px;
	}
</style>
