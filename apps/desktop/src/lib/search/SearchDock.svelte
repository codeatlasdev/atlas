<!--
  The search panel, whose code loads the first time it opens. Until it arrives a field of its own takes the keyboard:
  what is typed right after the shortcut goes into the search, not into the terminal or editor that had the focus.
-->
<script lang="ts" module>
	import type { Component } from "svelte";

	let Panel = $state.raw<Component<{ worktreeId: string }>>();
</script>

<script lang="ts">
	import { Search } from "@lucide/svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { keptTyping, searchState } from "./search.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		worktreeId,
		// A test decides when the code arrives.
		load = () => import("./SearchPanel.svelte"),
	}: { worktreeId: string; load?: () => Promise<{ default: Component<{ worktreeId: string }> }> } = $props();

	let s = $derived(searchState(worktreeId));
	const fetch = () => load().then((mod) => ((Panel = mod.default), mod));
	const focus = (el: HTMLInputElement) => el.focus();
</script>

{#if Panel}
	<Panel {worktreeId} />
{:else}
	<Lazy load={fetch} props={{ worktreeId }}>
		{#snippet pending()}
			<div class="waiting">
				<div class="atlas-field field">
					<Search size={13} />
					<input
						use:focus
						bind:value={s.query}
						oninput={() => keptTyping(worktreeId)}
						placeholder={m.search_form_find_in_project()}
						spellcheck="false"
						autocomplete="off"
						aria-label={m.search_form_search_query()}
					/>
				</div>
			</div>
		{/snippet}
	</Lazy>
{/if}

<style>
	.waiting {
		flex: 1;
		min-width: 0;
		padding: 8px;
	}
	.field {
		display: flex;
		align-items: center;
		gap: 6px;
	}
	input {
		flex: 1;
		min-width: 0;
		border: 0;
		outline: 0;
		background: none;
		font: inherit;
		font-size: 12.5px;
	}
</style>
