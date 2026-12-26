<script module lang="ts">
	import { ChatState } from "#lib/crew/chat/chat.svelte.ts";

	/** One for the app's life: the drafts and unsent messages outlive the view (Board, a profile, settings and back). */
	let kept: ChatState | undefined;
</script>

<script lang="ts">
	/**
	 * CrewmateView: the chat with the selected crewmate. Header, then either the setup conversation (a new
	 * crewmate) or the task thread and composer. The parts live in lib/crew/chat; this wires them to the stores.
	 * Approval is inline in the thread; Telegram, phones and every other setting live on the crewmate's profile.
	 */
	import { onMount, untrack } from "svelte";
	import { clock } from "#lib/clock.svelte.ts";
	import { hostCall } from "#lib/host.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { normalizeLook } from "#lib/crew/look.ts";
	import { hasRunningLiveAsk, unreadDividerIndex } from "#lib/crew/crewLogic.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import ChatHeader from "#lib/crew/chat/ChatHeader.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import Composer from "#lib/crew/chat/Composer.svelte";
	import ThreadSkeleton from "#lib/crew/chat/ThreadSkeleton.svelte";
	import { openTaskTerminal } from "#lib/crew/chat/taskOutcome.ts";
	import { taskTerminal } from "#lib/crew/terminal/taskTerminal.svelte.ts";
	import ModePicker from "#lib/crew/chat/ModePicker.svelte";
	import ReadOnlyToggle from "#lib/crew/chat/ReadOnlyToggle.svelte";
	import ReadAloudToggle from "#lib/crew/chat/ReadAloudToggle.svelte";
	import FinishSetup from "#lib/crew/recruit/FinishSetup.svelte";
	import { isShared } from "#lib/crew/chat/authors.ts";
	import { roomPresence } from "#lib/crew/chat/presence.svelte.ts";
	import { loadSharedPeople, sharedPeople } from "#lib/crew/people/people.svelte.ts";
	import { voiceStatus } from "#lib/crew/voice/status.svelte.ts";
	import { updatingServer } from "#lib/crew/workspace/updating.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const chat = kept ?? (kept = new ChatState());
	chat.reopen();

	let now = $state(Date.now());
	/** Actual hostname of the local hostd, fetched on first selection of a local crewmate. */
	let localHostname = $state("");

	const crewmate = $derived(crew.selectedCrewmate);
	const tasks = $derived(crew.tasks);
	const hostKey = $derived(crew.selected?.hostKey ?? "");
	const hostOnline = $derived(crew.selected ? crew.serverOk(crew.selected.hostKey) : true);
	const serverName = $derived(crew.selected?.hostName ?? "");
	/** A server being updated still takes a message: it is held and goes when the server is back. */
	const takesMessages = $derived(hostOnline || !!updatingServer(hostKey));
	/** Why tasks cannot be sent here: this computer's device on the server lacks the permission (`null`: it may try). */
	const cannotAct = $derived(crew.scopeReason(hostKey, "act"));
	const status = $derived(crewmate ? crew.statusOf(hostKey, crewmate) : "active");
	/** Show actual hostname for local; server name label for remote. */
	const displayServerName = $derived(hostKey ? serverName : localHostname || serverName);
	const queuedCount = $derived(tasks.filter((t) => t.state === "queued").length);
	/** True when the newest running task has an unanswered live ask that accepts free text. */
	const hasLiveAsk = $derived(hasRunningLiveAsk(tasks));
	/** What the box says it is for, or why nothing can be typed. */
	const placeholder = $derived.by(() => {
		if (!crewmate) return "";
		if (status === "archived") return m.crew_status_archived_placeholder({ name: crewmate.name });
		if (!takesMessages)
			return serverName
				? m.crew_chat_header_server_offline({ server: serverName })
				: m.crew_chat_header_server_offline_unnamed();
		if (cannotAct) return cannotAct;
		if (status === "paused") return m.crew_status_paused_placeholder({ name: crewmate.name });
		if (hasLiveAsk) return m.crew_workspace_crewmate_view_answer_placeholder();
		return m.crew_workspace_crewmate_view_message_placeholder({ name: crewmate.name });
	});
	const orderedTasks = $derived([...tasks].reverse()); // oldest first
	// What ChatThread shows as the first-task card (FirstTasks): nothing yet, loaded, nothing on its way.
	const firstTasks = $derived(
		tasks.length === 0 && chat.pending.length === 0 && !crew.tasksLoading && !crew.tasksError,
	);
	const unreadIdx = $derived(unreadDividerIndex(orderedTasks, crew.unreadMark));
	// The open chat is being read: what arrives in it is never left unread (no dot on its row, no divider next time).
	$effect(() => {
		const c = crewmate;
		if (c?.last?.ts) untrack(() => crew.markRead(hostKey, c.id));
	});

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

	// Reset approvedReqs when the selected crewmate changes; a dictation in flight belongs to the one it started
	// in (its audio goes to that crewmate's server), so it ends here and the microphone is released. What was typed
	// stays with the crewmate it was typed for, and the new thread opens at its end.
	$effect(() => {
		void crew.selected;
		chat.resetApprovals();
		// Untracked: `cancel` reads the session's state, which must not re-run (and cancel) this effect.
		untrack(() => {
			chat.dictation.cancel();
			chat.follow();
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

	// The people of this server: with more than one, the chat names who wrote what (#1316), and tells hostd it is open so the
	// others see a face in their header (and "typing" while a message is written). One person: nothing changes, nothing is sent.
	$effect(() => {
		const key = hostKey;
		untrack(() => void loadSharedPeople(key));
	});
	$effect(() => {
		const c = crewmate;
		const shared = isShared(sharedPeople(hostKey)?.people);
		if (!c || !shared || c.setup_step) return;
		return untrack(() => roomPresence.open(hostKey, c.id));
	});
	$effect(() => {
		if (chat.prompt.trim()) roomPresence.typing();
		else roomPresence.stoppedTyping();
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

	const runningId = $derived(crewmate?.running_task?.id);
	const stopping = $derived(chat.isStopping(runningId));

	function openTerminal() {
		const running = crewmate?.running_task;
		if (crewmate && running)
			void openTaskTerminal(hostKey, crewmate, { state: "running", pane: running.pane, id: running.id });
	}

	/** This crewmate's task terminal, when it is open: it takes the place of the chat until Back. */
	const terminal = $derived(crewmate ? taskTerminal.of(hostKey, crewmate.id) : null);
	// Another crewmate's chat never shows (or later brings back) this one's terminal.
	$effect(() => {
		if (taskTerminal.open && !terminal) taskTerminal.open = null;
	});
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
			{stopping}
			onterminal={openTerminal}
			onstop={() => void chat.stop()}
		/>

		<!-- --crew: this crewmate's own colour, so your bubbles and the composer match the crewmate you're talking to. -->
		{#if terminal}
			<!-- The terminal widgets (xterm.js, the native view) load when a terminal is first opened, not with the chat. -->
			<Lazy
				load={() => import("#lib/crew/terminal/TaskTerminalView.svelte")}
				props={{
					pty: terminal.pty,
					hostKey,
					crewmateName: crewmate.name,
					task: tasks.find((t) => t.id === terminal.taskId)?.prompt ?? "",
					serverName: displayServerName,
					taskLive: crewmate.running_task?.pane === terminal.pty.scope?.pane_key,
					onback: () => (taskTerminal.open = null),
				}}
			/>
		{:else}
			<div class="chat-col" style:--crew={normalizeLook(crewmate.look, crewmate.id).color}>
				{#if crewmate.setup_step}
					{#key crewmate.id}<FinishSetup {crewmate} {hostKey} />{/key}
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
						}}
					>
						{#snippet pending()}<div class="thread-pending"><ThreadSkeleton /></div>{/snippet}
					</Lazy>
					<!-- A crewmate with nothing yet shows its first tasks as a choice: no box to type in until "Other…". -->
					{#if !firstTasks || chat.writing}
						<Composer
							bind:value={chat.prompt}
							{placeholder}
							disabled={status === "archived" || !takesMessages || cannotAct !== null}
							label={m.crew_workspace_crewmate_view_task_prompt_label()}
							hook="task"
							working={crewmate.state === "working" || crewmate.state === "needs_you"}
							onstop={crewmate.running_task ? () => void chat.stop() : undefined}
							{stopping}
							onfiles={(files) => void chat.attach(files)}
							dictation={chat.dictation}
							dictationUnsupported={!!voiceStatus.loaded[hostKey] && !voiceStatus.of(hostKey)}
							images={chat.images}
							onremoveimage={(i) => chat.removeImage(i)}
							following={chat.followUp?.label}
							onunfollow={() => (chat.followUp = null)}
							queued={queuedCount}
							onsend={() => void chat.send()}
						>
							{#snippet footer()}
								<span class="foot-controls">
									<ModePicker {crewmate} {hostKey} /><ReadOnlyToggle {chat} /><ReadAloudToggle {chat} />
								</span>
							{/snippet}
						</Composer>
					{/if}
				{/if}
			</div>
		{/if}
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

	/* Mode, Read-only and Read aloud sit side by side: one height and one text size. */
	.foot-controls :global(:is(.chip, .ca-chip, .toggle)) {
		box-sizing: border-box;
		height: 24px;
		font-size: 12px;
	}

	/* Where the thread goes while its code loads: the same inset as the thread, so the skeleton does not jump. */
	.thread-pending {
		flex: 1;
		min-height: 0;
		overflow: hidden;
		padding: 20px clamp(24px, 5%, 64px) 8px;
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
