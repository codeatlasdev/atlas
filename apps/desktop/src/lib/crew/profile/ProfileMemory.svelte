<!-- What the crewmate has learned: its memory as lines that can be edited, forgotten or added to in place. -->
<script lang="ts">
	import { Skeleton, toast } from "@codeatlasdev/ui";
	import { X } from "@lucide/svelte";
	import type { Crewmate } from "#lib/crew.ts";
	import MemoryLine from "#lib/crew/profile/MemoryLine.svelte";
	import { addMemoryItem, editMemoryItem, memoryItems, type MemoryItem } from "#lib/crew/profile/memory.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import MemorySize from "#lib/crew/settings/MemorySize.svelte";
	import SaveStatus from "#lib/crew/settings/SaveStatus.svelte";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate, settings }: { crewmate: Crewmate; settings: CrewmateSettings } = $props();

	const SHOWN = 6;
	const items = $derived(memoryItems(settings.memory));
	let all = $state(false);
	const shown = $derived(all ? items : items.slice(0, SHOWN));
	let draft = $state("");

	function change(item: MemoryItem, text: string) {
		if (text.trim() === item.text) return;
		settings.memory = editMemoryItem(settings.memory, item.line, text);
		void settings.saveMemory();
	}

	/** Forget a line: gone at once, with an Undo that puts it back (as Gmail and Linear do), not a question. */
	async function forget(item: MemoryItem) {
		const raw = await settings.forgetMemoryLine(item.line);
		if (raw === null) return;
		toast.info(m.crew_profile_learned_forgotten(), {
			action: {
				label: m.common_action_undo(),
				onClick: () => {
					// Saving writes to the crewmate that is selected: only put it back there.
					if (crew.selected?.crewmateId !== crewmate.id) {
						toast.error(m.crew_settings_automations_section_undo_elsewhere({ name: crewmate.name }));
						return;
					}
					void settings.restoreMemoryLine(item.line, raw);
				},
			},
		});
	}

	function add() {
		const next = addMemoryItem(settings.memory, draft);
		if (next === settings.memory) return;
		settings.memory = next;
		draft = "";
		void settings.saveMemory();
	}
</script>

<section class="block" aria-labelledby="profile-learned">
	<div class="head">
		<h2 id="profile-learned">{m.crew_profile_section_learned()}</h2>
		<SaveStatus field={settings.memoryField} />
	</div>
	{#if settings.memoryLoading && !settings.memory}
		<div class="sk" role="status" aria-label={m.common_state_loading()}>
			{#each [78, 92, 64] as w (w)}<Skeleton variant="rounded" height={14} width="{w}%" />{/each}
		</div>
	{:else if settings.memoryError}
		<p class="muted" role="alert">{m.crew_settings_memory_could_not_read({ error: settings.memoryError })}</p>
	{:else}
		<p class="muted">{m.crew_profile_learned_hint({ name: crewmate.name })}</p>
		<MemorySize {settings} />
		{#if items.length === 0}
			<p class="muted">{m.crew_profile_learned_empty({ name: crewmate.name })}</p>
		{/if}
		<ul class="bullets">
			{#each shown as item (item.line)}
				<li>
					<span class="dot" aria-hidden="true"></span>
					<MemoryLine
						text={item.text}
						label={m.crew_profile_learned_item()}
						onchange={(t) => change(item, t)}
					/>
					<button
						class="forget"
						aria-label={m.crew_profile_learned_forget()}
						title={m.crew_profile_learned_forget()}
						onclick={() => void forget(item)}
					>
						<X size={13} aria-hidden="true" />
					</button>
				</li>
			{/each}
		</ul>
		{#if items.length > SHOWN}
			<button class="more" onclick={() => (all = !all)}>
				{all ? m.crew_profile_learned_show_less() : m.crew_profile_learned_show_all({ count: items.length })}
			</button>
		{/if}
		<input
			class="add"
			type="text"
			bind:value={draft}
			placeholder={m.crew_profile_learned_add_placeholder({ name: crewmate.name })}
			aria-label={m.crew_profile_learned_add_placeholder({ name: crewmate.name })}
			onkeydown={(e) => {
				if (e.key === "Enter" && !e.isComposing) {
					e.preventDefault();
					add();
				}
			}}
		/>
	{/if}
</section>

<style>
	.sk {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding: 4px 0;
	}
	.block {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.head {
		display: flex;
		align-items: baseline;
		gap: 8px;
	}
	h2 {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.muted {
		margin: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.bullets {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	li {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.dot {
		flex: none;
		width: 5px;
		height: 5px;
		border-radius: 50%;
		background: var(--ca-brand-main);
	}
	.forget {
		flex: none;
		display: inline-grid;
		place-items: center;
		width: 22px;
		height: 22px;
		border: none;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		opacity: 0;
		cursor: default;
	}
	li:hover .forget,
	.forget:focus-visible {
		opacity: 1;
	}
	.forget:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.forget:focus-visible {
		outline: 2px solid var(--ca-focus-ring);
	}
	.more {
		align-self: flex-start;
		border: none;
		background: none;
		padding: 2px 0;
		font: inherit;
		font-size: 12px;
		color: var(--ca-brand-main);
		cursor: default;
	}
	.add {
		width: 100%;
		box-sizing: border-box;
		font: inherit;
		font-size: 13px;
		padding: 8px 10px;
		border-radius: 8px;
		border: 0.5px dashed var(--ca-outline-subtle);
		background: transparent;
		color: var(--ca-text-primary);
	}
	.add:focus {
		outline: none;
		border-style: solid;
		border-color: var(--ca-action-focus, var(--ca-brand-main));
	}
</style>
