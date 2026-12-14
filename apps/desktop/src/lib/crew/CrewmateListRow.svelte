<script lang="ts">
	/**
	 * CrewmateListRow: one crewmate in the sidebar. The face with its presence dot, the name, what it is doing (the
	 * live step while it works) and the unread dot. Its menu is the crewmate's one menu (`CrewmateMenuItems`): the "…"
	 * button (a real button, visible on hover and on focus) and a right-click or Shift+F10 on the row.
	 */
	import type { Crewmate } from "#lib/stores/crew.svelte.ts";
	import { normalizeLook } from "#lib/crew/look.ts";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import type { CrewmateState as FaceState } from "#lib/crew/crewmateFace.ts";
	import { roleTag, previewIcon } from "#lib/crew/crewLogic.ts";
	import { plainText } from "#lib/plainText.ts";
	import { rowIn } from "#lib/crew/motion.ts";
	import { crossfade } from "svelte/transition";
	import { cubicOut } from "svelte/easing";
	import { Check, CircleX, TriangleAlert } from "@lucide/svelte";
	import { ContextMenu } from "@codeatlasdev/ui";
	import ModeBadge from "#lib/crew/chat/ModeBadge.svelte";
	import { modeOf } from "#lib/crew/permissionMode.ts";
	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import PresenceChip from "#lib/crew/status/PresenceChip.svelte";
	import CrewmateMenuItems from "#lib/crew/workspace/CrewmateMenuItems.svelte";
	import CrewmateMore from "#lib/crew/workspace/CrewmateMore.svelte";
	import { useNow } from "#lib/clock.svelte.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		hostKey = "",
		crewmate,
		active = false,
		unread = false,
		onclick,
	}: {
		/** The crew server it lives on: a crewmate id is only unique per server. */
		hostKey?: string;
		crewmate: Crewmate;
		active?: boolean;
		unread?: boolean;
		onclick?: () => void;
	} = $props();

	// The clock that lets a crewmate that went quiet turn stale without any event arriving.
	useNow(30_000);
	const live = $derived(crewPresence(hostKey, crewmate));
	const presence = $derived(live.presence);

	const faceState = $derived<FaceState>(
		presence.kind === "offline"
			? "offline"
			: crewmate.state === "needs_you"
				? "needs_you"
				: crewmate.state === "working"
					? "working"
					: "idle",
	);

	const tag = $derived(roleTag(crewmate.role));
	const icon = $derived(previewIcon(crewmate.last, crewmate.state));
	const isWorking = $derived(crewmate.state === "working");
	const crewmateColor = $derived(normalizeLook(crewmate.look, crewmate.id).color);
	const key = $derived(crewmateKey(hostKey, crewmate.id));
	/** Kinds the row says in words; working and needs you are the face and the dot. */
	const tagged = $derived(
		["paused", "archived", "failed", "stale", "offline", "queued", "unknown"].includes(presence.kind),
	);

	const [send, receive] = crossfade({
		duration: 200,
		easing: cubicOut,
		fallback(node) {
			return { duration: 150, css: (t) => `opacity: ${t}` };
		},
	});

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
	{#snippet menu()}<CrewmateMenuItems {hostKey} {crewmate} />{/snippet}
	<div class="row-wrap" class:active class:unread class:archived={presence.kind === "archived"} in:rowIn>
		<button class="row" class:active class:unread {onclick} aria-current={active ? "page" : undefined}>
			<!-- Avatar with presence dot -->
			<div class="avatar-wrap">
				{#if isWorking}
					<div class="avatar-dots" style:background={crewmateColor} in:receive={{ key }} out:send={{ key }}>
						<span class="dot"></span>
						<span class="dot"></span>
						<span class="dot"></span>
					</div>
				{:else}
					<div in:receive={{ key }} out:send={{ key }}>
						<CrewmateFace seed={crewmate.id} look={crewmate.look} state={faceState} size={32} />
					</div>
				{/if}
				<span class="presence"><PresenceChip variant="dot" {presence} step={live.step} /></span>
			</div>

			<div class="row-body">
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
					<span class="time">{fmtTime(crewmate.last?.ts)}</span>
				</div>
				<div class="row-bottom">
					{#if isWorking}
						<span class="preview crew-shimmer">{live.step ?? m.crew_workspace_status_working()}</span>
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
					<ModeBadge mode={modeOf(crewmate)} showLabel={false} size={11} />
					{#if unread}
						<span class="unread-badge" aria-label={m.crew_workspace_crewmate_list_row_unread_messages()}
						></span>
					{/if}
				</div>
			</div>
		</button>

		<div class="menu-wrap">
			<CrewmateMore {hostKey} {crewmate} shortcut={active} />
		</div>
	</div>
</ContextMenu>

<style>
	.row-wrap {
		position: relative;
		display: flex;
		align-items: center;
		border-radius: 10px;
		margin: 0 4px 1px;
		transition: background 80ms;
	}
	.row-wrap:hover {
		background: var(--ca-vibrancy-fill);
	}
	.row-wrap.active {
		background: color-mix(in oklab, var(--ca-brand-main) 15%, transparent);
	}

	.row {
		flex: 1;
		min-width: 0;
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 10px 8px;
		text-align: left;
		background: none;
		border: none;
		border-radius: 10px;
		cursor: default;
	}

	/* Avatar wrapper with presence badge */
	.avatar-wrap {
		position: relative;
		flex: none;
		width: 32px;
		height: 32px;
	}

	/* Presence dot: bottom-right of avatar, ring cut in sidebar color */
	.presence {
		position: absolute;
		bottom: -2px;
		right: -2px;
		display: flex;
	}

	/* Dots shown while working (crossfade with face) */
	.avatar-dots {
		width: 32px;
		height: 32px;
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 4px;
		border-radius: 50%;
		background: color-mix(in oklab, var(--ca-outline-subtle) 40%, transparent);
	}
	.dot {
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--ca-text-secondary);
		animation: dot-bounce 1.2s ease-in-out infinite;
	}
	.dot:nth-child(2) {
		animation-delay: 0.15s;
	}
	.dot:nth-child(3) {
		animation-delay: 0.3s;
	}
	@keyframes dot-bounce {
		0%,
		80%,
		100% {
			transform: scale(0.8);
			opacity: 0.5;
		}
		40% {
			transform: scale(1.1);
			opacity: 1;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.dot {
			animation: none;
			opacity: 0.8;
		}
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
		font-size: 15px;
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

	.unread-badge {
		flex: none;
		width: 8px;
		height: 8px;
		border-radius: 50%;
		background: var(--ca-brand-main, #228be6);
	}

	/* The "…" is always in the tab order; it only shows on hover, on keyboard focus and while its menu is open. */
	.menu-wrap {
		flex: none;
		display: flex;
		margin-right: 4px;
		opacity: 0;
	}
	.row-wrap:hover .menu-wrap,
	.row-wrap:focus-within .menu-wrap,
	.menu-wrap:has(:global([aria-expanded="true"])) {
		opacity: 1;
	}
	@media (hover: none) {
		.menu-wrap {
			opacity: 1;
		}
	}
</style>
