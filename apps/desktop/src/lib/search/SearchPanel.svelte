<script lang="ts">
	import { onMount } from "svelte";
	import { registerSearchInput, scheduleSearch, searchState, takeTyped } from "#lib/search/search.svelte.ts";
	import SearchForm from "./SearchForm.svelte";
	import SearchResults from "./SearchResults.svelte";
	import { leaveSearch } from "#lib/stores/docks.svelte.ts";

	let { worktreeId }: { worktreeId: string } = $props();

	let s = $derived(searchState(worktreeId));
	let input: HTMLInputElement | undefined = $state();
	let results: ReturnType<typeof SearchResults> | undefined = $state();

	onMount(() => {
		registerSearchInput(input);
		input?.focus();
		// Selected, the next key would replace what was typed while this panel loaded.
		if (takeTyped(worktreeId)) scheduleSearch(worktreeId);
		else input?.select();
		return () => registerSearchInput(undefined);
	});

	function onInputKey(e: KeyboardEvent) {
		if (e.key === "Enter") {
			e.preventDefault();
			scheduleSearch(worktreeId, true);
		} else if (e.key === "ArrowDown" && results?.enter()) {
			e.preventDefault();
		} else if (e.key === "Escape") {
			e.preventDefault();
			if (!s.query) return leaveSearch();
			s.query = "";
			scheduleSearch(worktreeId);
		}
	}
</script>

<aside class="search">
	<SearchForm {worktreeId} {s} bind:input onkeydown={onInputKey} />
	<SearchResults bind:this={results} {worktreeId} {s} onleaveup={() => input?.focus()} />
</aside>

<style>
	.search {
		flex: 1;
		min-width: 0;
		min-height: 0;
		display: flex;
		flex-direction: column;
		font-size: 12.5px;
	}
</style>
