<script lang="ts">
	/**
	 * ReadOnlyChip — the mark on a task that only looks (hostd `Task.read_only`): an eye and "Read-only", with the rule in its
	 * tooltip. Neutral, never a warning colour: it says what the run may not do, not that something is wrong.
	 */
	import { Chip } from "@codeatlasdev/ui";
	import { Eye } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
</script>

<Chip
	size="sm"
	icon={Eye}
	label={m.crew_chat_read_only_label()}
	title={m.crew_chat_read_only_tip()}
	data-read-only
/>
