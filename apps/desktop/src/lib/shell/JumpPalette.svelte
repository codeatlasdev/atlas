<!-- ⌘K: chats, agents, worktrees and commands. Its code loads the first time it opens. -->
<script lang="ts">
	import Palette from "#lib/components/Palette.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { createItems, jumpItems, refresh } from "#lib/shell/goItems.svelte.ts";
	import { palettes } from "#lib/shell/palettes.svelte.ts";

	// The chats with no tab are read from hostd each time it opens.
	$effect(() => {
		if (palettes.jump) void refresh();
	});
</script>

<Palette
	bind:open={palettes.jump}
	placeholder={m.shell_layout_palette_jump()}
	items={jumpItems}
	dynamic={createItems}
/>
