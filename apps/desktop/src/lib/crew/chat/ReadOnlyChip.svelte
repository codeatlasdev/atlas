<script lang="ts">
	/**
	 * ReadOnlyChip — the mark on a task that only looks (hostd `Task.read_only`): an eye and "Read-only", with the rule in its
	 * tooltip. Neutral, never a warning colour: it says what the run may not do, not that something is wrong.
	 *
	 * `compact` is the eye alone, for a place the word would squeeze out something worth more: on a board card at 900 px the
	 * word took the width of the crewmate's name ("N."). The word stays as its accessible name and tooltip.
	 */
	import { Chip } from "@codeatlasdev/ui";
	import { Eye } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";

	let { compact = false }: { compact?: boolean } = $props();
</script>

{#if compact}
	<span
		class="mark"
		role="img"
		aria-label={m.crew_chat_read_only_label()}
		title={m.crew_chat_read_only_tip()}
		data-read-only
	>
		<Eye size={13} stroke-width={1.75} aria-hidden="true" />
	</span>
{:else}
	<Chip
		size="sm"
		icon={Eye}
		label={m.crew_chat_read_only_label()}
		title={m.crew_chat_read_only_tip()}
		data-read-only
	/>
{/if}

<style>
	.mark {
		flex: none;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		color: var(--ca-text-secondary);
	}
</style>
