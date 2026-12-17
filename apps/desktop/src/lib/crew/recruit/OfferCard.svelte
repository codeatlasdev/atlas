<script lang="ts">
	/**
	 * OfferCard — what the crewmate offers once the questions are answered: name, role, project, engine and mode, each
	 * editable in place, "Change look", and Recruit (or Finish setup for a crewmate an older client left half set up).
	 * Recruit is the only thing that creates anything; a failure shows under the card and the card stays.
	 */
	import { Button, Spinner } from "@codeatlasdev/ui";
	import {
		CircleAlert,
		Cpu,
		FilePen,
		FolderGit2,
		GitBranch,
		Hand,
		Palette,
		Pencil,
		Server,
		ShieldAlert,
		ShieldCheck,
		Zap,
	} from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewServerLabel, isCrewServerKey } from "#lib/crew/sshTarget.ts";
	import CrewmateEditor from "#lib/crew/CrewmateEditor.svelte";
	import { NAME_MAX, ROLE_MAX, charCount, projectLabel } from "#lib/crew/crewSetup.ts";
	import { modeHint, modeIsAmber, modeIsRed, modeLabel } from "#lib/crew/permissionMode.ts";
	import type { PermissionMode } from "#lib/crew.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { RecruitFlow } from "./recruit.svelte.ts";

	let { flow, oncancel }: { flow: RecruitFlow; oncancel?: () => void } = $props();

	type Field = "name" | "role" | "project";
	let editing = $state<Field | null>(null);
	let text = $state("");
	let fieldError = $state("");
	let lookOpen = $state(false);

	const d = $derived(flow.draft);
	// A Server row only when there is a choice.
	const servers = $derived(crew.servers.filter((h) => isCrewServerKey(h.key)));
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
			if (editing === "name") {
				fieldError = flow.nameProblem(text);
				if (!fieldError) flow.setName(text);
			} else {
				fieldError = flow.setRole(text) ? "" : m.crew_recruit_error_role();
			}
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

	/** One picture per mode, the same on every surface that offers them. */
	const modeIcon: Record<PermissionMode, typeof Hand> = {
		ask: Hand,
		edits: FilePen,
		bypass: Zap,
		full: ShieldAlert,
	};

	// An engine that cannot ask first runs in Bypass: the one card shown says why.
	const shownModes = $derived<PermissionMode[]>(flow.canAsk ? flow.modes : ["bypass"]);

	const max = $derived(editing === "name" ? NAME_MAX : editing === "role" ? ROLE_MAX : 500);
	const labels = $derived({
		name: m.crew_recruit_field_name(),
		role: m.crew_recruit_field_role(),
		project: m.crew_recruit_field_project(),
	});
</script>

