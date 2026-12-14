<script lang="ts">
	/**
	 * OfferCard — what the crewmate offers once the questions are answered: name, role, project, engine and mode, each
	 * editable in place, "Change look", and Recruit (or Finish setup for a crewmate an older client left half set up).
	 * Recruit is the only thing that creates anything; a failure shows under the card and the card stays.
	 */
	import { Button } from "@codeatlasdev/ui";
	import { Pencil } from "@lucide/svelte";
	import CrewmateEditor from "#lib/crew/CrewmateEditor.svelte";
	import { NAME_MAX, ROLE_MAX, charCount, projectLabel } from "#lib/crew/crewSetup.ts";
	import { modeLabel } from "#lib/crew/permissionMode.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { RecruitFlow } from "./recruit.svelte.ts";

	let { flow, oncancel }: { flow: RecruitFlow; oncancel?: () => void } = $props();

	type Field = "name" | "role" | "project";
	let editing = $state<Field | null>(null);
	let text = $state("");
	let fieldError = $state("");
	let lookOpen = $state(false);

	const d = $derived(flow.draft);
	const finishing = $derived(flow.kind === "finish");

	function edit(field: Field) {
		editing = field;
		fieldError = "";
		text =
			field === "name"
				? d.name
				: field === "role"
					? d.role
					: d.project?.kind === "path"
						? d.project.path
						: (d.project?.url ?? "");
	}

	async function commit() {
		if (!editing) return;
		if (editing === "project") {
			fieldError = await flow.setProject(text);
		} else {
			const ok = editing === "name" ? flow.setName(text) : flow.setRole(text);
			fieldError = ok ? "" : editing === "name" ? m.crew_recruit_error_name() : m.crew_recruit_error_role();
		}
		if (!fieldError) editing = null;
	}

	function key(e: KeyboardEvent) {
		if (e.key === "Escape") {
			e.stopPropagation();
			editing = null;
		} else if (e.key === "Enter" && !(editing === "role" && e.shiftKey)) {
			e.preventDefault();
			void commit();
		}
	}

	const max = $derived(editing === "name" ? NAME_MAX : editing === "role" ? ROLE_MAX : 500);
	const labels = $derived({
		name: m.crew_recruit_field_name(),
		role: m.crew_recruit_field_role(),
		project: m.crew_recruit_field_project(),
	});
</script>

