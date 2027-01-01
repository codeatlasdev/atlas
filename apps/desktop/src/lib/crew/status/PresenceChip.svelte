<script lang="ts">
	/**
	 * PresenceChip: one crewmate's presence in the vocabulary every crew surface shares (`presenceOf`). `dot` is the
	 * small coloured circle on an avatar (needs you is red, with the count when several wait); `chip` adds the word,
	 * and for a working crewmate the step it is on. Unread is never drawn here: it is its own blue dot.
	 */
	import { type Presence, presenceLabel } from "#lib/crew/status/presence.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		presence,
		step,
		variant = "chip",
		elapsed,
		quietIdle = true,
	}: {
		presence: Presence;
		/** The live step in words, for a working presence. */
		step?: string;
		variant?: "dot" | "chip";
		/** Time since the work began, shown after a working label. */
		elapsed?: string;
		/** A `chip` of an idle crewmate draws nothing (a row has no use for "Idle"); turn off where it should read. */
		quietIdle?: boolean;
	} = $props();

	const label = $derived(presenceLabel(presence, step));
	const text = $derived(
		presence.kind === "working" && elapsed
			? step
				? `${label} · ${elapsed}`
				: m.crew_chat_header_working_elapsed({ elapsed })
			: label,
	);
	const count = $derived(presence.kind === "needs_you" && presence.count > 1 ? presence.count : 0);
	const dotName = $derived(count > 0 ? m.crew_nav_presence_needs_you_count({ count }) : label);
</script>

{#if variant === "dot"}
	<span
		class="presence-dot"
		class:counted={count > 0}
		data-presence={presence.kind}
		role="img"
		aria-label={dotName}
		title={dotName}
	>
		{#if count > 0}{count}{/if}
	</span>
{:else if !(quietIdle && presence.kind === "idle")}
	<span class="presence-chip" data-presence={presence.kind}>
		<span class="presence-dot inline" data-presence={presence.kind} aria-hidden="true"></span>
		<span class="presence-text">{text}</span>
	</span>
{/if}

<style>
	.presence-dot,
	.presence-chip {
		--presence: var(--ca-text-disabled, #888);
	}
	.presence-dot {
		flex: none;
		box-sizing: border-box;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 10px;
		height: 10px;
		border-radius: 50%;
		background: var(--presence);
		border: 2px solid var(--ca-surface-sunken);
		font-size: 9px;
		font-weight: 700;
		line-height: 1;
		color: var(--ca-brand-contrast);
	}
	.presence-dot.inline {
		width: 6px;
		height: 6px;
		border: none;
	}
	.presence-dot.counted {
		width: 15px;
		height: 15px;
	}
	.presence-chip {
		flex: none;
		display: inline-flex;
		align-items: center;
		gap: 5px;
		max-width: 100%;
		font-size: 10.5px;
		font-weight: 500;
		line-height: 1.4;
		color: var(--ca-text-secondary);
		background: color-mix(in oklab, var(--presence) 13%, transparent);
		border-radius: 10px;
		padding: 1px 7px 1px 6px;
		white-space: nowrap;
	}
	.presence-text {
		overflow: hidden;
		text-overflow: ellipsis;
	}

	/* One colour per presence; the chip's word takes it for the ones that call for attention. */
	[data-presence="working"],
	[data-presence="starting"] {
		--presence: var(--ca-semantic-success, #2f9e44);
	}
	[data-presence="needs_you"],
	[data-presence="failed"] {
		--presence: var(--ca-semantic-error, #e03131);
	}
	[data-presence="stale"],
	[data-presence="paused"],
	[data-presence="unknown"] {
		--presence: var(--ca-semantic-warning, #e67700);
	}
	[data-presence="queued"] {
		--presence: var(--ca-text-secondary, #868e96);
	}
	.presence-chip[data-presence="needs_you"],
	.presence-chip[data-presence="failed"],
	.presence-chip[data-presence="stale"],
	.presence-chip[data-presence="paused"],
	.presence-chip[data-presence="unknown"] {
		/* The colour alone is under 4.5:1 on its own tint. */
		color: color-mix(in oklab, var(--presence) 65%, var(--ca-text-primary));
	}
	/* Offline and archived are hollow: out of sight rather than in some state. */
	.presence-dot[data-presence="offline"],
	.presence-dot[data-presence="archived"] {
		background: transparent;
		box-shadow: inset 0 0 0 1.5px var(--ca-text-disabled, #888);
	}
	.presence-dot[data-presence="working"]:not(.inline),
	.presence-dot[data-presence="starting"]:not(.inline) {
		animation: presence-pulse 1.6s ease-in-out infinite;
	}
	@keyframes presence-pulse {
		50% {
			opacity: 0.55;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.presence-dot[data-presence="working"]:not(.inline),
		.presence-dot[data-presence="starting"]:not(.inline) {
			animation: none;
		}
	}
</style>
