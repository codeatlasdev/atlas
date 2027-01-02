<!-- The pane with no worktree to show: a first project to add, or one to pick. Loaded only when it is what shows. -->
<script lang="ts">
	import { Button, EmptyState } from "@codeatlasdev/ui";
	import Art from "#lib/art/Art.svelte";
	import { addProject, showDiscover } from "#lib/components/sidebar/projects.ts";
	import { kbd } from "#lib/keys.ts";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { first }: { first: boolean } = $props();
</script>

{#if first}
	<EmptyState
		title={m.shell_home_no_project_first_title()}
		description={m.shell_home_no_project_first_hint()}
	>
		{#snippet art()}<Art scene="no-project" size="lg" />{/snippet}
		{#snippet actions()}
			<Button onclick={() => void addProject()}>{m.shell_home_no_project_add_project()}</Button>
			<Button variant="glass" onclick={showDiscover}>{m.shell_home_no_project_discover()}</Button>
		{/snippet}
	</EmptyState>
{:else}
	<EmptyState
		title={m.shell_home_no_project_none_title()}
		description={m.shell_home_no_project_pick_a_worktree({
			key: shortcutFor("atlas::Jump") ?? kbd("cmd-k"),
		})}
	>
		{#snippet art()}<Art scene="pick-worktree" size="lg" />{/snippet}
		{#snippet actions()}
			<Button variant="glass" onclick={() => void addProject()}
				>{m.shell_home_no_project_add_project()}</Button
			>
		{/snippet}
	</EmptyState>
{/if}
