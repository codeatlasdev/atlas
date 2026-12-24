<script lang="ts">
	import { Dialog, Kbd } from "@codeatlasdev/ui";
	import { Search } from "@lucide/svelte";
	import { bindingLabels, registeredCommands } from "#lib/keymap.svelte.ts";
	import { onboarding } from "./state.svelte.ts";
	import { buildSheet } from "./shortcuts.ts";
	import { surfaceSheet } from "./surfaceKeys.ts";
	import { m } from "#lib/i18n/m.ts";

	let query = $state("");
	let input = $state<HTMLInputElement>();
	// Every bound command, the ones that need a focus or a browser tab included: the sheet lists keys, it runs nothing.
	let groups = $derived(
		onboarding.helpOpen
			? [...buildSheet(registeredCommands(), bindingLabels, query), ...surfaceSheet(query)]
			: [],
	);

	$effect(() => {
		if (onboarding.helpOpen) {
			query = "";
			queueMicrotask(() => input?.focus());
		}
	});
</script>

<Dialog bind:open={onboarding.helpOpen} size="lg" title={m.onboarding_shortcuts_keyboard_shortcuts()}>
	<div class="sheet" data-testid="shortcuts-sheet">
		<label class="search">
			<Search size={13} />
			<input
				bind:this={input}
				bind:value={query}
				placeholder={m.onboarding_shortcuts_search_shortcuts()}
				spellcheck="false"
			/>
		</label>
		<div class="cols">
			{#each groups as g (g.title)}
				<section>
					<h4>{g.title}</h4>
					{#each g.rows as r (r.id)}
						<div class="row">
							<span class="label">{r.label}</span>
							<span class="keys">
								{#each r.keys as k (k)}<Kbd>{k}</Kbd>{/each}
							</span>
						</div>
					{/each}
				</section>
			{:else}
				<p class="none">{m.onboarding_shortcuts_no_match({ query })}</p>
			{/each}
		</div>
		<p class="foot">{m.onboarding_shortcuts_change_hint()}</p>
	</div>
</Dialog>

<style>
	.sheet {
		display: flex;
		flex-direction: column;
		gap: 12px;
		max-height: min(70vh, 560px);
	}
	.search {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 0 10px;
		height: 32px;
		border-radius: 9px;
		border: 0.5px solid var(--atlas-control-border, var(--ca-outline-default));
		background: color-mix(in oklab, var(--ca-text-primary) 5%, transparent);
		color: var(--ca-text-secondary);
	}
	.search input {
		flex: 1;
		border: 0;
		outline: 0;
		background: none;
		font: inherit;
		color: var(--ca-text-primary);
		user-select: text;
		-webkit-user-select: text;
		cursor: text;
	}
	.cols {
		columns: 2 260px;
		column-gap: 28px;
		overflow: auto;
		padding-right: 4px;
	}
	section {
		break-inside: avoid;
		margin-bottom: 14px;
	}
	h4 {
		margin: 0 0 4px;
		font-size: 11px;
		font-weight: 650;
		text-transform: uppercase;
		letter-spacing: 0.04em;
		color: var(--ca-text-secondary);
	}
	.row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
		padding: 4px 0;
		font-size: 12.5px;
	}
	.keys {
		display: flex;
		gap: 4px;
		flex-shrink: 0;
	}
	.none,
	.foot {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
</style>
