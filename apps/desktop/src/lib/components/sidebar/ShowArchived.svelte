<!-- The sidebar's "Show archived": there only for someone who archived a worktree. -->
<script lang="ts">
	import { Checkbox } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import { sidebar } from "./state.svelte.ts";
</script>

<Checkbox bind:checked={sidebar.showArchived} label={m.sidebar_show_archived()} />
