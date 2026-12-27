<script lang="ts">
	/**
	 * A crewmate's task terminal, inside the crewmate's own view: a header that names the crewmate, the task and the
	 * server, a way back to the chat, then the pty hostd runs the task in (history replayed, then live). The same
	 * terminal components the IDE uses for its panes; no IDE project, tab or sidebar is involved.
	 */
	import { Button, toast } from "@codeatlasdev/ui";
	import { ArrowLeft } from "@lucide/svelte";
	import { api, errText } from "#lib/api.ts";
	import GpuTerminal from "#lib/components/GpuTerminal.svelte";
	import Terminal from "#lib/components/Terminal.svelte";
	import PaneNotice from "#lib/components/panes/PaneNotice.svelte";
	import { useNativeTerminal } from "#lib/components/terminal/openFailure.ts";
	import type { PtySummary } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { gpu } from "#lib/stores/gpu.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let {
		pty,
		hostKey,
		crewmateName,
		task,
		serverName,
		taskLive,
		onback,
	}: {
		pty: PtySummary;
		hostKey: string;
		crewmateName: string;
		/** What the task was asked, in the person's words; empty when its record is not at hand. */
		task: string;
		serverName: string;
		/** The crewmate still runs the task this pty belongs to (hostd's word; the pty's own exit can arrive later). */
		taskLive: boolean;
		onback: () => void;
	} = $props();

	/** The task ended: the crewmate moved on, hostd said so when it listed the pty, or its exit event came while this was open. */
	const ended = $derived(!taskLive || !!pty.exited || pty.pty in ws.exited);
	const onLink = (url: string) => void api.openUrl(url).catch((e) => toast.error(errText(e)));
	/** Only this computer's terminals are native; a crew server's is xterm.js, like in an IDE pane. */
	const native = $derived(useNativeTerminal(gpu, hostKey !== ""));
	const title = $derived(task.split("\n", 1)[0].trim());
</script>

<div class="task-terminal" data-testid="crew-task-terminal" data-pty={pty.pty}>
	<div class="bar">
		<Button size="sm" variant="ghost" onclick={onback}>
			{#snippet leading()}<ArrowLeft size={14} aria-hidden="true" />{/snippet}
			{m.crew_chat_terminal_back()}
		</Button>
		<div class="what">
			<span class="name">{m.crew_chat_terminal_heading({ name: crewmateName })}</span>
			{#if title}<span class="task" {title}>{title}</span>{/if}
		</div>
		{#if serverName}<span class="server">{m.crew_chat_terminal_on_server({ server: serverName })}</span>{/if}
	</div>
	{#if ended}<PaneNotice>{m.crew_chat_terminal_ended()}</PaneNotice>{/if}
	<div class="body">
		{#key pty.pty}
			{#if native}
				<GpuTerminal tab={`crew-task:${pty.pty}`} pty={pty.pty} visible focused readonly={ended} {onLink} />
			{:else}
				<Terminal pty={pty.pty} visible focused readonly={ended} {onLink} />
			{/if}
		{/key}
	</div>
</div>

<style>
	.task-terminal {
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
	}

	.bar {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 6px 12px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		flex: none;
	}

	.what {
		display: flex;
		align-items: baseline;
		gap: 8px;
		min-width: 0;
		flex: 1;
	}

	.name {
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
		white-space: nowrap;
	}

	.task {
		font-size: 12px;
		color: var(--ca-text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.server {
		font-size: 12px;
		color: var(--ca-text-secondary);
		white-space: nowrap;
	}

	.body {
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
	}
</style>
