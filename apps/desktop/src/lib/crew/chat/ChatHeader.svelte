<script lang="ts">
	/**
	 * ChatHeader — who you are talking to and what it is doing, in the same presence vocabulary as the sidebar and the
	 * board, in the order of every header of the main column (who, its state, then actions, notifications among them).
	 * The pill opens the crewmate's profile; its "…" is the crewmate's one menu (also on right-click). From the
	 * moment a message is sent the face nods and the header says "Starting…" until the task exists, then the work;
	 * with no sign of the run for 10 seconds it says it is still starting, never silent. Terminal / Stop show while a
	 * task runs, and the offline banner of its crew server.
	 */
	import BackButton from "#lib/shell/BackButton.svelte";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";
	import { untrack } from "svelte";
	import { Square, Terminal, TriangleAlert } from "@lucide/svelte";
	import { ContextMenu, Spinner } from "@codeatlasdev/ui";
	import { updatingServer } from "#lib/crew/workspace/updating.svelte.ts";
	import type { Crewmate, CrewmateStatus } from "#lib/crew.ts";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import ModeBadge from "./ModeBadge.svelte";
	import { modeOf } from "#lib/crew/permissionMode.ts";
	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { crewLife } from "#lib/crew/life.svelte.ts";
	import { crewFace } from "#lib/crew/status/crewFace.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import { STILL_STARTING_MS } from "#lib/crew/status/presence.ts";
	import PresenceChip from "#lib/crew/status/PresenceChip.svelte";
	import CrewmateMenuItems from "#lib/crew/workspace/CrewmateMenuItems.svelte";
	import CrewmateMore from "#lib/crew/workspace/CrewmateMore.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { sharedPeople } from "#lib/crew/people/people.svelte.ts";
	import { isShared } from "./authors.ts";
	import PresenceFaces from "./PresenceFaces.svelte";
	import NotificationsBell from "#lib/shell/NotificationsBell.svelte";
	import { roomPresence } from "./presence.svelte.ts";
	import { fmtElapsed } from "./taskView.ts";
	import { taskHasTerminal } from "./taskOutcome.ts";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		crewmate: Crewmate;
		/** Label of the engine shown while idle ("Claude Code"). */
		agentLabel: string;
		/** `started_at` (ms) of the running task, when it has one. */
		runningStart?: number;
		/** Ticking clock (ms) so the elapsed time moves. */
		now: number;
		hostOnline: boolean;
		serverName: string;
		/** Standing of the crewmate (already gated on the server's capability). */
		status?: CrewmateStatus;
		/** True from the moment the person sends until the task exists. */
		sending?: boolean;
		/** A Stop is under way: the button says so and cannot be pressed again. */
		stopping?: boolean;
		onterminal: () => void;
		onstop: () => void;
	}

	let {
		crewmate,
		agentLabel,
		runningStart,
		now,
		hostOnline,
		serverName,
		status = "active",
		sending = false,
		stopping = false,
		onterminal,
		onstop,
	}: Props = $props();

	const hostKey = $derived(crew.selected?.hostKey ?? "");
	const updating = $derived(updatingServer(hostKey));
	/** Who else has this chat open (#1316): only on a server with several people. */
	const people = $derived(sharedPeople(hostKey)?.people ?? null);
	const here = $derived(isShared(people) ? (roomPresence.rooms[crewmate.id] ?? []) : []);

	// The face answers the send within a moment: the crewmate's send signal goes up (its sidebar row nods too), and when
	// it began is kept to tell a slow start.
	let sentAt = $state(0);
	$effect(() => {
		if (!sending) return;
		untrack(() => crewLife.ack(crewmateKey(hostKey, crewmate.id)));
		sentAt = Date.now();
	});

	/** The run of the running task has said nothing yet, on a server that sends run events. */
	const runSilent = $derived(
		crewmate.state === "working" &&
			crew.servers.find((h) => h.key === hostKey)?.runCap === true &&
			!crew.runs.has(crewmate.running_task?.id ?? "") &&
			runningStart !== undefined &&
			now - runningStart > STILL_STARTING_MS,
	);
	const starting = $derived<false | "starting" | "slow">(
		sending ? (now - sentAt > STILL_STARTING_MS ? "slow" : "starting") : runSilent ? "slow" : false,
	);
	const live = $derived(crewPresence(hostKey, crewmate, { now, starting }));
	const presence = $derived(live.presence);

	const face = $derived(crewFace(hostKey, crewmate, presence, { sending }));
	/** Time on the running task, only with a real start: a task waiting for the user has none, and `now - 0` showed the minutes since 1970. */
	const elapsed = $derived(runningStart ? fmtElapsed(now - runningStart) : undefined);
</script>

