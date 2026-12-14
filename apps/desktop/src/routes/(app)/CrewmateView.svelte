<script lang="ts">
	/**
	 * CrewmateView: the chat with the selected crewmate. Header, then either the setup conversation (a new
	 * crewmate) or the task thread and composer. The parts live in lib/crew/chat; this wires them to the stores.
	 * Approval is inline in the thread; Telegram and Pair phone live in the settings dialog.
	 */
	import { onMount, untrack } from "svelte";
	import { clock } from "#lib/clock.svelte.ts";
	import { toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { hostCall } from "#lib/host.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { normalizeLook } from "#lib/crew/look.ts";
	import { firstUnreadIndex } from "#lib/crew/crewLogic.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { normalizeStep } from "#lib/crew/crewSetup.ts";
	import CrewmateSettingsDialog from "#lib/crew/settings/CrewmateSettingsDialog.svelte";
	import ChatHeader from "#lib/crew/chat/ChatHeader.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import Composer from "#lib/crew/chat/Composer.svelte";
	import ModePicker from "#lib/crew/chat/ModePicker.svelte";
	import ReadAloudToggle from "#lib/crew/chat/ReadAloudToggle.svelte";
	import SetupConversation from "#lib/crew/chat/SetupConversation.svelte";
	import { ChatState } from "#lib/crew/chat/chat.svelte.ts";
	import { voiceStatus } from "#lib/crew/voice/status.svelte.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const chat = new ChatState();

	let settingsOpen = $state(false);
	let now = $state(Date.now());
	/** Actual hostname of the local hostd, fetched on first selection of a local crewmate. */
	let localHostname = $state("");

	const crewmate = $derived(crew.selectedCrewmate);
	const tasks = $derived(crew.tasks);
	const hostKey = $derived(crew.selected?.hostKey ?? "");
	const hostOnline = $derived(crew.selected ? crew.serverOk(crew.selected.hostKey) : true);
	const serverName = $derived(crew.selected?.hostName ?? "");
	const status = $derived(crewmate ? crew.statusOf(hostKey, crewmate) : "active");
	/** Show actual hostname for local; server name label for remote. */
	const displayServerName = $derived(hostKey ? serverName : localHostname || serverName);
	const queuedCount = $derived(tasks.filter((t) => t.state === "queued").length);
	/** True when the most recent task has an ask card nobody answered or dismissed. */
	const hasPendingAsk = $derived(chat.hasPendingAsk(tasks));
	/** What the box says it is for, or why nothing can be typed. */
	const placeholder = $derived.by(() => {
		if (!crewmate) return "";
		if (status === "archived") return m.crew_status_archived_placeholder({ name: crewmate.name });
		if (!hostOnline)
			return serverName
				? m.crew_chat_header_server_offline({ server: serverName })
				: m.crew_chat_header_server_offline_unnamed();
		if (status === "paused") return m.crew_status_paused_placeholder({ name: crewmate.name });
		if (hasPendingAsk) return m.crew_workspace_crewmate_view_answer_placeholder();
		return m.crew_workspace_crewmate_view_message_placeholder({ name: crewmate.name });
	});
	const orderedTasks = $derived([...tasks].reverse()); // oldest first
	const unreadIdx = $derived(firstUnreadIndex(orderedTasks, crew.selectedLastSeen));

	const agentLabel = $derived(
		crewmate
			? (agents.list.find((a) => a.id === crewmate.agent)?.label ??
					builtinAgent(crewmate.agent)?.label ??
					crewmate.agent)
			: "",
	);
	/** Only with a real start: a task waiting for the user has none. */
	const runningStart = $derived(
		crewmate?.running_task ? tasks.find((t) => t.id === crewmate.running_task!.id)?.started_at : undefined,
	);

	/** IDE projects for the setup conversation's project question. */
	const ideProjects = $derived(
		ws.doc.worktrees.map((w) => ({ id: w.id, name: w.name, path: w.path, branch: w.branch ?? "" })),
	);
	const setupStep = $derived(normalizeStep(crewmate?.setup_step));

	// Reset approvedReqs when the selected crewmate changes; a dictation in flight belongs to the one it started
	// in (its audio goes to that crewmate's server), so it ends here and the microphone is released.
	$effect(() => {
		void crew.selected;
		chat.resetApprovals();
		// Untracked: `cancel` reads the session's state, which must not re-run (and cancel) this effect.
		untrack(() => {
			chat.dictation.cancel();
			// A reply being read belongs to the chat it came from.
			chat.speech.stop();
		});
	});

	// A reply that finishes while this chat is open is read aloud, when this device reads this crewmate's replies.
	$effect(() => {
		const list = crew.tasks;
		const loading = crew.tasksLoading;
		untrack(() => chat.onTasks(list, loading));
	});

	// The synthesizer and "any key or click stops it" belong to the chat's life.
	$effect(() => {
		void chat.speech.attach(window);
		return () => chat.speech.dispose();
	});

	// What the selected crew server can do with a voice: the microphone's state in the composer.
	$effect(() => {
		const key = hostKey;
		untrack(() => void voiceStatus.load(key));
	});

	// Fetch actual hostname for local host so header shows e.g. "Mac" not "This computer"
	$effect(() => {
		if (crew.selected && !crew.selected.hostKey) {
			hostCall<{ hostname: string }>("info")
				.then((r) => {
					localHostname = r.hostname;
				})
				.catch(() => {});
		}
	});

	onMount(() => clock.every(1000, () => (now = Date.now())));

	// Auto-scroll to bottom when new tasks arrive, if already at bottom
	$effect(() => {
		void orderedTasks.length;
		chat.followBottom();
	});

	// Opened from a Board card: scroll to that task once it is rendered, and flash it.
	$effect(() => {
		void crew.focusTask;
		void crew.tasksLoading;
		chat.focusRequestedTask(orderedTasks.map((t) => t.id));
	});

	// Auto-resume: when GitHub connects while a waiting_action connect_github task is parked
	$effect(() => {
		if (!hostKey) return;
		if (!githubCrew.statuses.get(hostKey)?.login) return;
		if (tasks.some((t) => t.state === "waiting_action" && t.action?.kind === "connect_github")) {
			void hostCall("crew_github_connect_resume", { host: hostKey });
		}
	});

	async function openTerminal() {
		if (!crewmate?.running_task?.pane || !crew.selected) return;
		const pty = crewmate.running_task.pane;
		const args = hostKey ? { pty, host: hostKey } : { pty };
		await hostCall("pty_attach", { ...args, replay: true, output: true }).catch((e) =>
			toast.error(errText(e)),
		);
	}

	async function cancelRunningTask() {
		if (!crewmate?.running_task) return;
		await crew.cancelTask(crewmate.running_task.id).catch((e) => toast.error(errText(e)));
	}

	/** Escape in an empty message box: a running task is stopped only after the person says so. */
	async function offerStop() {
		if (!crewmate?.running_task) return;
		const ok = await confirmDialog(m.crew_conv_stop_title({ name: crewmate.name }), {
			confirmLabel: m.crew_chat_header_stop(),
			destructive: true,
		});
		if (ok) await cancelRunningTask();
	}
</script>

<div class="crewmate-view">
	{#if !crewmate}
		<div class="empty">{m.crew_workspace_crewmate_view_empty()}</div>
	{:else}
		<ChatHeader
			{crewmate}
			{agentLabel}
			{runningStart}
			{now}
			{hostOnline}
			serverName={displayServerName}
			{status}
			sending={chat.sending}
			onsettings={() => (settingsOpen = true)}
			onterminal={() => void openTerminal()}
			onstop={() => void cancelRunningTask()}
		/>

		<!-- --crew: this crewmate's own colour, so your bubbles and the composer match the crewmate you're talking to. -->
		<div class="chat-col" style:--crew={normalizeLook(crewmate.look, crewmate.id).color}>
			{#if setupStep}
				<SetupConversation {crewmate} step={setupStep} {ideProjects} />
			{:else}
				<!-- The thread renders replies as markdown, which pulls in the parsers and every language pack: its
				     chunk loads when a chat opens, not at startup. The empty box keeps the composer where it goes. -->
				<Lazy
					load={() => import("#lib/crew/chat/ChatThread.svelte")}
					props={{
						tasks: orderedTasks,
						loading: crew.tasksLoading,
						crewmate,
						hostKey,
						chat,
						unreadIdx,
						now,
						onterminal: () => void openTerminal(),
					}}
				>
					{#snippet pending()}<div class="thread-pending" aria-hidden="true"></div>{/snippet}
				</Lazy>
				<Composer
					bind:value={chat.prompt}
					{placeholder}
					disabled={status === "archived" || !hostOnline}
					label={m.crew_workspace_crewmate_view_task_prompt_label()}
					hook="task"
					onstop={crewmate.running_task ? () => void offerStop() : undefined}
					onfiles={(files) => void chat.attach(files)}
					dictation={chat.dictation}
					dictationUnsupported={!!voiceStatus.loaded[hostKey] && !voiceStatus.of(hostKey)}
					images={chat.images}
					onremoveimage={(i) => chat.removeImage(i)}
					queued={queuedCount}
					onsend={() => void chat.send()}
				>
					{#snippet footer()}
						<span class="foot-controls"><ModePicker {crewmate} {hostKey} /><ReadAloudToggle {chat} /></span>
					{/snippet}
				</Composer>
			{/if}
		</div>

		<CrewmateSettingsDialog bind:open={settingsOpen} />
	{/if}
</div>

<style>
	.crewmate-view {
		display: flex;
		flex-direction: column;
		flex: 1;
		min-height: 0;
		overflow: hidden;
		background: var(--ca-surface-base);
		position: relative;
	}

	.empty {
		flex: 1;
		display: flex;
		align-items: center;
		justify-content: center;
		color: var(--ca-text-secondary);
		font-size: 14px;
	}

	.foot-controls {
		display: inline-flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 12px;
	}

	.thread-pending {
		flex: 1;
	}

	.chat-col {
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
		/* Like Grok: the thread uses the whole pane on a normal window and only centres (capped) once the pane
		   is much wider than a comfortable reading line, i.e. full screen. */
		max-width: 1120px;
		width: 100%;
		margin: 0 auto;
		position: relative;
	}
</style>