{#snippet editor(field: Field)}
	<div class="edit">
		{#if field === "role"}
			<!-- svelte-ignore a11y_autofocus -->
			<textarea
				class="input"
				rows="3"
				autofocus
				maxlength={max}
				aria-label={labels[field]}
				aria-invalid={fieldError ? "true" : undefined}
				bind:value={text}
				onkeydown={key}
				onblur={() => void commit()}></textarea>
		{:else}
			<!-- svelte-ignore a11y_autofocus -->
			<input
				class="input"
				class:big={field === "name"}
				autofocus
				maxlength={max}
				aria-label={labels[field]}
				aria-invalid={fieldError ? "true" : undefined}
				bind:value={text}
				onkeydown={key}
				onblur={() => void commit()}
			/>
		{/if}
		{#if fieldError}
			<span class="error" role="alert"><CircleAlert size={13} aria-hidden="true" />{fieldError}</span>
		{:else if field !== "project" && charCount(text) >= max * 0.8}
			<span class="count" class:over={charCount(text) > max}>
				{m.crew_recruit_counter({ count: charCount(text), max })}
			</span>
		{/if}
	</div>
{/snippet}

<!-- A value that turns into its field on click: the whole line is the button, the pencil only says so on hover. -->
{#snippet editable(field: Field, value: string, empty: string, cls: string)}
	{#if editing === field}
		{@render editor(field)}
	{:else}
		<button
			class="editable {cls}"
			class:empty={!value}
			aria-label={m.crew_recruit_edit_field({ field: labels[field] })}
			onclick={() => edit(field)}
			disabled={flow.busy}
		>
			<span class="editable-text">{value || empty}</span>
			<Pencil size={13} class="editable-pen" aria-hidden="true" />
		</button>
	{/if}
{/snippet}

<div class="offer" data-testid="offer-card" style:--crew={d.look.color}>
	<header class="hero">
		<button
			class="face"
			onclick={() => (lookOpen = true)}
			disabled={flow.busy}
			aria-label={m.crew_recruit_action_change_look()}
			title={m.crew_recruit_action_change_look()}
		>
			<CrewmateFace seed={flow.faceSeed} look={d.look} state={flow.busy ? "working" : "idle"} size={68} />
			<span class="face-badge" aria-hidden="true"><Palette size={12} /></span>
		</button>
		<div class="who">
			{@render editable("name", d.name, m.crew_recruit_unnamed(), "name")}
			{@render editable("role", d.role, m.crew_recruit_no_role(), "role")}
		</div>
	</header>

	<div class="facts">
		<div class="fact">
			<span class="fact-label">
				{#if d.project?.kind === "git"}<GitBranch size={14} aria-hidden="true" />{:else}<FolderGit2
						size={14}
						aria-hidden="true"
					/>{/if}
				{labels.project}
			</span>
			{@render editable(
				"project",
				d.project ? projectLabel(d.project) : "",
				m.crew_recruit_project_none(),
				"plain",
			)}
		</div>

		{#if !finishing && servers.length > 1}
			<div class="fact">
				<span class="fact-label" id="offer-server-label">
					<Server size={14} aria-hidden="true" />{m.crew_recruit_field_server()}
				</span>
				<div class="chips" role="radiogroup" aria-labelledby="offer-server-label">
					{#each servers as h (h.key)}
						<label class="chip" class:on={flow.hostKey === h.key}>
							<input
								type="radio"
								name="offer-server"
								value={h.key}
								checked={flow.hostKey === h.key}
								disabled={flow.busy || flow.switching}
								onchange={() => void flow.setServer(h.key)}
							/>
							<span class="dot" class:ok={h.ok} aria-hidden="true"></span>
							{crewServerLabel(h.name)}
						</label>
					{/each}
				</div>
				{#if flow.switching}
					<span class="hint" role="status">
						<Spinner size={12} />
						{m.crew_recruit_server_checking({
							server: crewServerLabel(crew.servers.find((h) => h.key === flow.hostKey)?.name ?? ""),
						})}
					</span>
				{/if}
			</div>
		{/if}

		<div class="fact">
			<span class="fact-label" id="offer-engine-label">
				<Cpu size={14} aria-hidden="true" />{m.crew_recruit_field_engine()}
			</span>
			{#if flow.engines.length > 1}
				<div class="chips" role="radiogroup" aria-labelledby="offer-engine-label">
					{#each flow.engines as e (e.id)}
						<label class="chip" class:on={d.agent === e.id}>
							<input
								type="radio"
								name="offer-engine"
								value={e.id}
								checked={d.agent === e.id}
								disabled={flow.busy}
								onchange={() => flow.setEngine(e.id)}
							/>
							<AgentLogo agent={e.id} size={14} />
							{e.label}
						</label>
					{/each}
				</div>
			{:else}
				<span class="chip on static" aria-labelledby="offer-engine-label">
					<AgentLogo agent={d.agent} size={14} />
					{flow.engineLabel}
				</span>
			{/if}
		</div>
	</div>

	<fieldset class="modes" disabled={flow.busy}>
		<legend class="fact-label">
			<ShieldCheck size={14} aria-hidden="true" />{m.crew_recruit_field_mode()}
		</legend>
		<div class="mode-grid">
			{#each shownModes as mode (mode)}
				{@const Icon = modeIcon[mode]}
				<label class="mode" class:on={d.mode === mode} class:amber={modeIsAmber(mode) || modeIsRed(mode)}>
					<input
						type="radio"
						name="offer-mode"
						value={mode}
						checked={d.mode === mode}
						onchange={() => flow.setMode(mode)}
					/>
					<span class="mode-icon" aria-hidden="true"><Icon size={16} /></span>
					<span class="mode-name">{modeLabel(mode)}</span>
					<span class="mode-hint">{flow.canAsk ? modeHint(mode) : m.crew_recruit_mode_fixed()}</span>
				</label>
			{/each}
		</div>
	</fieldset>

	{#if flow.notice}<p class="notice" role="status">{flow.notice}</p>{/if}
	{#if flow.error}
		<div class="failure" role="alert">
			<CircleAlert size={16} aria-hidden="true" />
			<span>{flow.error}</span>
		</div>
	{/if}

	<div class="actions">
		{#if oncancel}
			<Button variant="ghost" onclick={oncancel} disabled={flow.busy}>{m.common_action_cancel()}</Button>
		{/if}
		<button
			class="recruit"
			onclick={() => void flow.accept()}
			disabled={flow.busy || flow.switching || editing !== null || !d.name}
			aria-busy={flow.busy && !editing}
		>
			{#if flow.busy && !editing}
				<Spinner size={14} />
				{finishing ? m.common_state_saving() : m.crew_recruit_recruiting()}
			{:else}
				{finishing ? m.crew_recruit_action_finish() : m.crew_recruit_action_recruit()}
			{/if}
		</button>
	</div>
	{#if !finishing}<p class="promise">{m.crew_recruit_offer_promise()}</p>{/if}
</div>

<CrewmateEditor
	bind:open={lookOpen}
	look={d.look}
	seed={flow.faceSeed}
	onsave={(look) => flow.setLook(look)}
/>

<style>
	/* The offer is the crewmate introducing itself: its face and words lead, tinted with its own colour, and every choice
	   is a thing you click, not a native control. */
	.offer {
		--ring: var(--crew, var(--ca-brand-main));
		position: relative;
		display: flex;
		flex-direction: column;
		gap: 16px;
		max-width: 540px;
		margin: 8px 0 16px;
		padding: 18px 18px 16px;
		border-radius: 20px;
		border: 1px solid color-mix(in oklab, var(--ring) 22%, var(--ca-outline-subtle));
		background:
			radial-gradient(120% 90% at 0% 0%, color-mix(in oklab, var(--ring) 16%, transparent), transparent 60%),
			color-mix(in oklab, var(--ca-text-primary) 4%, var(--ca-surface-raised, var(--ca-surface)));
		box-shadow:
			0 1px 0 color-mix(in oklab, white 6%, transparent) inset,
			0 12px 32px -18px color-mix(in oklab, var(--ring) 45%, transparent);
	}

	/* ── hero: face + name + job ───────────────────────────────── */
	.hero {
		display: flex;
		align-items: center;
		gap: 14px;
		min-width: 0;
	}
	.face {
		position: relative;
		flex: none;
		display: grid;
		place-items: center;
		width: 76px;
		height: 76px;
		border: 0;
		border-radius: 50%;
		background: color-mix(in oklab, var(--ring) 14%, transparent);
		cursor: default;
		transition: transform 180ms cubic-bezier(0.34, 1.56, 0.64, 1);
	}
	.face:hover:not(:disabled) {
		transform: scale(1.05) rotate(-3deg);
	}
	.face-badge {
		position: absolute;
		right: 2px;
		bottom: 2px;
		display: grid;
		place-items: center;
		width: 22px;
		height: 22px;
		border-radius: 50%;
		background: var(--ring);
		color: var(--ca-text-on-brand, white);
		box-shadow: 0 0 0 2px var(--ca-surface-raised, var(--ca-surface));
		opacity: 0;
		transform: scale(0.6);
		transition:
			opacity 140ms ease,
			transform 180ms ease;
	}
	.face:hover .face-badge,
	.face:focus-visible .face-badge {
		opacity: 1;
		transform: none;
	}
	.who {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}

	/* ── editable values ───────────────────────────────────────── */
	.editable {
		display: flex;
		align-items: center;
		gap: 8px;
		max-width: 100%;
		margin: 0 -8px;
		padding: 3px 8px;
		border: 0;
		border-radius: 8px;
		background: none;
		color: var(--ca-text-primary);
		font: inherit;
		text-align: left;
		cursor: default;
		transition: background 120ms ease;
	}
	.editable:hover:not(:disabled) {
		background: color-mix(in oklab, var(--ca-text-primary) 7%, transparent);
	}
	.editable-text {
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.editable :global(.editable-pen) {
		flex: none;
		color: var(--ca-text-secondary);
		opacity: 0;
		transition: opacity 120ms ease;
	}
	.editable:hover :global(.editable-pen),
	.editable:focus-visible :global(.editable-pen) {
		opacity: 1;
	}
	.editable.name {
		font-size: 20px;
		font-weight: 650;
		letter-spacing: -0.01em;
	}
	.editable.role {
		font-size: 14px;
		color: var(--ca-text-secondary);
	}
	.editable.plain {
		font-size: 14px;
	}
	.editable.empty .editable-text {
		color: var(--ca-text-secondary);
		font-style: italic;
	}
	.editable:focus-visible,
	.face:focus-visible,
	.recruit:focus-visible {
		outline: 2px solid var(--ring);
		outline-offset: 2px;
	}

	.edit {
		display: flex;
		flex-direction: column;
		gap: 4px;
		min-width: 0;
	}
	.input {
		font: inherit;
		font-size: 14px;
		padding: 7px 10px;
		border-radius: 10px;
		border: 1px solid color-mix(in oklab, var(--ca-text-primary) 12%, transparent);
		background: color-mix(in oklab, var(--ca-text-primary) 4%, var(--ca-surface-base));
		color: var(--ca-text-primary);
		width: 100%;
		resize: vertical;
		box-sizing: border-box;
		outline: none;
		transition:
			border-color 140ms ease,
			box-shadow 180ms ease;
	}
	.input.big {
		font-size: 18px;
		font-weight: 600;
	}
	.input:focus-visible {
		border-color: color-mix(in oklab, var(--ring) 65%, transparent);
		box-shadow: 0 0 0 3px color-mix(in oklab, var(--ring) 16%, transparent);
	}
	.input[aria-invalid="true"] {
		--ring: var(--ca-semantic-error, #ef4444);
		border-color: color-mix(in oklab, var(--ring) 65%, transparent);
	}

	/* ── facts: project, server, engine ────────────────────────── */
	.facts {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding: 12px 14px;
		border-radius: 14px;
		background: color-mix(in oklab, var(--ca-text-primary) 4%, transparent);
	}
	.fact {
		display: grid;
		grid-template-columns: 96px 1fr;
		align-items: center;
		gap: 4px 12px;
		min-width: 0;
	}
	.fact-label {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		font-weight: 500;
		color: var(--ca-text-secondary);
	}
	.promise {
		margin: -4px 0 0;
		text-align: right;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.hint {
		grid-column: 2;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.chips {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.chip {
		position: relative;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 5px 11px;
		border-radius: 999px;
		border: 1px solid color-mix(in oklab, var(--ca-text-primary) 12%, transparent);
		font-size: 13px;
		color: var(--ca-text-primary);
		cursor: default;
		transition:
			border-color 120ms ease,
			background 120ms ease;
	}
	.chip.static {
		justify-self: start;
	}
	.chip:hover:not(.static) {
		background: color-mix(in oklab, var(--ca-text-primary) 6%, transparent);
	}
	.chip.on {
		border-color: color-mix(in oklab, var(--ring) 55%, transparent);
		background: color-mix(in oklab, var(--ring) 14%, transparent);
	}
	.chip:has(input:focus-visible),
	.mode:has(input:focus-visible) {
		outline: 2px solid var(--ring);
		outline-offset: 2px;
	}
	.chip input,
	.mode input {
		position: absolute;
		opacity: 0;
		pointer-events: none;
	}
	.dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--ca-text-secondary);
	}
	.dot.ok {
		background: var(--ca-semantic-success, #22c55e);
	}

	/* ── mode cards ─────────────────────────────────────────────── */
	.modes {
		margin: 0;
		padding: 0;
		border: 0;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.modes legend {
		padding: 0;
		margin-bottom: 8px;
	}
	.mode-grid {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.mode {
		--tone: var(--ring);
		position: relative;
		display: grid;
		grid-template-columns: auto auto 1fr;
		column-gap: 10px;
		align-items: center;
		padding: 9px 12px;
		border-radius: 12px;
		border: 1px solid color-mix(in oklab, var(--ca-text-primary) 10%, transparent);
		background: color-mix(in oklab, var(--ca-text-primary) 3%, transparent);
		cursor: default;
		transition:
			border-color 140ms ease,
			background 140ms ease;
	}
	.mode.amber {
		--tone: var(--ca-semantic-warning, #f59e0b);
	}
	.mode:hover {
		background: color-mix(in oklab, var(--ca-text-primary) 6%, transparent);
	}
	.mode.on {
		border-color: color-mix(in oklab, var(--tone) 60%, transparent);
		background: color-mix(in oklab, var(--tone) 12%, transparent);
	}
	.mode-icon {
		display: grid;
		place-items: center;
		width: 26px;
		height: 26px;
		border-radius: 8px;
		background: color-mix(in oklab, var(--tone) 18%, transparent);
		color: color-mix(in oklab, var(--tone) 80%, var(--ca-text-primary));
	}
	.mode-name {
		font-size: 13.5px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.mode-name {
		min-width: 9ch;
	}
	.mode-hint {
		min-width: 0;
		font-size: 12px;
		line-height: 1.4;
		color: var(--ca-text-secondary);
	}
	.modes:disabled .mode {
		opacity: 0.6;
	}

	/* ── outcome ────────────────────────────────────────────────── */
	.count {
		font-size: 11px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
		align-self: flex-end;
	}
	.count.over,
	.error {
		color: var(--ca-semantic-error, #ef4444);
	}
	.error {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		font-size: 12px;
		margin: 0;
	}
	.notice {
		margin: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.failure {
		display: flex;
		align-items: flex-start;
		gap: 8px;
		padding: 10px 12px;
		border-radius: 12px;
		font-size: 13px;
		line-height: 1.45;
		color: color-mix(in oklab, var(--ca-semantic-error, #ef4444) 80%, var(--ca-text-primary));
		background: color-mix(in oklab, var(--ca-semantic-error, #ef4444) 10%, transparent);
		border: 1px solid color-mix(in oklab, var(--ca-semantic-error, #ef4444) 28%, transparent);
		overflow-wrap: anywhere;
	}
	.failure :global(svg) {
		flex: none;
		margin-top: 1px;
	}
	.actions {
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 8px;
	}
	.recruit {
		display: inline-flex;
		align-items: center;
		gap: 8px;
		height: 38px;
		padding: 0 20px;
		border: 0;
		border-radius: 999px;
		font: inherit;
		font-size: 14px;
		font-weight: 600;
		color: var(--ca-text-on-brand, white);
		background: var(--ring);
		box-shadow: 0 6px 18px -8px color-mix(in oklab, var(--ring) 80%, transparent);
		cursor: default;
		transition:
			transform 120ms ease,
			box-shadow 160ms ease,
			opacity 120ms ease;
	}
	.recruit:hover:not(:disabled) {
		transform: translateY(-1px);
		box-shadow: 0 10px 24px -10px color-mix(in oklab, var(--ring) 85%, transparent);
	}
	.recruit:active:not(:disabled) {
		transform: scale(0.97);
	}
	.recruit:disabled {
		opacity: 0.45;
	}
	@media (prefers-reduced-motion: reduce) {
		.face,
		.face-badge,
		.recruit,
		.mode,
		.input {
			transition: none;
		}
		.face:hover:not(:disabled) {
			transform: none;
		}
	}
</style>