<ContextMenu focusable={false}>
	{#snippet menu()}<CrewmateMenuItems {hostKey} {crewmate} />{/snippet}
	<div class="header" data-tauri-drag-region>
		<ShowSidebar />
		<BackButton />
		<button
			class="header-pill"
			onclick={() => crewNav.openProfile(hostKey, crewmate.id)}
			aria-label={m.crew_nav_header_open_profile({ name: crewmate.name })}
		>
			<CrewmateFace
				seed={crewmate.id}
				look={crewmate.look}
				state={face.state}
				size={30}
				lively
				ack={face.ack}
				cheer={face.cheer}
			/>
			<span class="pill-text">
				<span class="pill-name">
					{crewmate.name}
					{#if status === "unknown"}
						<span class="status-tag">{m.crew_unknown_update()}</span>
					{/if}
				</span>
				<span class="pill-status">
					{#if presence.kind === "idle"}
						<span class="pill-engine">{agentLabel}</span>
					{:else}
						<PresenceChip {presence} step={live.step} {elapsed} quietIdle={false} />
					{/if}
					<!-- "Ask" is the normal mode, and the composer says it: only the others are marked here. -->
					{#if modeOf(crewmate) !== "ask"}<ModeBadge mode={modeOf(crewmate)} size={11} />{/if}
				</span>
			</span>
		</button>
		<div class="header-here"><PresenceFaces {here} {people} /></div>
		<div class="header-right" data-side="header-actions">
			<NotificationsBell />
			<!-- Shown only while there is a task to watch or stop. -->
			{#if crewmate.running_task}
				<!-- A headless engine has no terminal at all (no button); a terminal task that has not started its pty yet says so. -->
				{#if !crewmate.engine}
					{@const live = taskHasTerminal(crewmate, { state: "running", pane: crewmate.running_task.pane })}
					<button
						class="head-btn"
						disabled={!live}
						onclick={onterminal}
						aria-label={m.crew_chat_header_terminal()}
						title={live ? m.crew_chat_header_watch_in_a_terminal() : m.crew_chat_header_terminal_starting()}
					>
						<Terminal size={15} aria-hidden="true" />
					</button>
				{/if}
				<button
					class="head-btn danger"
					disabled={stopping}
					aria-busy={stopping}
					onclick={onstop}
					aria-label={stopping ? m.crew_chat_header_stopping() : m.crew_chat_header_stop()}
					title={m.crew_chat_header_stop_the_current_task()}
				>
					{#if stopping}<Spinner size={13} />{:else}<Square
							size={12}
							fill="currentColor"
							aria-hidden="true"
						/>{/if}
				</button>
			{/if}
			<CrewmateMore {hostKey} {crewmate} />
		</div>
	</div>
</ContextMenu>

{#if updating}
	<div class="offline-banner updating" role="status">
		<Spinner size={12} />
		{m.crew_workspace_sidebar_updating({ server: updating })}
	</div>
{:else if !hostOnline}
	<div class="offline-banner" role="alert">
		<TriangleAlert size={14} aria-hidden="true" />
		{serverName
			? m.crew_chat_header_server_offline({ server: serverName })
			: m.crew_chat_header_server_offline_unnamed()}
	</div>
{/if}

<style>
	.header {
		flex: none;
		display: flex;
		align-items: center;
		gap: 8px;
		box-sizing: content-box;
		padding: var(--title-pad) 12px 0;
		min-height: 40px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	:global(html.opaque-window) .header {
		padding-top: 0;
	}
	:global(html.custom-chrome) .header {
		padding-right: max(16px, var(--caption-controls, 0px));
	}
	.header-pill {
		display: flex;
		align-items: center;
		gap: 10px;
		background: none;
		border: none;
		border-radius: 12px;
		padding: 2px 10px 2px 4px;
		color: var(--ca-text-primary);
		cursor: default;
		transition: background 120ms;
		text-align: left;
	}
	.header-pill:hover,
	.header-pill:focus-visible {
		background: var(--ca-vibrancy-fill);
		outline: none;
	}
	.pill-text {
		display: flex;
		flex-direction: column;
		line-height: 1.2;
		min-width: 0;
	}
	.pill-name {
		font-size: 14px;
		font-weight: 600;
	}
	.status-tag {
		margin-left: 6px;
		font-size: 10.5px;
		font-weight: 500;
		color: var(--ca-text-secondary);
		background: color-mix(in oklab, var(--ca-outline-subtle) 60%, transparent);
	}
	.pill-status {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.pill-engine {
		line-height: 1.4;
	}
	.pill-status :global(.mode-badge) {
		margin-left: 6px;
		padding-left: 8px;
		border-left: 0.5px solid var(--ca-outline-subtle);
	}
	.header-here {
		flex: 1;
		min-width: 0;
		display: flex;
		align-items: center;
		overflow: hidden;
	}
	.header-right {
		flex: none;
		display: flex;
		align-items: center;
		gap: 6px;
	}
	.head-btn {
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		padding: 0;
		border: 0;
		border-radius: 8px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.head-btn:disabled {
		opacity: 0.6;
	}
	.head-btn:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.head-btn.danger:hover:not(:disabled) {
		color: var(--ca-semantic-error);
	}
	.offline-banner.updating {
		color: var(--ca-text-secondary);
		background: var(--ca-surface-raised, transparent);
	}
	.offline-banner {
		flex: none;
		padding: 6px 16px;
		font-size: 12px;
		background: color-mix(in oklab, var(--ca-semantic-warning) 12%, var(--ca-surface-base));
		color: color-mix(in oklab, var(--ca-semantic-warning) 80%, var(--ca-text-primary));
		border-bottom: 0.5px solid color-mix(in oklab, var(--ca-semantic-warning) 25%, transparent);
	}
</style>
