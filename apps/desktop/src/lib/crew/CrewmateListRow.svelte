<script lang="ts">
	/**
	 * CrewmateListRow: one crewmate in the sidebar. The face with its presence dot, the name, what it is doing (the
	 * live step while it works) and the unread dot. Its menu is the crewmate's one menu (`CrewmateMenuItems`): the "…"
	 * button (a real button, visible on hover and on focus) and a right-click or Shift+F10 on the row.
	 */
	import { crew, type Crewmate } from "#lib/stores/crew.svelte.ts";
	import { planHigh } from "#lib/crew/plan/plan.svelte.ts";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { roleTag, previewIcon } from "#lib/crew/crewLogic.ts";
	import { plainText } from "#lib/plainText.ts";
	import { rowIn } from "#lib/crew/motion.ts";
	import { Check, CircleX, TriangleAlert } from "@lucide/svelte";
	import { ContextMenu } from "@codeatlasdev/ui";
	import { crewItem } from "#lib/folders/folders.svelte.ts";
	import ModeBadge from "#lib/crew/chat/ModeBadge.svelte";
	import { modeOf } from "#lib/crew/permissionMode.ts";
	import { crewFace } from "#lib/crew/status/crewFace.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import PresenceChip from "#lib/crew/status/PresenceChip.svelte";
	import CrewmateMenuItems from "#lib/crew/workspace/CrewmateMenuItems.svelte";
	import CrewmateMore from "#lib/crew/workspace/CrewmateMore.svelte";
	import { useNow } from "#lib/clock.svelte.ts";
	import { dateTime, relativeTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import "#lib/shell/side/side.css";

	let {
		hostKey = "",
		crewmate,
		active = false,
		unread = false,
		compact = false,
		onclick,
		root,
	}: {
		/** The crew server it lives on: a crewmate id is only unique per server. */
		hostKey?: string;
		crewmate: Crewmate;
		active?: boolean;
		unread?: boolean;
		/** One line: the small face, the name and one word of what it is doing (the participants of a project). */
		compact?: boolean;
		onclick?: () => void;
		/** The project whose folders this row can go into. */
		root?: string | undefined;
	} = $props();

	const folder = $derived(root ? { root, item: crewItem(hostKey, crewmate.id) } : undefined);

	/** The pointer is on this row: its face is the one looked at. */
	let hovered = $state(false);

	// The clock that lets a crewmate that went quiet turn stale without any event arriving.
	useNow(30_000);
	const live = $derived(crewPresence(hostKey, crewmate));
	const presence = $derived(live.presence);

	const face = $derived(crewFace(hostKey, crewmate, presence));

	const tag = $derived(roleTag(crewmate.role));
	const plan = $derived(planHigh(hostKey, crewmate.id));
	const icon = $derived(previewIcon(crewmate.last, crewmate.state));
	const isWorking = $derived(crewmate.state === "working");
	const isOffline = $derived(presence.kind === "offline");
	/** Last-seen relative time for offline crewmates, e.g. "2h ago". */
	const lastSeenText = $derived(
		isOffline && crewmate.last?.ts
			? m.crew_workspace_row_last_task({ time: relativeTime(crewmate.last.ts) })
			: null,
	);
	/** Kinds the row says in words; working and idle are the face, the dot and the preview. */
	const tagged = $derived(
		[
			"needs_you",
			"paused",
			"archived",
			"failed",
			"stale",
			"offline",
			"updating",
			"queued",
			"unknown",
		].includes(presence.kind),
	);

	/** `ts` in milliseconds: `parseCrewList` already turned hostd's seconds into the store's unit. */
	function fmtTime(ts?: number): string {
		if (!ts) return "";
		const d = new Date(ts);
		const now = new Date();
		if (d.toDateString() === now.toDateString()) {
			return dateTime(d, { hour: "2-digit", minute: "2-digit" });
		}
		return dateTime(d, { month: "short", day: "numeric" });
	}
</script>

<ContextMenu focusable={false}>
	{#snippet menu()}<CrewmateMenuItems {hostKey} {crewmate} {folder} />{/snippet}
	<div
		class="row-wrap side-row"
		class:compact
		data-on={active || undefined}
		class:active
		class:unread
		class:archived={presence.kind === "archived"}
		class:offline={isOffline}
		in:rowIn
	>
		<!-- The pointer on a row reads its conversation ahead, so opening it shows the chat at once. -->
		<button
			class="row"
			class:active
			class:unread
			{onclick}
			onpointerenter={() => {
				hovered = true;
				void crew.prefetchTasks(hostKey, crewmate.id);
			}}
			onpointerleave={() => (hovered = false)}
			onfocus={() => void crew.prefetchTasks(hostKey, crewmate.id)}
			aria-current={active ? "page" : undefined}
		>
			<!-- Avatar with presence dot -->
			<div class="avatar-wrap">
				<!-- The crewmate works in plain sight: its face scans while working, hops when it needs you, dozes offline. -->
				<CrewmateFace
					seed={crewmate.id}
					look={crewmate.look}
					state={face.state}
					size={compact ? 20 : 32}
					ack={face.ack}
					cheer={face.cheer}
					lively={hovered}
				/>
				<span class="presence"><PresenceChip variant="dot" {presence} step={live.step} /></span>
			</div>

			<div class="row-body">
				{#if compact}
					<div class="row-top">
						<span class="name" class:bold={unread}>{crewmate.name}</span>
						{#if crewmate.state === "needs_you"}
							<span class="word asked">{m.place_asked()}</span>
						{:else}
							<span class="word">{(isWorking ? live.step : null) ?? lastSeenText ?? tag ?? ""}</span>
						{/if}
					</div>
				{:else}
					<div class="row-top">
						<span class="name" class:bold={unread}>{crewmate.name}</span>
						{#if tag}
							<span class="role-tag">{tag}</span>
						{/if}
						{#if crewmate.over_budget}
							<span class="status-tag" data-status="over-budget">{m.crew_budget_over()}</span>
						{/if}
						{#if tagged}
							<PresenceChip {presence} step={live.step} />
						{/if}
						{#if plan}
							<span
								class="plan-dot"
								role="img"
								title={m.crew_accounts_plan_high({ pct: plan })}
								aria-label={m.crew_accounts_plan_high({ pct: plan })}
							></span>
						{/if}
						<span class="time">{fmtTime(crewmate.last?.ts)}</span>
					</div>
					<div class="row-bottom">
						{#if isWorking}
							<span class="preview crew-shimmer">{live.step ?? m.crew_workspace_status_working()}</span>
						{:else if lastSeenText}
							<span class="preview">{lastSeenText}</span>
						{:else}
							{#if icon}
								<span class="preview-icon" aria-hidden="true">
									{#if icon === "needs_you"}
										<TriangleAlert size={11} />
									{:else if icon === "done"}
										<Check size={11} />
									{:else if icon === "failed"}
										<CircleX size={11} />
									{/if}
								</span>
							{/if}
							<span class="preview" class:bold={unread}>
								{(crewmate.last?.text && plainText(crewmate.last.text)) ??
									(crewmate.role
										? (tag && crewmate.role.startsWith(tag + ":")
												? crewmate.role.slice(tag.length + 1).trimStart()
												: crewmate.role
											).slice(0, 80)
										: "")}
							</span>
						{/if}
						<!-- "Ask" is the normal mode: a mark on every row would say nothing. -->
						{#if modeOf(crewmate) !== "ask"}<ModeBadge
								mode={modeOf(crewmate)}
								showLabel={false}
								size={11}
							/>{/if}
						{#if unread}
							<span class="unread-badge" aria-label={m.crew_workspace_crewmate_list_row_unread_messages()}
							></span>
						{/if}
					</div>
				{/if}
			</div>
		</button>

		<div class="menu-wrap">
			<CrewmateMore {hostKey} {crewmate} {folder} shortcut={active} />
		</div>
	</div>
</ContextMenu>

<style>
	.row-wrap {
		position: relative;
		display: flex;
		align-items: center;
		margin: 0 var(--side-hit) 1px;
	}

	.row {
		flex: 1;
		min-width: 0;
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 7px calc(var(--side-gutter) - var(--side-hit));
		text-align: left;
		background: none;
		border: none;
		border-radius: 8px;
		cursor: default;
	}

	/* Avatar wrapper with presence badge. The globe is drawn inset in its box: pull the box out so the drawing, not
	   the box, sits on the sidebar's gutter. */
	.avatar-wrap {
		position: relative;
		flex: none;
		width: 32px;
		height: 32px;
		margin-left: calc(-32px * var(--face-pad));
	}

	/* Presence dot: bottom-right of avatar, ring cut in sidebar color */
	.presence {
		position: absolute;
		bottom: -2px;
		right: -2px;
		display: flex;
	}

	.row-body {
		flex: 1;
		min-width: 0;
	}

	.row-top {
		display: flex;
		align-items: baseline;
		gap: 4px;
		margin-bottom: 1px;
	}

	.name {
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
		flex: none;
		max-width: 100px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.name.bold {
		font-weight: 700;
	}

	.role-tag {
		font-size: 10px;
		font-weight: 500;
		color: var(--ca-text-secondary);
		background: color-mix(in oklab, var(--ca-outline-subtle) 60%, transparent);
		border-radius: 10px;
		padding: 1px 5px;
		white-space: nowrap;
		flex: none;
		max-width: 120px;
		overflow: hidden;
		text-overflow: ellipsis;
	}

	/* An archived crewmate stays listed, dimmed. */
	.row-wrap.archived .row {
		opacity: 0.55;
	}
	/* An offline crewmate is shown at 60% opacity. */
	.row-wrap.offline .row {
		opacity: 0.6;
	}
	.status-tag {
		font-size: 10px;
		font-weight: 500;
		color: var(--ca-semantic-warning);
		background: color-mix(in oklab, var(--ca-semantic-warning) 14%, transparent);
		border-radius: 10px;
		padding: 1px 6px;
		white-space: nowrap;
		flex: none;
	}

	.time {
		font-size: 10.5px;
		color: var(--ca-text-secondary);
		margin-left: auto;
		flex: none;
	}

	.row-bottom {
		display: flex;
		align-items: center;
		gap: 3px;
	}
	.row-bottom :global(.mode-badge) {
		margin-left: 4px;
	}

	.preview-icon {
		display: flex;
		font-size: 10px;
		color: var(--ca-text-secondary);
		flex: none;
	}

	.preview {
		font-size: 12px;
		color: var(--ca-text-secondary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		flex: 1;
	}
	.preview.bold {
		color: var(--ca-text-primary);
		font-weight: 500;
	}

	.plan-dot {
		width: 7px;
		height: 7px;
		flex: none;
		border-radius: 50%;
		background: var(--ca-semantic-warning);
	}
	.unread-badge {
		flex: none;
		width: 8px;
		height: 8px;
		border-radius: 50%;
		background: var(--ca-brand-main, #228be6);
	}

	.compact .row {
		gap: 8px;
		padding-block: 4px;
	}
	.compact .avatar-wrap {
		width: 20px;
		height: 20px;
		margin-left: calc(-20px * var(--face-pad));
		/* The face is drawn low in its box: up, so it centres on the name. */
		translate: 0 -1.5px;
	}
	.compact .row-top {
		align-items: center;
		margin: 0;
	}
	.compact .name {
		max-width: 60%;
		font-weight: 500;
	}
	.compact .name.bold {
		font-weight: 700;
	}
	.word {
		margin-left: auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.word.asked {
		font-weight: 650;
		color: var(--ca-semantic-warning);
	}
	.compact .menu-wrap {
		top: 2px;
	}
	.compact:hover .word,
	.compact:has(:focus-visible) .word {
		visibility: hidden;
	}

	/* The "…" is always in the tab order; it only shows on hover, on keyboard focus (not after a click) and while its
	   menu is open. It floats over the time (which steps aside) so the row keeps one right edge, the gutter, instead of reserving a
	   column for a button that is mostly hidden. */
	.menu-wrap {
		position: absolute;
		top: 8px;
		/* Its dots end on the right gutter (the button is 24px wide, the dots 14px). */
		right: calc(var(--side-gutter) - var(--side-hit) - 5px);
		display: flex;
		opacity: 0;
	}
	.row-wrap:hover .menu-wrap,
	.row-wrap:has(:focus-visible) .menu-wrap,
	.menu-wrap:has(:global([aria-expanded="true"])) {
		opacity: 1;
	}
	.row-wrap:hover .time,
	.row-wrap:has(:focus-visible) .time,
	.row-wrap:has(.menu-wrap :global([aria-expanded="true"])) .time {
		visibility: hidden;
	}
	@media (hover: none) {
		.menu-wrap {
			opacity: 1;
		}
		.time {
			visibility: hidden;
		}
	}
</style>