{#snippet row(field: Field, value: string, empty: string)}
	<div class="row">
		<span class="label">{labels[field]}</span>
		{#if editing === field}
			<div class="edit">
				{#if field === "role"}
					<!-- svelte-ignore a11y_autofocus -->
					<textarea
						class="input"
						rows="3"
						autofocus
						maxlength={max}
						aria-label={labels[field]}
						bind:value={text}
						onkeydown={key}
						onblur={() => void commit()}></textarea>
				{:else}
					<!-- svelte-ignore a11y_autofocus -->
					<input
						class="input"
						autofocus
						maxlength={max}
						aria-label={labels[field]}
						bind:value={text}
						onkeydown={key}
						onblur={() => void commit()}
					/>
				{/if}
				{#if field !== "project"}
					<span class="count" class:over={charCount(text) > max}>
						{m.crew_recruit_counter({ count: charCount(text), max })}
					</span>
				{/if}
				{#if fieldError}<span class="error" role="alert">{fieldError}</span>{/if}
			</div>
		{:else}
			<span class="value" class:empty={!value}>{value || empty}</span>
			<button
				class="edit-btn"
				aria-label={m.crew_recruit_edit_field({ field: labels[field] })}
				onclick={() => edit(field)}
			>
				<Pencil size={13} />
			</button>
		{/if}
	</div>
{/snippet}

<div class="offer" data-testid="offer-card">
	{@render row("name", d.name, m.crew_recruit_unnamed())}
	{@render row("role", d.role, m.crew_recruit_no_role())}
	{@render row("project", d.project ? projectLabel(d.project) : "", m.crew_recruit_project_none())}

	<div class="row">
		<label class="label" for="offer-engine">{m.crew_recruit_field_engine()}</label>
		{#if flow.engines.length > 1}
			<select
				id="offer-engine"
				class="select"
				value={d.agent}
				onchange={(e) => flow.setEngine(e.currentTarget.value)}
			>
				{#each flow.engines as e (e.id)}<option value={e.id}>{e.label}</option>{/each}
			</select>
		{:else}
			<span id="offer-engine" class="value">{flow.engineLabel}</span>
		{/if}
	</div>

	<div class="row">
		<label class="label" for="offer-mode">{m.crew_recruit_field_mode()}</label>
		{#if flow.canAsk}
			<select id="offer-mode" class="select" bind:value={flow.draft.mode}>
				{#each flow.modes as mode (mode)}<option value={mode}>{modeLabel(mode)}</option>{/each}
			</select>
		{:else}
			<span id="offer-mode" class="value">{modeLabel("bypass")}</span>
			<span class="hint">{m.crew_recruit_mode_fixed()}</span>
		{/if}
	</div>

	<div class="actions">
		<Button variant="ghost" size="sm" onclick={() => (lookOpen = true)} disabled={flow.busy}>
			{m.crew_recruit_action_change_look()}
		</Button>
		<span class="spacer"></span>
		{#if oncancel}
			<Button variant="ghost" onclick={oncancel} disabled={flow.busy}>{m.common_action_cancel()}</Button>
		{/if}
		<Button onclick={() => void flow.accept()} disabled={flow.busy || editing !== null || !d.name}>
			{#if flow.busy && !editing}
				{finishing ? m.common_state_saving() : m.crew_recruit_recruiting()}
			{:else}
				{finishing ? m.crew_recruit_action_finish() : m.crew_recruit_action_recruit()}
			{/if}
		</Button>
	</div>
	{#if flow.error}<p class="error failure" role="alert">{flow.error}</p>{/if}
</div>

<CrewmateEditor
	bind:open={lookOpen}
	look={d.look}
	seed={flow.faceSeed}
	onsave={(look) => flow.setLook(look)}
/>

<style>
	.offer {
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-width: 520px;
		margin: 8px 0 16px;
		padding: 8px 16px 14px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 16px;
		background: color-mix(in oklab, var(--ca-surface-sunken) 60%, transparent);
	}
	.row {
		display: grid;
		grid-template-columns: 76px 1fr auto;
		align-items: start;
		gap: 4px 12px;
		padding: 10px 0;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		min-width: 0;
	}
	.label {
		font-size: 12px;
		color: var(--ca-text-secondary);
		padding-top: 2px;
	}
	.value {
		font-size: 14px;
		color: var(--ca-text-primary);
		overflow-wrap: anywhere;
	}
	.value.empty {
		color: var(--ca-text-secondary);
	}
	.hint {
		grid-column: 2 / -1;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.edit {
		grid-column: 2 / -1;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.edit-btn {
		border: 0;
		background: none;
		color: var(--ca-text-secondary);
		padding: 2px 4px;
		border-radius: 6px;
		cursor: pointer;
	}
	.edit-btn:hover {
		color: var(--ca-text-primary);
		background: var(--ca-vibrancy-fill);
	}
	.edit-btn:focus-visible,
	.input:focus-visible,
	.select:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.input,
	.select {
		font: inherit;
		font-size: 14px;
		padding: 6px 10px;
		border-radius: 8px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
		width: 100%;
		resize: vertical;
		box-sizing: border-box;
	}
	.select {
		grid-column: 2 / -1;
	}
	.count {
		font-size: 11px;
		color: var(--ca-text-secondary);
		align-self: flex-end;
	}
	.count.over {
		color: var(--ca-danger, #e5484d);
	}
	.error {
		font-size: 12px;
		color: var(--ca-danger, #e5484d);
		margin: 0;
	}
	.failure {
		margin-top: 10px;
	}
	.actions {
		display: flex;
		align-items: center;
		gap: 8px;
		padding-top: 12px;
	}
	.spacer {
		flex: 1;
	}
</style>
